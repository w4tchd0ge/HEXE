//! Service actions (S3): the engine side of [`EngineHandle::actions`].
//!
//! The registry ([`ActionRegistry`]: built-ins plus the user's
//! `[[actions]]`) and the `[wordlists]` arrive with every config load
//! ([`ActionsApi::configure`]). Every query returns a [`RequestId`] at once
//! and answers later with one [`EngineNotice::Actions`]:
//!
//! - [`ActionsApi::actions_for`]`(host, service)` →
//!   [`ActionsReply::Entries`]: the "Run ▸" rows (S2 builds its submenu
//!   from them), each with its tool's availability and a disabled reason.
//!   Tools are looked for on first use (PATH lookup on the blocking pool,
//!   version probe bounded by [`VERSION_PROBE_TIMEOUT`]) and cached until
//!   [`ActionsApi::refresh_tools`] or a config with another binary.
//! - [`ActionsApi::prepare`]`(id, host, service)` →
//!   [`ActionsReply::Prepared`]: the vetted command and what must be
//!   confirmed before it runs (S4 takes it from there), or why it is
//!   blocked. Nothing is ever spawned here. A host without an address is
//!   resolved (bounded) and its addresses scope-checked too.
//! - [`ActionsApi::submit`]`(approved)` → [`EngineNotice::Jobs`]: the
//!   scope is checked once more against the live scope (it may have
//!   changed while the confirmation was open), then the job is queued.
//! - [`ActionsApi::trust`]: "Don't ask again for this action in this
//!   project", saved in the project manifest's `[settings]` (V0).
//!
//! The scope policy is the project's scope as is: an empty scope puts
//! nothing in scope, so every run asks for an override (unlike intercept's
//! "empty means everything", tools never fire unasked).

// `refresh_tools` and `registry` wait for a "find tools again" command and S4.
#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap};
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex, PoisonError, RwLock};
use std::time::{Duration, Instant};

use hexe_core::actions::{
    batch_choices, detect_tools, wordlists, ActionEntry, ActionRegistry, ApprovedAction,
    Availability, BatchChoice, BatchItem, BatchPlan, BatchRefusal, BlockReason, Blocked, CredEnv,
    EditedArgs, PrepareEnv, PreparedAction, ProjectKey, RunOptions, ToolInfo, TrustStore,
    TrustedActions, VERSION_PROBE_TIMEOUT,
};
use hexe_core::assets::{Host, HostId, Service, ServiceId};
use hexe_core::creds::CredentialId;
use hexe_core::project::ProjectDir;

use super::jobs::JobsReply;
use super::notice::{EngineNotice, RequestId};
use super::EngineHandle;

/// What the actions run with: the registry and the named wordlists.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ActionSetup {
    /// Built-in and user actions.
    pub registry: Arc<ActionRegistry>,
    /// `[wordlists]`, `~` expanded.
    pub wordlists: BTreeMap<String, PathBuf>,
}

/// One `[wordlists]` entry as the run dialogs show it (L3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WordlistInfo {
    /// Its name.
    pub name: String,
    /// Its path (`~` expanded).
    pub path: PathBuf,
    /// Why it cannot be used ([`wordlists::check`]), if it cannot.
    pub problem: Option<&'static str>,
    /// How many lines it has (counted off the UI thread, files up to
    /// [`wordlists::MAX_COUNTED`]; `None` past that or unreadable).
    pub lines: Option<u64>,
}

/// What the run dialogs need besides the rows (L3/L5), looked up off the
/// UI thread with them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunContext {
    /// The configured wordlists, by name.
    pub wordlists: Vec<WordlistInfo>,
    /// For each wordlist a row lacks (not configured or unusable), the
    /// first usual location holding a file ([`wordlists::detect`]).
    pub found: BTreeMap<String, PathBuf>,
    /// Where job directories are made (`[jobs] temp_dir`, else `jobs`
    /// under the data directory): the confirm shows `{output_file}` under it.
    pub job_root: PathBuf,
}

/// What a prepare does with the project's remembered edit of the action's
/// command (L5 "Edit command…", kept in the manifest's `[settings]`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SavedArgs {
    /// Without edited `args` in the options, use the remembered edit (a
    /// run started from the menu).
    #[default]
    UseSaved,
    /// Use the options as they are (a wordlist picked in the confirm).
    Keep,
    /// Remember the options' `args` for the project, then prepare.
    Save,
    /// Forget the remembered edit, then prepare the definition's command.
    Forget,
}

/// What an actions request produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionsReply {
    /// [`ActionsApi::actions_for`]: the rows for one service.
    Entries {
        /// The host asked about.
        host: HostId,
        /// The service asked about.
        service: ServiceId,
        /// Matching actions by class, then label.
        entries: Vec<ActionEntry>,
        /// The wordlists, detections and job root (L3/L5).
        run: Box<RunContext>,
    },
    /// [`ActionsApi::check_wordlist`]: the path, expanded and checked.
    WordlistChecked {
        /// The path as typed.
        typed: String,
        /// The expanded path, or why it cannot be a wordlist.
        result: Result<PathBuf, &'static str>,
    },
    /// [`ActionsApi::prepare`]: the vetted command, or why not.
    Prepared {
        /// The vetted command, or why it is blocked.
        result: Box<Result<PreparedAction, Blocked>>,
        /// The project's remembered edit was present but refused by the edit
        /// rules and ignored (QA-210): the reason, to tell the user rather
        /// than dropping it with only a log line. The command below is the
        /// action's own.
        edit_refused: Option<String>,
    },
    /// [`ActionsApi::trust`]: recorded (and saved, with a project).
    Trusted {
        /// The action.
        action_id: String,
    },
    /// [`ActionsApi::batch_choices`]: the actions that match at least one
    /// of the services (L10).
    BatchChoices {
        /// By class, then definition order.
        choices: Vec<BatchChoice>,
        /// The job root (the confirm's output path).
        run: Box<RunContext>,
    },
    /// [`ActionsApi::prepare_batch`]: every service prepared, split into
    /// runs and skips, or why the action is never batched (L10).
    BatchPrepared(Box<Result<BatchPlan, String>>),
    /// [`ActionsApi::presence`]: whether a tool is installed (L9).
    Presence {
        /// The tool id.
        tool: String,
        /// Found (path, version), missing (install hint) or unknown.
        availability: Availability,
    },
}

/// The engine's action state.
#[derive(Debug, Default)]
pub(super) struct ActionsSlot {
    setup: RwLock<Arc<ActionSetup>>,
    /// Availability by tool definition (a changed binary is looked up anew).
    presence: StdMutex<HashMap<ToolInfo, Availability>>,
    /// Tools found missing, and when (QA-145: looked for again once
    /// [`MISSING_TTL`] has passed, so reopening the menu after installing
    /// one finds it, while a burst of asks probes once).
    missing: StdMutex<HashMap<ToolInfo, (Instant, Availability)>>,
    /// "Don't ask again" entries, loaded on first use from the
    /// machine-local store (PT-L3.0: never from the project folder).
    /// Its lock also serialises the edits' manifest writes.
    trusted: tokio::sync::Mutex<Option<TrustState>>,
    /// The machine-local store (`None` without a data directory: the
    /// answers then last for the session).
    trust_store: Option<TrustStore>,
    /// What loading the trusted set has to tell the user, until
    /// [`announce_trust`] takes it.
    trust_notes: StdMutex<Vec<String>>,
    /// Edited commands remembered for the project (L5), loaded on first
    /// use.
    edited: tokio::sync::Mutex<Option<EditedArgs>>,
    /// The open project, whose manifest keeps them.
    project: Option<ProjectDir>,
}

impl ActionsSlot {
    /// The slot for the project in `project` (`None`: keep them in
    /// memory), with "don't ask again" kept under `data_dir`.
    pub(super) fn new(project: Option<ProjectDir>, data_dir: Option<&std::path::Path>) -> Self {
        Self {
            project,
            trust_store: data_dir.map(TrustStore::in_data_dir),
            ..Self::default()
        }
    }

    fn setup(&self) -> Arc<ActionSetup> {
        Arc::clone(&self.setup.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// What is known about tool `id`: the registry's entry (a user's
    /// `[tools.<id>]` binary included), else the built-in one.
    pub(super) fn tool_info(&self, id: &str) -> ToolInfo {
        self.setup()
            .registry
            .tool(id)
            .cloned()
            .unwrap_or_else(|| ToolInfo::known(id, hexe_core::tools::HostOs::current()))
    }

    /// The loaded service-action registry (M9c: the entity graph's
    /// orchestration pivots reuse the same catalogue the Run ▸ menu does).
    pub(super) fn registry(&self) -> Arc<ActionRegistry> {
        Arc::clone(&self.setup().registry)
    }

    /// The configured `[wordlists]`, by name (AT11: the worker's `run_tool`
    /// passes them to the vet so an ffuf action can run its own list).
    pub(super) fn wordlists(&self) -> BTreeMap<String, PathBuf> {
        self.setup().wordlists.clone()
    }

    /// Availability of `tools`, probing the ones not cached (M9c: the graph
    /// spawn filters orchestration pivots by it, off the UI thread).
    pub(super) async fn tool_availability(
        &self,
        tools: Vec<ToolInfo>,
    ) -> BTreeMap<String, Availability> {
        self.availability(tools).await
    }

    /// Availability of `tools` as cached now, probing nothing (a tool not
    /// cached is [`Availability::Unknown`]).
    pub(super) fn cached_availability(&self, tools: &[ToolInfo]) -> BTreeMap<String, Availability> {
        let cache = self.presence.lock().unwrap_or_else(PoisonError::into_inner);
        let missing = self.missing.lock().unwrap_or_else(PoisonError::into_inner);
        tools
            .iter()
            .map(|t| {
                let a = cache
                    .get(t)
                    .or_else(|| missing.get(t).map(|(_, a)| a))
                    .cloned()
                    .unwrap_or(Availability::Unknown);
                (t.id.clone(), a)
            })
            .collect()
    }

    /// Warms the availability cache for every tool the registry names
    /// (QA-1375), off the UI thread at startup, so the first entity-graph
    /// focus/pivot — which builds the Orchestration catalogue — pays no
    /// version-probe round. A no-op once the cache is warm (a later probe
    /// finds every tool already cached).
    pub(super) async fn warm_availability(&self) {
        let tools: Vec<ToolInfo> = self.registry().tools().cloned().collect();
        if tools.is_empty() {
            return;
        }
        let _ = self.availability(tools).await;
    }

    /// Availability of every tool in `tools`, probing the ones not cached.
    pub(super) async fn availability(
        &self,
        tools: Vec<ToolInfo>,
    ) -> BTreeMap<String, Availability> {
        let now = Instant::now();
        let (probe, recent): (Vec<ToolInfo>, BTreeMap<String, Availability>) = {
            let cache = self.presence.lock().unwrap_or_else(PoisonError::into_inner);
            let missing = self.missing.lock().unwrap_or_else(PoisonError::into_inner);
            let mut probe = Vec::new();
            let mut recent = BTreeMap::new();
            for t in tools.iter().filter(|t| !cache.contains_key(*t)) {
                match missing.get(t) {
                    Some((at, a)) if now.saturating_duration_since(*at) < MISSING_TTL => {
                        recent.insert(t.id.clone(), a.clone());
                    }
                    _ => probe.push(t.clone()),
                }
            }
            (probe, recent)
        };
        let found = detect_tools(&probe, VERSION_PROBE_TIMEOUT).await;
        let mut cache = self.presence.lock().unwrap_or_else(PoisonError::into_inner);
        let mut missing = self.missing.lock().unwrap_or_else(PoisonError::into_inner);
        // Found tools are cached for good; a missing one only for
        // MISSING_TTL, so installing it as the hint says and opening the
        // menu again finds it without a restart (UX §15.11 #12, QA-145).
        for t in &probe {
            match found.get(&t.id) {
                Some(a @ Availability::Present { .. }) => {
                    cache.insert(t.clone(), a.clone());
                    missing.remove(t);
                }
                Some(a) => {
                    missing.insert(t.clone(), (Instant::now(), a.clone()));
                }
                None => {}
            }
        }
        tools
            .into_iter()
            .map(|t| {
                let a = cache
                    .get(&t)
                    .or_else(|| found.get(&t.id))
                    .or_else(|| recent.get(&t.id))
                    .cloned()
                    .unwrap_or(Availability::Unknown);
                (t.id, a)
            })
            .collect()
    }

    /// The remembered edits, read from the manifest the first time.
    async fn edited(&self) -> EditedArgs {
        let mut slot = self.edited.lock().await;
        self.load_edited(&mut slot).await.clone()
    }

    /// Fills `slot` from the manifest if it is still empty; its contents.
    async fn load_edited<'a>(&self, slot: &'a mut Option<EditedArgs>) -> &'a mut EditedArgs {
        if slot.is_none() {
            let loaded = match self.project.clone() {
                Some(dir) => {
                    tokio::task::spawn_blocking(move || hexe_core::project::read_settings(&dir))
                        .await
                        .map_err(|e| e.to_string())
                        .and_then(|r| r.map_err(|e| e.to_string()))
                        .map(|s| EditedArgs::from_settings(&s))
                        .unwrap_or_else(|e| {
                            tracing::warn!(error = %e, "cannot read the project's edited commands");
                            EditedArgs::new()
                        })
                }
                None => EditedArgs::new(),
            };
            *slot = Some(loaded);
        }
        slot.get_or_insert_with(EditedArgs::new)
    }

    /// Records (`Some`) or forgets (`None`) the edit of action `id` made
    /// for definition fingerprint `base`, and saves the manifest: one
    /// read-modify-write under the edits' lock (QA L5 minor), so two
    /// concurrent edits cannot drop each other.
    async fn remember(
        &self,
        id: &str,
        base: &str,
        args: Option<Vec<String>>,
    ) -> Result<(), String> {
        let mut slot = self.edited.lock().await;
        let mut current = self.load_edited(&mut slot).await.clone();
        match args {
            Some(a) => {
                if !current.set(id, base, a) {
                    return Err("cannot remember this command".to_owned());
                }
            }
            None => current.forget(id),
        }
        // The trusted lock serialises every write of the manifest (taken
        // after the edits' lock; nothing takes them the other way round).
        let _write = self.trusted.lock().await;
        if let Some(dir) = self.project.clone() {
            let save = current.clone();
            tokio::task::spawn_blocking(move || {
                hexe_core::project::update_settings(&dir, |s| save.write_to(s))
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| format!("cannot save the project settings: {e}"))?;
        }
        *slot = Some(current);
        Ok(())
    }

    /// The project's remembered edit of `def`'s command (L5), if the edit
    /// rules accept it for `binary`. The manifest is untrusted (a shared
    /// project): an edit the rules refuse is not used, so the action runs
    /// its own command (and stays usable) instead of being blocked by it.
    ///
    /// Returns the accepted args (if any) and, when an edit was present but
    /// refused, the reason — so the caller can tell the user it was ignored
    /// rather than dropping it with only a log line (QA-210).
    async fn saved_args(
        &self,
        def: &hexe_core::actions::ActionDef,
        binary: Option<&std::path::Path>,
    ) -> (Option<Vec<String>>, Option<String>) {
        let Some(edit) = self
            .edited()
            .await
            .get(&def.id, &def.fingerprint)
            .map(<[String]>::to_vec)
        else {
            return (None, None);
        };
        match def.with_args_as(&edit, binary) {
            Ok(_) => (Some(edit), None),
            Err(e) => {
                tracing::warn!(
                    action = %def.id,
                    error = %e,
                    "the project's edited command is refused; using the action's own"
                );
                (None, Some(e.to_string()))
            }
        }
    }

    /// The trusted set, read from the machine-local store the first time.
    async fn trusted(&self) -> TrustedActions {
        let mut slot = self.trusted.lock().await;
        self.load_trusted(&mut slot).await.set.clone()
    }

    /// Fills `slot` from the store if it is still empty; its contents.
    async fn load_trusted<'a>(&self, slot: &'a mut Option<TrustState>) -> &'a mut TrustState {
        if slot.is_none() {
            let loaded = match self.project.clone() {
                Some(dir) => {
                    let store = self.trust_store.clone();
                    let (state, notes) =
                        tokio::task::spawn_blocking(move || load_trust(&dir, store.as_ref()))
                            .await
                            .unwrap_or_else(|e| {
                                tracing::warn!(error = %e, "cannot load the trusted actions; every action asks");
                                (TrustState::default(), Vec::new())
                            });
                    self.trust_notes
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .extend(notes);
                    state
                }
                None => TrustState::default(),
            };
            *slot = Some(loaded);
        }
        slot.get_or_insert_with(TrustState::default)
    }
}

/// The toast for a project whose manifest still carries "don't ask again"
/// entries (PT-L3.0): they are ignored, never taken over.
pub const LEGACY_TRUST_NOTICE: &str =
    "\"Don't ask again\" answers in project.toml are no longer used \u{b7} tool actions ask again";

/// The open project's "don't ask again" entries and where they are saved.
#[derive(Debug, Clone, Default)]
struct TrustState {
    /// The actions that do not ask.
    set: TrustedActions,
    /// The project's key in the store (`None`: kept for the session only).
    key: Option<ProjectKey>,
}

/// Reads the trusted actions of the project in `dir` from `store`, and
/// what the user has to be told about it. The manifest is only looked at
/// for entries of the old kind, which are announced once and never used:
/// a project received from someone else must not arrive trusted. Blocks.
fn load_trust(dir: &ProjectDir, store: Option<&TrustStore>) -> (TrustState, Vec<String>) {
    let mut notes = Vec::new();
    let key = match ProjectKey::for_dir(dir) {
        Ok(k) => Some(k),
        Err(e) => {
            tracing::warn!(error = %e, "\"don't ask again\" is kept for this session only");
            None
        }
    };
    let loaded = match (store, &key) {
        (Some(s), Some(k)) => s.load(k),
        _ => hexe_core::actions::LoadedTrust::default(),
    };
    if let Some(why) = &loaded.warning {
        tracing::warn!("trusted actions: {why}; every action asks");
        notes.push(format!("Tool actions ask again \u{b7} {why}"));
    }
    let legacy = hexe_core::project::read_settings(dir)
        .map(|s| hexe_core::actions::trust::legacy_entries(&s))
        .unwrap_or(0);
    if legacy > 0 && !loaded.legacy_noticed {
        tracing::warn!(
            entries = legacy,
            "the project manifest's [settings.actions.trusted] is no longer used; \
             those actions ask again and the table is removed at the next manifest save"
        );
        notes.push(LEGACY_TRUST_NOTICE.to_owned());
        // Said once per project and machine. A store that could not be
        // read is not written over for this (only an answer replaces it).
        if let (Some(s), Some(k), None) = (store, &key, &loaded.warning) {
            if let Err(e) = s.note_legacy(k) {
                tracing::warn!(error = %e, "the notice will be shown again");
            }
        }
    }
    (
        TrustState {
            set: loaded.trusted,
            key,
        },
        notes,
    )
}

/// [`load_trust`] for the tests: the set and the notes.
#[cfg(test)]
pub(super) fn load_trust_for_test(
    dir: &ProjectDir,
    store: Option<&TrustStore>,
) -> (TrustedActions, Vec<String>) {
    let (state, notes) = load_trust(dir, store);
    (state.set, notes)
}

/// Loads the trusted actions at engine start and tells the user what that
/// found (an unreadable store, ignored manifest entries), as warnings.
pub(super) async fn announce_trust(handle: &EngineHandle) {
    let slot = &handle.inner.actions;
    let _ = slot.trusted().await;
    let notes = std::mem::take(
        &mut *slot
            .trust_notes
            .lock()
            .unwrap_or_else(PoisonError::into_inner),
    );
    for note in notes {
        handle.inner.ui.deliver(EngineNotice::Warning(note)).await;
    }
}

/// Request-id access to the service actions ([`EngineHandle::actions`]).
/// Every method returns at once.
#[derive(Debug, Clone, Copy)]
pub struct ActionsApi<'a> {
    handle: &'a EngineHandle,
}

impl<'a> ActionsApi<'a> {
    pub(super) fn new(handle: &'a EngineHandle) -> Self {
        Self { handle }
    }

    fn slot(&self) -> &ActionsSlot {
        &self.handle.inner.actions
    }

    /// Installs the registry and wordlists of a (re)loaded config.
    pub fn configure(&self, setup: ActionSetup) {
        *self
            .slot()
            .setup
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Arc::new(setup);
    }

    /// Looks for the tools `ids` off the UI thread, filling the cache
    /// [`Self::cached_presence`] reads (CQ-6). The engine's start-up
    /// warm-up runs before the first config is installed, on an empty
    /// registry, so it finds nothing: Run a tool asks here instead. Tools
    /// found stay cached; a missing one is looked for again once its entry
    /// is stale, so asking when the form opens notices a tool installed
    /// since. Does nothing outside a runtime.
    pub fn warm(&self, ids: Vec<String>) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let handle = self.handle.clone();
        runtime.spawn(async move {
            let slot = &handle.inner.actions;
            let registry = slot.registry();
            let tools: Vec<ToolInfo> = ids
                .iter()
                .filter_map(|id| registry.tool(id).cloned())
                .collect();
            let _ = slot.availability(tools).await;
        });
    }

    /// The current registry (for palette and menu labels).
    pub fn registry(&self) -> Arc<ActionRegistry> {
        Arc::clone(&self.slot().setup().registry)
    }

    /// Which of the registry's tools the probe found, as cached now
    /// (nothing is probed: the startup warm-up did; QA-2357's Run a tool
    /// chips). A tool not probed yet is [`Availability::Unknown`].
    pub fn cached_presence(&self) -> BTreeMap<String, Availability> {
        let registry = self.registry();
        let tools: Vec<ToolInfo> = registry.tools().cloned().collect();
        self.slot().cached_availability(&tools)
    }

    /// Forgets which tools were found (after installing one).
    pub fn refresh_tools(&self) {
        self.slot()
            .presence
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        self.slot()
            .missing
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// Expands `~` in `typed` and checks it can be a wordlist (absolute,
    /// UTF-8, an existing regular file) on the blocking pool; answers
    /// with [`ActionsReply::WordlistChecked`] (L3 "Choose file…").
    pub fn check_wordlist(&self, typed: String) -> RequestId {
        let request = self.handle.next_request();
        let handle = self.handle.clone();
        tokio::spawn(async move {
            let path = super::scope_file::expand_home(typed.trim());
            let result =
                tokio::task::spawn_blocking(move || wordlists::check(&path).map(|()| path))
                    .await
                    .unwrap_or(Err("the check did not finish"));
            handle
                .inner
                .ui
                .deliver(EngineNotice::Actions {
                    request,
                    result: Ok(ActionsReply::WordlistChecked { typed, result }),
                })
                .await;
        });
        request
    }

    /// Whether tool `id` (its `[tools.<id>]` binary, else the built-in
    /// one) is installed, looked up as for the `Run ▸` rows (cached; a
    /// missing tool is looked for again after a while); answers with
    /// [`ActionsReply::Presence`] (L9 "Scan with nmap…").
    pub fn presence(&self, id: String) -> RequestId {
        let request = self.handle.next_request();
        let handle = self.handle.clone();
        tokio::spawn(async move {
            let slot = &handle.inner.actions;
            let setup = slot.setup();
            let info = setup
                .registry
                .tool(&id)
                .cloned()
                .unwrap_or_else(|| ToolInfo::known(&id, hexe_core::tools::HostOs::current()));
            let availability = slot
                .availability(vec![info])
                .await
                .remove(&id)
                .unwrap_or(Availability::Unknown);
            handle
                .inner
                .ui
                .deliver(EngineNotice::Actions {
                    request,
                    result: Ok(ActionsReply::Presence {
                        tool: id,
                        availability,
                    }),
                })
                .await;
        });
        request
    }

    /// Runs `f` with a prepare environment on a spawned task and delivers
    /// its reply.
    fn spawn<F>(
        &self,
        tools_of: impl FnOnce(&ActionSetup) -> Vec<ToolInfo> + Send + 'static,
        f: F,
    ) -> RequestId
    where
        F: FnOnce(&ActionSetup, &PrepareEnv) -> ActionsReply + Send + 'static,
    {
        let request = self.handle.next_request();
        let handle = self.handle.clone();
        tokio::spawn(async move {
            let slot = &handle.inner.actions;
            let setup = slot.setup();
            let tools = slot.availability(tools_of(&setup)).await;
            let problems = wordlist_problems(&setup).await;
            let trusted = slot.trusted().await;
            let scope = handle.inner.scope.clone();
            handle.inner.creds.ensure_snapshot().await;
            let (refs, status) = handle.inner.creds.snapshot();
            let reply = {
                let env = PrepareEnv {
                    session: None,
                    policy: &scope,
                    tools: &tools,
                    wordlists: &setup.wordlists,
                    wordlist_problems: &problems,
                    trusted: &trusted,
                    creds: CredEnv {
                        unavailable: status.unavailable(),
                        refs: &refs,
                        picked: None,
                    },
                };
                f(&setup, &env)
            };
            let reply = match reply {
                ActionsReply::Entries {
                    host,
                    service,
                    entries,
                    ..
                } => {
                    let run = run_context(&handle, &setup, &problems, &entries).await;
                    ActionsReply::Entries {
                        host,
                        service,
                        entries,
                        run: Box::new(run),
                    }
                }
                ActionsReply::BatchChoices { choices, .. } => {
                    let run = run_context(&handle, &setup, &problems, &[]).await;
                    ActionsReply::BatchChoices {
                        choices,
                        run: Box::new(run),
                    }
                }
                other => other,
            };
            handle
                .inner
                .ui
                .deliver(EngineNotice::Actions {
                    request,
                    result: Ok(reply),
                })
                .await;
        });
        request
    }

    /// The "Run ▸" rows for `service` on `host`.
    pub fn actions_for(&self, host: Host, service: Service) -> RequestId {
        let s = service.clone();
        self.spawn(
            move |setup| {
                setup
                    .registry
                    .tools_for(&s)
                    .iter()
                    .filter_map(|id| setup.registry.tool(id).cloned())
                    .collect()
            },
            move |setup, env| ActionsReply::Entries {
                host: host.id,
                service: service.id,
                entries: setup.registry.actions_for(&service, &host, env),
                run: Box::default(),
            },
        )
    }

    /// Prepares action `id` on `service` of `host`, with credential
    /// `cred` when the action needs one (S6). A host without an
    /// address whose name is the target is resolved here (bounded by
    /// [`RESOLVE_TIMEOUT`]) and every address it resolves to is
    /// scope-checked too ([`PreparedAction::with_resolved`]).
    pub fn prepare(
        &self,
        id: String,
        host: Host,
        service: Service,
        cred: Option<CredentialId>,
    ) -> RequestId {
        self.prepare_with(
            id,
            host,
            service,
            cred,
            RunOptions::default(),
            SavedArgs::UseSaved,
        )
    }

    /// [`Self::prepare`] with the user's choices for this run (L3: another
    /// wordlist; L5: edited arguments, remembered or forgotten for the
    /// project per `saved` first), checked exactly like the definition's
    /// own command.
    pub fn prepare_with(
        &self,
        id: String,
        host: Host,
        service: Service,
        cred: Option<CredentialId>,
        options: RunOptions,
        saved: SavedArgs,
    ) -> RequestId {
        let request = self.handle.next_request();
        let handle = self.handle.clone();
        tokio::spawn(async move {
            // Q7 (QA-1900): no external tool runs in the example project,
            // and a host's name is not even resolved for one.
            if let Err(why) = handle.refuse_in_example("External tools are") {
                handle
                    .inner
                    .ui
                    .deliver(EngineNotice::Actions {
                        request,
                        result: Err(why),
                    })
                    .await;
                return;
            }
            let slot = &handle.inner.actions;
            let setup = slot.setup();
            let mut options = options;
            // QA-210: a remembered edit the rules refuse is ignored; the
            // reason travels back so the user is told, not only the log.
            let mut edit_refused: Option<String> = None;
            let wanted: Vec<ToolInfo> = setup
                .registry
                .get(&id)
                .and_then(|d| setup.registry.tool(&d.tool).cloned())
                .into_iter()
                .collect();
            let tools = slot.availability(wanted).await;
            if let Some(def) = setup.registry.get(&id) {
                let base = def.fingerprint.clone();
                // The binary's file name picks edit rules too (a user tool
                // that runs ffuf, L5 re-review), so a stored edit is judged
                // by them here and ignored, not left to block in `prepare`.
                let binary = match tools.get(&def.tool) {
                    Some(Availability::Present { path, .. }) => Some(path.clone()),
                    _ => None,
                };
                let stored = match saved {
                    SavedArgs::Save => slot.remember(&id, &base, options.args.clone()).await,
                    SavedArgs::Forget => {
                        options.args = None;
                        slot.remember(&id, &base, None).await
                    }
                    SavedArgs::UseSaved => {
                        if options.args.is_none() {
                            let (args, refused) = slot.saved_args(def, binary.as_deref()).await;
                            options.args = args;
                            edit_refused = refused;
                        }
                        Ok(())
                    }
                    SavedArgs::Keep => Ok(()),
                };
                if let Err(e) = stored {
                    // The run still goes ahead with what the user typed.
                    tracing::warn!(action = %id, error = %e, "edited command not remembered");
                }
            }
            let problems = wordlist_problems(&setup).await;
            let trusted = slot.trusted().await;
            let scope = handle.inner.scope.clone();
            handle.inner.creds.ensure_snapshot().await;
            let (refs, status) = handle.inner.creds.snapshot();
            // L11: the session template ffuf's confirm may offer (only the
            // row's id and summary; the request is read again at submit).
            let args_text = match (&options.args, setup.registry.get(&id)) {
                (Some(a), _) => Some(a.clone()),
                (None, Some(d)) => Some(d.args_text()),
                (None, None) => None,
            };
            let session = match (args_text, handle.inner.history.as_ref()) {
                (Some(a), Some(h)) if hexe_core::actions::session::slot(&a).is_some() => {
                    hexe_core::actions::session::find_session(h, &host, &service, &scope).await
                }
                _ => None,
            };
            let prepared = {
                let env = PrepareEnv {
                    session: session.as_ref(),
                    policy: &scope,
                    tools: &tools,
                    wordlists: &setup.wordlists,
                    wordlist_problems: &problems,
                    trusted: &trusted,
                    creds: CredEnv {
                        unavailable: status.unavailable(),
                        refs: &refs,
                        picked: cred,
                    },
                };
                setup
                    .registry
                    .prepare_with(&id, &host, &service, &env, &options)
            };
            let prepared = match prepared {
                Ok(p) => match p.unresolved_name().map(str::to_owned) {
                    Some(name) => {
                        let addrs = resolve(&name, service.port).await;
                        p.with_resolved(&addrs, &scope)
                    }
                    None => Ok(p),
                },
                Err(b) => Err(b),
            }
            .map(|p| p.with_upstream_bypass(handle.upstream().is_active()));
            handle
                .inner
                .ui
                .deliver(EngineNotice::Actions {
                    request,
                    result: Ok(ActionsReply::Prepared {
                        result: Box::new(prepared),
                        edit_refused,
                    }),
                })
                .await;
        });
        request
    }

    /// The actions that match at least one of `services` (L10 "Run action
    /// on matching services…"), each with how many it matches and why it
    /// cannot be batched, if it cannot.
    pub fn batch_choices(&self, services: Vec<(Host, Service)>) -> RequestId {
        let svcs: Vec<Service> = services.iter().map(|(_, s)| s.clone()).collect();
        self.spawn(
            move |setup| {
                let mut ids = std::collections::BTreeSet::new();
                for s in &svcs {
                    ids.extend(setup.registry.tools_for(s));
                }
                ids.iter()
                    .filter_map(|id| setup.registry.tool(id).cloned())
                    .collect()
            },
            move |setup, env| ActionsReply::BatchChoices {
                choices: batch_choices(&setup.registry, &services, env),
                run: Box::default(),
            },
        )
    }

    /// Prepares action `id` on every one of `services` it matches (L10),
    /// each exactly as a single run ([`Self::prepare_with`] with the
    /// project's remembered edit; a host without an address resolved and
    /// its addresses scope-checked), and splits them into the runs and the
    /// services skipped ([`BatchPlan`]). Refused for an action that is
    /// never batched. Nothing is run.
    pub fn prepare_batch(&self, id: String, services: Vec<(Host, Service)>) -> RequestId {
        let request = self.handle.next_request();
        let handle = self.handle.clone();
        tokio::spawn(async move {
            let result = prepare_batch(&handle, &id, services).await;
            handle
                .inner
                .ui
                .deliver(EngineNotice::Actions {
                    request,
                    result: Ok(ActionsReply::BatchPrepared(Box::new(result))),
                })
                .await;
        });
        request
    }

    /// Queues an approved run as a job, after checking its targets against
    /// the scope as it is now ([`ApprovedAction::recheck_scope`]): the
    /// scope may have changed while the confirmation was open. Answers
    /// with one [`EngineNotice::Jobs`], like
    /// [`super::jobs::JobsApi::submit`].
    pub fn submit(&self, approved: ApprovedAction) -> RequestId {
        let request = self.handle.next_request();
        let handle = self.handle.clone();
        tokio::spawn(async move {
            let scope = handle.inner.scope.clone();
            // Q7 (QA-1900): the job manager is reached directly here, not
            // through `JobsApi::submit`, so the example project's refusal
            // is repeated (an external tool would leave the machine).
            let refused = handle.refuse_in_example("External tools are");
            let result = match refused.and_then(|()| {
                approved.recheck_scope(&scope).map_err(|e| {
                    tracing::warn!(
                        action = %approved.prepared().action_id(),
                        error = %e,
                        "service action not queued: scope changed after confirmation"
                    );
                    e.to_string()
                })
            }) {
                Err(e) => Err(e),
                Ok(()) => {
                    // L11: the session request is built here, from the
                    // history row the confirm named, checked against the
                    // scope as it is now; it never went to the UI.
                    let session = match approved.prepared().session() {
                        Some(s) => match handle.inner.history.as_ref() {
                            Some(h) => hexe_core::actions::session::session_request(h, s, &scope)
                                .await
                                .map(Some),
                            None => Err("history is unavailable · no session template".to_owned()),
                        },
                        None => Ok(None),
                    };
                    // S6: the secret leaves the keychain only here, into
                    // the job (file / env / marked argument).
                    let secret = match approved.prepared().credential().map(|c| c.id) {
                        Some(id) => handle.inner.creds.secret(id).await.map(Some),
                        None => Ok(None),
                    };
                    match (session, secret) {
                        (Ok(session), Ok(secret)) => handle
                            .inner
                            .jobs
                            .submit(approved.job_request_with(secret, session))
                            .await
                            .map(JobsReply::Submitted)
                            .map_err(|e| e.to_string()),
                        (Err(e), _) | (_, Err(e)) => Err(e),
                    }
                }
            };
            handle
                .inner
                .ui
                .deliver(EngineNotice::Jobs { request, result })
                .await;
        });
        request
    }

    /// "Don't ask again for this action in this project" for `prepared`'s
    /// definition. Refused for intrusive actions and runs that needed a
    /// scope override.
    pub fn trust(&self, prepared: &PreparedAction) -> RequestId {
        let request = self.handle.next_request();
        let handle = self.handle.clone();
        let (id, fingerprint, class) = (
            prepared.action_id().to_owned(),
            prepared.trust_key().to_owned(),
            prepared.class(),
        );
        let allowed = prepared.may_offer_dont_ask();
        tokio::spawn(async move {
            let result = if allowed {
                trust(&handle.inner.actions, &id, &fingerprint, class).await
            } else {
                Err("“Don't ask again” is not available for this action".to_owned())
            };
            handle
                .inner
                .ui
                .deliver(EngineNotice::Actions {
                    request,
                    result: result.map(|()| ActionsReply::Trusted { action_id: id }),
                })
                .await;
        });
        request
    }
}

/// [`ActionsApi::prepare_batch`]'s work, on the engine task.
async fn prepare_batch(
    handle: &EngineHandle,
    id: &str,
    services: Vec<(Host, Service)>,
) -> Result<BatchPlan, String> {
    // Q7 (QA-1900): nothing is resolved or run in the example project.
    handle.refuse_in_example("External tools are")?;
    let slot = &handle.inner.actions;
    let setup = slot.setup();
    let def = setup
        .registry
        .get(id)
        .cloned()
        .ok_or_else(|| "That action is gone · open the menu again".to_owned())?;
    if let Some(r) = BatchRefusal::of(&def) {
        return Err(r.to_string());
    }
    if services.len() > hexe_core::actions::MAX_BATCH {
        return Err(format!(
            "at most {} services at once · narrow the filter",
            hexe_core::actions::MAX_BATCH
        ));
    }
    let wanted: Vec<ToolInfo> = setup
        .registry
        .tool(&def.tool)
        .cloned()
        .into_iter()
        .collect();
    let tools = slot.availability(wanted).await;
    let binary = match tools.get(&def.tool) {
        Some(Availability::Present { path, .. }) => Some(path.clone()),
        _ => None,
    };
    let options = RunOptions {
        wordlist: None,
        // A batch run ignores a refused edit too; the reason is not
        // surfaced per service here (QA-210 covers the single Run ▸).
        args: slot.saved_args(&def, binary.as_deref()).await.0,
        // Batches never run with a session (L11).
        session: false,
        record_live: false,
        // Batches start at the root (F3 is a single run's choice).
        path: None,
    };
    let problems = wordlist_problems(&setup).await;
    let trusted = slot.trusted().await;
    let scope = handle.inner.scope.clone();
    let matching: Vec<(Host, Service)> = services
        .into_iter()
        .filter(|(_, s)| def.matcher.matches(s))
        .collect();
    let prepared: Vec<Result<PreparedAction, Blocked>> = {
        let env = PrepareEnv {
            policy: &scope,
            tools: &tools,
            wordlists: &setup.wordlists,
            wordlist_problems: &problems,
            trusted: &trusted,
            // Never batched with a credential (refused above).
            creds: CredEnv::NONE,
            // Batches never carry a session (L11): refused in core.
            session: None,
        };
        matching
            .iter()
            .map(|(h, s)| hexe_core::actions::prepare_with(&def, h, s, &env, &options))
            .collect()
    };
    // Names of hosts without an address are resolved together (each
    // bounded by RESOLVE_TIMEOUT), then checked like a single run's.
    let mut lookups = tokio::task::JoinSet::new();
    for (i, (p, (_, s))) in prepared.iter().zip(&matching).enumerate() {
        if let Some(name) = p.as_ref().ok().and_then(PreparedAction::unresolved_name) {
            let (name, port) = (name.to_owned(), s.port);
            lookups.spawn(async move { (i, resolve(&name, port).await) });
        }
    }
    let mut resolved: BTreeMap<usize, Vec<IpAddr>> = BTreeMap::new();
    while let Some(done) = lookups.join_next().await {
        if let Ok((i, addrs)) = done {
            resolved.insert(i, addrs);
        }
    }
    let bypass = handle.upstream().is_active();
    let items = prepared
        .into_iter()
        .zip(&matching)
        .enumerate()
        .map(|(i, (p, (h, s)))| {
            let p = match p {
                Ok(p) if p.unresolved_name().is_some() => {
                    let addrs = resolved.remove(&i).unwrap_or_default();
                    p.with_resolved(&addrs, &scope)
                }
                other => other,
            };
            let p = p.map(|p| p.with_upstream_bypass(bypass));
            BatchItem::new(h, s, p)
        })
        .collect();
    BatchPlan::new(&def, items).map_err(|r| r.to_string())
}

/// How long a tool found missing stays missing before it is looked for
/// again (QA-145: reopening the menu after installing it finds it).
pub const MISSING_TTL: Duration = Duration::from_secs(2);

/// Why each configured wordlist cannot be used, checked on the blocking
/// pool (L3, QA-144: a missing file or a directory blocks the row).
async fn wordlist_problems(setup: &ActionSetup) -> BTreeMap<String, &'static str> {
    let lists = setup.wordlists.clone();
    tokio::task::spawn_blocking(move || {
        lists
            .iter()
            .filter_map(|(name, path)| wordlists::check(path).err().map(|e| (name.clone(), e)))
            .collect()
    })
    .await
    .unwrap_or_default()
}

/// The run dialogs' context for `entries` (L3/L5): the configured
/// wordlists with their problems, the usual locations of the ones the rows
/// lack (only existence checks, on the blocking pool) and the job root.
async fn run_context(
    handle: &EngineHandle,
    setup: &ActionSetup,
    problems: &BTreeMap<String, &'static str>,
    entries: &[ActionEntry],
) -> RunContext {
    let wanted: Vec<String> = entries
        .iter()
        .filter_map(|e| match &e.blocked_reason {
            Some(
                BlockReason::WordlistMissing { name } | BlockReason::WordlistInvalid { name, .. },
            ) => Some(name.clone()),
            _ => None,
        })
        .collect();
    let found = tokio::task::spawn_blocking(move || {
        let mut out = BTreeMap::new();
        for name in wanted {
            if out.contains_key(&name) {
                continue;
            }
            if let Some(p) = wordlists::detect(&name) {
                out.insert(name, p);
            }
        }
        out
    })
    .await
    .unwrap_or_default();
    let lists: Vec<(String, PathBuf, Option<&'static str>)> = setup
        .wordlists
        .iter()
        .map(|(name, path)| (name.clone(), path.clone(), problems.get(name).copied()))
        .collect();
    // G2: the Edit command's wordlist field shows each list's size
    // (`common (4.7k lines)`), counted on the blocking pool.
    let infos = tokio::task::spawn_blocking(move || {
        lists
            .into_iter()
            .map(|(name, path, problem)| WordlistInfo {
                lines: problem
                    .is_none()
                    .then(|| wordlists::count_lines(&path))
                    .flatten(),
                name,
                path,
                problem,
            })
            .collect()
    })
    .await
    .unwrap_or_default();
    RunContext {
        wordlists: infos,
        found,
        job_root: handle
            .inner
            .jobs
            .config()
            .temp_dir
            .clone()
            .unwrap_or_else(std::env::temp_dir),
    }
}

/// How long resolving a host's name for the scope check may take.
pub const RESOLVE_TIMEOUT: Duration = Duration::from_secs(3);
/// Most addresses taken from one resolution.
const RESOLVE_MAX: usize = 64;

/// The addresses `name` resolves to (system resolver on the blocking
/// pool, bounded by [`RESOLVE_TIMEOUT`]); empty when it does not resolve.
async fn resolve(name: &str, port: u16) -> Vec<IpAddr> {
    match tokio::time::timeout(RESOLVE_TIMEOUT, tokio::net::lookup_host((name, port))).await {
        Ok(Ok(addrs)) => addrs.take(RESOLVE_MAX).map(|a| a.ip()).collect(),
        Ok(Err(e)) => {
            tracing::debug!(error = %e, "action target name does not resolve");
            Vec::new()
        }
        Err(_) => {
            tracing::debug!("resolving an action target name timed out");
            Vec::new()
        }
    }
}

/// Records one trusted action and saves it in the machine-local store
/// (never in the project folder); the slot's lock serialises the writes.
async fn trust(
    slot: &ActionsSlot,
    id: &str,
    fingerprint: &str,
    class: hexe_core::actions::ActionClass,
) -> Result<(), String> {
    let mut guard = slot.trusted.lock().await;
    let state = slot.load_trusted(&mut guard).await;
    let mut current = state.set.clone();
    if !current.trust(id, fingerprint, class) {
        return Err("cannot remember this action".to_owned());
    }
    if let (Some(store), Some(key)) = (slot.trust_store.clone(), state.key.clone()) {
        let save = current.clone();
        tokio::task::spawn_blocking(move || store.save(&key, &save))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
    }
    state.set = current;
    Ok(())
}
