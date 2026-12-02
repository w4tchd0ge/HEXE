//! The operation registry: the built-in catalog plus definitions added at
//! run time, lookup by id as written, and the categorised fuzzy search the
//! catalog pane uses (docs/design/transmutations-engine.md §3).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, PoisonError, RwLock};

use thiserror::Error;

use super::{builtins, resolve_builtin, OpDef, OpGroup};
use crate::fuzzy::fuzzy_match;

/// The canonical spelling of an operation id as a person wrote it: lower
/// case, `_` and spaces become `-` (`URL_Encode` → `url-encode`).
pub fn normalise_id(written: &str) -> String {
    written
        .trim()
        .chars()
        .map(|c| match c {
            '_' | ' ' => '-',
            c => c.to_ascii_lowercase(),
        })
        .collect()
}

/// The prefix of every plugin operation's id (`plugin.<plugin-id>.<name>`).
pub const PLUGIN_PREFIX: &str = "plugin.";

/// The plugin part of a plugin operation's id as written
/// (`plugin.hexe.demo.rot-n` → `hexe.demo`), or `None` when `id` does not
/// name a plugin operation (any spelling [`normalise_id`] accepts).
pub fn plugin_of(id: &str) -> Option<&str> {
    let id = id.trim();
    let rest = id
        .get(..PLUGIN_PREFIX.len())
        .filter(|p| p.eq_ignore_ascii_case(PLUGIN_PREFIX))
        .and_then(|_| id.get(PLUGIN_PREFIX.len()..))?;
    let (plugin, name) = rest.rsplit_once('.')?;
    (!plugin.is_empty() && !name.is_empty()).then_some(plugin)
}

/// Where a recipe build finds its operations. What a lookup holds decides
/// what a context may run: a lookup without plugin operations cannot build
/// one.
pub trait OpLookup {
    /// The operation `written` names (lenient spelling), if any.
    fn op(&self, written: &str) -> Option<Arc<dyn OpDef>>;

    /// Whether the operator opted in to plugin operations where a recipe
    /// runs per payload or as a sample (`config.toml`, never a recipe or a
    /// check). Off unless the engine's registry says so.
    fn plugins_outside_workbench(&self) -> bool {
        false
    }

    /// Why plugin `plugin` (its id as an operation id writes it) was
    /// disabled by a contained panic, while it is: a step of its is then
    /// refused with the reason, not as "not loaded".
    fn plugin_fault(&self, _plugin: &str) -> Option<String> {
        None
    }
}

/// Why a definition was not added to a registry.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RegisterError {
    /// The id is not in its canonical spelling ([`normalise_id`]: lower
    /// case, `-` between words), or is empty.
    #[error("operation id \"{0}\" is not in its canonical spelling")]
    NotCanonical(String),
    /// The id, or one of the names, already resolves to an operation: a
    /// built-in can never be shadowed.
    #[error("\"{0}\" is taken (built-ins cannot be replaced)")]
    Taken(String),
    /// The registry takes no definitions at run time (it is not
    /// [`OpRegistry::live`]).
    #[error("this registry takes no operations")]
    NotLive,
}

/// One row of the catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogEntry {
    /// Registry id.
    pub id: String,
    /// Title.
    pub title: String,
    /// Group it is listed under.
    pub group: OpGroup,
    /// One line of help.
    pub help: String,
    /// What a search also matches: the other names, then the keywords.
    pub aliases: Vec<String>,
    /// Supplied by a plugin.
    pub plugin: bool,
}

/// What part of an entry a search query matched; earlier is better.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MatchTier {
    /// The title (fuzzy).
    Title,
    /// Another name or a keyword (fuzzy).
    Alias,
    /// The id (fuzzy).
    Id,
    /// The help line (the query as a contiguous, case-insensitive part).
    Help,
}

/// One search result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    /// The operation.
    pub entry: CatalogEntry,
    /// What matched.
    pub tier: MatchTier,
    /// The matcher's score within the tier (higher is better).
    pub score: i32,
    /// Matched character indices of the title (empty unless the title
    /// matched), for highlighting.
    pub matched: Vec<usize>,
}

/// One definition added to a live registry ([`OpRegistry::add`]).
struct LiveEntry {
    /// What [`OpRegistry::remove`] names it by.
    slot: u64,
    def: Arc<dyn OpDef>,
    /// Cleared while its owner is gone or disabled: the entry is then not
    /// listed, looked up or resolved (it still holds its names).
    alive: Arc<AtomicBool>,
}

/// The part of a live registry definitions come and go in: shared by every
/// clone of the registry.
#[derive(Default)]
struct Live {
    entries: RwLock<Vec<LiveEntry>>,
    next_slot: AtomicU64,
    /// Bumped on every change of what the registry lists.
    generation: AtomicU64,
    /// The operator's opt-in (`[transmutations]
    /// plugin_ops_outside_workbench`): plugin operations may be built for
    /// payloads and samples too.
    plugins_outside_workbench: AtomicBool,
    /// Why each faulted plugin (by its id in op spelling) was disabled.
    faults: std::sync::Mutex<std::collections::HashMap<String, String>>,
}

impl Live {
    fn read(&self) -> std::sync::RwLockReadGuard<'_, Vec<LiveEntry>> {
        // No definition code runs under the lock, so a plugin cannot poison
        // it; recover anyway.
        self.entries.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, Vec<LiveEntry>> {
        self.entries.write().unwrap_or_else(PoisonError::into_inner)
    }

    /// The definitions currently listed.
    fn alive(&self) -> Vec<Arc<dyn OpDef>> {
        self.read()
            .iter()
            .filter(|e| e.alive.load(Ordering::Acquire))
            .map(|e| Arc::clone(&e.def))
            .collect()
    }
}

/// A live registry that may be gone ([`OpRegistry::downgrade`]).
#[derive(Clone, Default)]
pub struct WeakOpRegistry(Option<std::sync::Weak<Live>>);

impl WeakOpRegistry {
    /// The registry, while anything else still holds it.
    pub fn upgrade(&self) -> Option<OpRegistry> {
        let live = self.0.as_ref()?.upgrade()?;
        Some(OpRegistry {
            extra: Vec::new(),
            live: Some(live),
        })
    }
}

impl std::fmt::Debug for WeakOpRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WeakOpRegistry")
    }
}

/// What [`OpRegistry::add`] gave a definition: the number
/// [`OpRegistry::remove`] takes it back by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LiveSlot(u64);

/// The operation registry: every built-in plus the definitions added to it.
///
/// Three kinds: [`builtin`](Self::builtin) (the built-ins only),
/// [`with`](Self::with) (built-ins plus a fixed set, for tests and tools)
/// and [`live`](Self::live): the engine's registry, which plugins add their
/// operations to and remove them from while it is in use. A clone of a live
/// registry shares its definitions, so every holder sees the same, current
/// set.
#[derive(Clone, Default)]
pub struct OpRegistry {
    extra: Vec<Arc<dyn OpDef>>,
    live: Option<Arc<Live>>,
}

impl std::fmt::Debug for OpRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpRegistry")
            .field("extra", &self.extra.len())
            .field("live", &self.live.as_ref().map(|l| l.read().len()))
            .finish_non_exhaustive()
    }
}

/// The registry of built-ins only.
static BUILTIN: OpRegistry = OpRegistry {
    extra: Vec::new(),
    live: None,
};

/// The registry [`OpRegistry::installed`] answers: the engine's, once it
/// started.
static INSTALLED: RwLock<Option<OpRegistry>> = RwLock::new(None);

impl OpRegistry {
    /// The registry holding the built-in operations only.
    pub fn builtin() -> &'static OpRegistry {
        &BUILTIN
    }

    /// An empty live registry: the built-ins, plus what is
    /// [`add`](Self::add)ed to it later.
    pub fn live() -> OpRegistry {
        OpRegistry {
            extra: Vec::new(),
            live: Some(Arc::default()),
        }
    }

    /// Whether definitions can be added at run time.
    pub fn is_live(&self) -> bool {
        self.live.is_some()
    }

    /// A handle that does not keep the live part alive (what a definition
    /// added to it holds, so registry and definition do not own each
    /// other).
    pub fn downgrade(&self) -> WeakOpRegistry {
        WeakOpRegistry(self.live.as_ref().map(Arc::downgrade))
    }

    /// Makes `registry` the one [`installed`](Self::installed) answers (the
    /// engine does, at start, with its plugins' registry).
    pub fn install(registry: OpRegistry) {
        *INSTALLED.write().unwrap_or_else(PoisonError::into_inner) = Some(registry);
    }

    /// The engine's registry (built-ins plus the operations of the plugins
    /// loaded now), or the built-ins only before an engine installed one.
    /// For the consumers that are not handed a registry (scanner checks,
    /// Ritual, the Apprentice).
    pub fn installed() -> OpRegistry {
        INSTALLED
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .unwrap_or_default()
    }

    /// The built-ins plus `defs`. Refused: an id that is not in its canonical
    /// spelling, and an id or name that already resolves to an operation
    /// (a built-in or an earlier definition) however it is spelled, so
    /// nothing can shadow a built-in.
    pub fn with(defs: Vec<Arc<dyn OpDef>>) -> Result<OpRegistry, RegisterError> {
        let mut registry = OpRegistry::default();
        for def in defs {
            registry.admissible(def.as_ref(), &[])?;
            registry.extra.push(def.clone());
        }
        Ok(registry)
    }

    /// Why `def` cannot be added, also counting the definitions `taken`
    /// (which hold their names even while not alive).
    fn admissible(&self, def: &dyn OpDef, taken: &[Arc<dyn OpDef>]) -> Result<(), RegisterError> {
        let meta = def.meta();
        if meta.id.is_empty() || normalise_id(meta.id) != meta.id {
            return Err(RegisterError::NotCanonical(meta.id.to_owned()));
        }
        for name in std::iter::once(&meta.id).chain(meta.names) {
            let norm = normalise_id(name);
            let held = taken.iter().any(|d| {
                let m = d.meta();
                m.id == norm || m.names.iter().any(|n| normalise_id(n) == norm)
            });
            if held || self.resolve(name).is_some() {
                return Err(RegisterError::Taken((*name).to_owned()));
            }
        }
        Ok(())
    }

    /// Adds `def` to this live registry, listed while `alive` is set. The
    /// rules of [`with`](Self::with) hold, counting every added definition
    /// (alive or not); a registry that is not live refuses
    /// ([`RegisterError::NotLive`]).
    pub fn add(
        &self,
        def: Arc<dyn OpDef>,
        alive: Arc<AtomicBool>,
    ) -> Result<LiveSlot, RegisterError> {
        let Some(live) = &self.live else {
            return Err(RegisterError::NotLive);
        };
        // Checked and added under one write lock, so two plugins cannot
        // both take a name.
        let mut entries = live.write();
        let taken: Vec<Arc<dyn OpDef>> = entries.iter().map(|e| Arc::clone(&e.def)).collect();
        let fixed = OpRegistry {
            extra: self.extra.clone(),
            live: None,
        };
        fixed.admissible(def.as_ref(), &taken)?;
        let slot = live.next_slot.fetch_add(1, Ordering::Relaxed);
        entries.push(LiveEntry { slot, def, alive });
        drop(entries);
        live.generation.fetch_add(1, Ordering::AcqRel);
        Ok(LiveSlot(slot))
    }

    /// Removes what [`add`](Self::add) added as `slot` (nothing if it is
    /// gone already).
    pub fn remove(&self, slot: LiveSlot) {
        if let Some(live) = &self.live {
            live.write().retain(|e| e.slot != slot.0);
            live.generation.fetch_add(1, Ordering::AcqRel);
        }
    }

    /// Says that what the registry lists changed without an add or a
    /// remove (an entry's `alive` flag was flipped).
    pub fn touch(&self) {
        if let Some(live) = &self.live {
            live.generation.fetch_add(1, Ordering::AcqRel);
        }
    }

    /// A number that changes whenever what the registry lists changes
    /// (always 0 for a registry that is not live).
    pub fn generation(&self) -> u64 {
        self.live
            .as_ref()
            .map_or(0, |l| l.generation.load(Ordering::Acquire))
    }

    /// Records (`Some`) or clears (`None`) why `plugin_id` was disabled by a
    /// contained panic ([`OpLookup::plugin_fault`]). No effect on a registry
    /// that is not live.
    pub fn set_plugin_fault(&self, plugin_id: &str, why: Option<String>) {
        if let Some(live) = &self.live {
            let mut faults = live.faults.lock().unwrap_or_else(PoisonError::into_inner);
            match why {
                Some(why) => faults.insert(normalise_id(plugin_id), why),
                None => faults.remove(&normalise_id(plugin_id)),
            };
        }
    }

    /// Sets the operator's opt-in: plugin operations may be built for
    /// [`Profile::Payload`](crate::recipe::Profile::Payload) and
    /// [`Profile::Sample`](crate::recipe::Profile::Sample) as well, under a
    /// plugin time budget of their own. Only the engine calls this, from
    /// `config.toml`; a recipe or a check can never reach it. No effect on a
    /// registry that is not live.
    pub fn set_plugins_outside_workbench(&self, on: bool) {
        if let Some(live) = &self.live {
            live.plugins_outside_workbench.store(on, Ordering::Release);
            live.generation.fetch_add(1, Ordering::AcqRel);
        }
    }

    /// The fixed added definitions, then the live ones alive now.
    fn added(&self) -> Vec<Arc<dyn OpDef>> {
        let mut all = self.extra.clone();
        if let Some(live) = &self.live {
            all.extend(live.alive());
        }
        all
    }

    /// Looks an operation up by its exact id.
    pub fn lookup(&self, id: &str) -> Option<Arc<dyn OpDef>> {
        if let Some(spec) = super::lookup(id) {
            return Some(Arc::new(*spec));
        }
        self.added().into_iter().find(|d| d.meta().id == id)
    }

    /// Looks an operation up as a person wrote it: its id in any
    /// [`normalise_id`] spelling, or one of its other names
    /// ([`OpMeta::names`](super::OpMeta::names)), for built-ins and added
    /// definitions alike. Search keywords never resolve.
    pub fn resolve(&self, written: &str) -> Option<Arc<dyn OpDef>> {
        if let Some(def) = self.lookup(written) {
            return Some(def);
        }
        if let Some(spec) = resolve_builtin(written) {
            return Some(Arc::new(*spec));
        }
        let norm = normalise_id(written);
        // A plugin operation's id resolves only to that operation: never
        // through another definition's other name.
        let plugin_id = plugin_of(written).is_some();
        self.added().into_iter().find(|d| {
            let m = d.meta();
            m.id == norm || (!plugin_id && m.names.iter().any(|n| normalise_id(n) == norm))
        })
    }

    /// Number of operations.
    pub fn len(&self) -> usize {
        builtins().count() + self.added().len()
    }

    /// Whether the registry has no operation at all.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Every operation, grouped as [`OpGroup::ALL`], in catalog order
    /// within a group.
    pub fn catalog(&self) -> Vec<CatalogEntry> {
        let entry = |def: &dyn OpDef| {
            let m = def.meta();
            CatalogEntry {
                id: m.id.to_owned(),
                title: m.title.to_owned(),
                group: m.group,
                help: m.help.to_owned(),
                aliases: m
                    .names
                    .iter()
                    .chain(m.keywords)
                    .map(|a| (*a).to_owned())
                    .collect(),
                plugin: m.plugin,
            }
        };
        let mut all: Vec<CatalogEntry> = builtins()
            .map(|s| entry(s))
            .chain(self.added().iter().map(|d| entry(d.as_ref())))
            .collect();
        // Stable: catalog order is kept within a group.
        all.sort_by_key(|e| e.group);
        all
    }

    /// The operations matching `query`, best first. An empty query is the
    /// whole catalog in catalog order. Otherwise an entry matches by its
    /// title, else an alias, else its id (all fuzzy, the palette's matcher),
    /// else its help line (the query as a contiguous part); results are
    /// ordered by that tier, then score, then catalog order.
    pub fn search(&self, query: &str) -> Vec<SearchHit> {
        let query = query.trim();
        let mut hits: Vec<SearchHit> = self
            .catalog()
            .into_iter()
            .filter_map(|entry| {
                let (tier, score, matched) = match_entry(query, &entry)?;
                Some(SearchHit {
                    entry,
                    tier,
                    score,
                    matched,
                })
            })
            .collect();
        if !query.is_empty() {
            // Stable: catalog order breaks ties.
            hits.sort_by(|a, b| a.tier.cmp(&b.tier).then(b.score.cmp(&a.score)));
        }
        hits
    }
}

/// How `query` matches `entry`, by the best tier.
fn match_entry(query: &str, entry: &CatalogEntry) -> Option<(MatchTier, i32, Vec<usize>)> {
    if let Some((score, matched)) = fuzzy_match(query, &entry.title) {
        return Some((MatchTier::Title, score, matched));
    }
    let alias = entry
        .aliases
        .iter()
        .filter_map(|a| fuzzy_match(query, a).map(|(s, _)| s))
        .max();
    if let Some(score) = alias {
        return Some((MatchTier::Alias, score, Vec::new()));
    }
    if let Some((score, _)) = fuzzy_match(query, &entry.id) {
        return Some((MatchTier::Id, score, Vec::new()));
    }
    entry
        .help
        .to_lowercase()
        .contains(&query.to_lowercase())
        .then_some((MatchTier::Help, 0, Vec::new()))
}

impl OpLookup for OpRegistry {
    fn op(&self, written: &str) -> Option<Arc<dyn OpDef>> {
        self.resolve(written)
    }

    fn plugins_outside_workbench(&self) -> bool {
        self.live
            .as_ref()
            .is_some_and(|l| l.plugins_outside_workbench.load(Ordering::Acquire))
    }

    fn plugin_fault(&self, plugin: &str) -> Option<String> {
        let live = self.live.as_ref()?;
        let faults = live.faults.lock().unwrap_or_else(PoisonError::into_inner);
        faults.get(&normalise_id(plugin)).cloned()
    }
}
