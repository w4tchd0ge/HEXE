//! Plugins (I2): the engine side of [`EngineHandle::plugins`] and the live
//! dispatch of plugin surfaces onto proxied traffic.
//!
//! The engine owns one [`PluginHost`] (behind a mutex, since the API tasks and
//! the dispatch task both reach it) over one shared [`PluginRegistry`]. The
//! host loads native built-in samples and Rhai scripts discovered under the
//! plugins directory (`<config>/plugins/`), and enables/disables/unloads them
//! live through [`PluginsApi`]. Every call answers with one
//! [`EngineNotice::Plugins`] (a [`PluginsReply`] or error text worded for a
//! toast).
//!
//! **Nothing here runs on the caller's thread** (TV5, QA-2534). Every
//! [`PluginsApi`] call returns at once; the work runs on a thread of its
//! own ([`LOAD_THREAD_NAME`]), which takes the host's mutex only for the
//! bookkeeping around a plugin's `register` and never across it
//! ([`PluginHost::begin_load`] and friends). So a plugin that sits in
//! `register` holds up neither the UI nor the enabling, disabling or
//! unloading of any plugin: it is listed as `LOADING`, asking anything of
//! it but an unload answers `busy`, and an unload forgets it. Such a
//! thread is never joined.
//!
//! The misbehaving demo plugins ([`hexe_core::plugin::faulty`]) join the
//! built-in samples only when the environment says so
//! ([`DEMO_PLUGINS_ENV`]`=faulty`, read on every load).
//!
//! The registry is cloned into the fan-out, which forwards each proxied
//! exchange (when any handler is registered) to a dispatch task
//! ([`spawn_dispatch`]). That task runs the `HttpHandler` and `PassiveCheck`
//! hooks off the UI thread and off the proxy path — a slow or panicking hook
//! never blocks either (rule 5). A hook panic is contained by the registry
//! (rule 6): only the faulting plugin is disabled, and the Extensions tab is
//! told with an unsolicited [`EngineNotice::PluginsChanged`].

use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex, PoisonError};

use hexe_core::net::Target;
use hexe_core::plugin::{
    self, ObservedExchange, Plugin, PluginContext, PluginError, PluginFinding, PluginHost,
    PluginRegistry, Source,
};
use tokio::sync::mpsc;

use super::notice::{EngineNotice, NoticeTx, RequestId};
use super::plugin_packages::{self as packages, Decision, PackageFailure, Packages};
use super::EngineHandle;

/// Longest a discovered Rhai script file may be (bytes). A script is text;
/// anything larger is almost certainly not one.
const MAX_SCRIPT_BYTES: u64 = 256 * 1024;
/// Most scripts loaded from the discovery directory in one pass.
const MAX_SCRIPTS: usize = 64;
/// The name of the threads plugin code is registered on.
pub const LOAD_THREAD_NAME: &str = "hexe-plugin-load";
/// How long a load, enable or reload may run before the Extensions tab is
/// told what is still `LOADING`.
const SLOW_REGISTER: std::time::Duration = std::time::Duration::from_millis(300);
/// The environment variable that adds demo plugins to the built-in
/// samples: a comma-separated list. `faulty` adds the two misbehaving
/// ones ([`hexe_core::plugin::faulty`]), for looking at the error pane,
/// the waiting state and the `LOADING` row. Never set by hexe.
pub const DEMO_PLUGINS_ENV: &str = "HEXE_DEMO_PLUGINS";

/// True when [`DEMO_PLUGINS_ENV`] asks for the misbehaving demo plugins.
fn faulty_demos_wanted() -> bool {
    std::env::var(DEMO_PLUGINS_ENV).is_ok_and(|v| wants_faulty(&v))
}

/// True when `value` (of [`DEMO_PLUGINS_ENV`]) names `faulty`.
fn wants_faulty(value: &str) -> bool {
    value
        .split(',')
        .any(|part| part.trim().eq_ignore_ascii_case("faulty"))
}

/// One loaded plugin as the Extensions tab shows it (I2). A terminal-free
/// projection of [`plugin::PluginView`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginRow {
    /// Stable id (`vendor.name`).
    pub id: String,
    /// Human-readable name.
    pub name: String,
    /// The plugin's own version string.
    pub version: String,
    /// `native` or `Rhai`.
    pub source: &'static str,
    /// The boundary version it was built against (`1.0`).
    pub api_version: String,
    /// `ENABLED` / `DISABLED` / `FAULTED` / `LOADING`.
    pub state: &'static str,
    /// One-line description.
    pub description: String,
    /// The surfaces it registered (`HTTP handler`, `passive check`, …).
    pub surfaces: Vec<&'static str>,
    /// The fault reason when it is FAULTED.
    pub fault: Option<String>,
    /// The transmutation operations it registered (TX-T10), by id.
    pub operations: Vec<String>,
    /// The operations it offered that were refused: `(offered, why)`.
    pub refused_operations: Vec<(String, String)>,
    /// A file-backed plugin's folder or script, access and autoload (PC6);
    /// `None` for a built-in.
    pub pkg: Option<Box<packages::PackageInfo>>,
}

impl PluginRow {
    pub(super) fn from_view(v: &plugin::PluginView) -> Self {
        Self {
            id: v.meta.id.clone(),
            name: v.meta.name.clone(),
            version: v.meta.version.clone(),
            source: v.source.label(),
            api_version: v.meta.api_version.to_string(),
            state: v.state.label(),
            description: v.meta.description.clone(),
            surfaces: v.surfaces.iter().map(|s| s.label()).collect(),
            fault: v.fault.as_ref().map(|f| f.message.clone()),
            operations: v.operations.clone(),
            refused_operations: v.refused_operations.clone(),
            pkg: None,
        }
    }
}

/// What a plugin's hooks produced for one exchange (I2): shown in the
/// Extensions tab's activity log. All text is from the plugin, not traffic.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PluginActivity {
    /// Which tool observed the exchange.
    pub source: &'static str,
    /// Free-form notes from HTTP handlers.
    pub notes: Vec<String>,
    /// How many byte-range annotations the handlers attached.
    pub annotations: usize,
    /// Findings passive checks raised (drafts; the user promotes them).
    pub findings: Vec<PluginFinding>,
    /// The post-receive hook (P0.3) that raised the findings, when a hook
    /// did rather than a plugin.
    pub hook: Option<String>,
    /// The history row the exchange was recorded as, when known (a hook's
    /// flag always knows it; the go-to-id prompt opens it).
    pub row: Option<hexe_core::history::HistoryId>,
}

impl PluginActivity {
    /// The activity line of one host-performed fetch (PC7): who, what,
    /// where and how it went (plugin text and a host name only).
    pub fn fetch(log: &hexe_core::plugin::fetch::FetchLog) -> Self {
        let outcome = match &log.outcome {
            Ok(status) => status.to_string(),
            Err(why) => format!("✗ {why}"),
        };
        Self {
            source: FETCH_SOURCE,
            notes: vec![format!(
                "◇ {} fetch {} {} · {outcome}",
                log.plugin_id, log.method, log.host
            )],
            ..Self::default()
        }
    }

    /// The activity line of a note about a running Oracle provider (PC7,
    /// e.g. a cut answer): HEXE's own text naming the plugin.
    pub fn provider_note(text: &str) -> Self {
        Self {
            source: FETCH_SOURCE,
            notes: vec![text.to_owned()],
            ..Self::default()
        }
    }

    /// True if no hook reported anything.
    pub fn is_empty(&self) -> bool {
        self.notes.is_empty() && self.annotations == 0 && self.findings.is_empty()
    }
}

/// The activity source of a host-performed fetch.
pub const FETCH_SOURCE: &str = "fetch";

/// What a plugins request produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginsReply {
    /// [`PluginsApi::list`], [`PluginsApi::load`], and every state change:
    /// the loaded plugins in load order.
    List(Vec<PluginRow>),
}

/// Why a plugins request was not carried out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginsFailure {
    /// The named plugin's `register` is still running: no failure, the
    /// user is told to wait (in a toast that names the plugin as every
    /// toast about a plugin does).
    Busy(String),
    /// Anything else, worded for a toast.
    Other(String),
    /// A directory plugin's enable, grant, revoke or autoload (PC6).
    Package(Box<PackageFailure>),
}

impl std::fmt::Display for PluginsFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PluginsFailure::Busy(id) => write!(f, "{id} is busy · still starting"),
            PluginsFailure::Other(text) => f.write_str(text),
            PluginsFailure::Package(e) => write!(f, "{e:?}"),
        }
    }
}

/// Called when the loaded plugins or their state changed.
type ChangeHook = Arc<dyn Fn() + Send + Sync>;

/// The engine's plugin host and discovery directory.
pub struct PluginsSlot {
    host: Arc<StdMutex<PluginHost>>,
    /// The host's registry, so nobody takes the host's mutex to reach it.
    registry: PluginRegistry,
    /// Where `.rhai` scripts are discovered (`None`: no config directory).
    dir: Option<PathBuf>,
    /// Told after every load, enable, disable, unload and contained fault
    /// (TV3: the plugin views follow the set of enabled plugins).
    changed: Arc<StdMutex<Vec<ChangeHook>>>,
    /// The settings and stores service (PC2), once the engine started it.
    settings: std::sync::OnceLock<Arc<super::plugin_settings::SettingsSvc>>,
    /// Directory plugins, grants and what runs (PC6).
    packages: Packages,
}

impl std::fmt::Debug for PluginsSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginsSlot")
            .field("dir", &self.dir)
            .finish_non_exhaustive()
    }
}

impl PluginsSlot {
    /// A slot over a fresh registry, discovering `.rhai` scripts under `dir`.
    #[cfg(test)]
    pub fn new(dir: Option<PathBuf>) -> Self {
        Self::with_state(dir, None)
    }

    /// [`PluginsSlot::new`] with hexe's state dir, where the grants are
    /// kept (`<state dir>/plugins/grants.toml`, PC6).
    pub fn with_state(dir: Option<PathBuf>, state: Option<&std::path::Path>) -> Self {
        let registry = PluginRegistry::new();
        Self {
            host: Arc::new(StdMutex::new(PluginHost::new(registry.clone()))),
            registry,
            packages: packages::packages(dir.clone(), state),
            dir,
            changed: Arc::default(),
            settings: std::sync::OnceLock::new(),
        }
    }

    /// The directory plugins' shared state (PC6).
    pub(super) fn packages(&self) -> Packages {
        Arc::clone(&self.packages)
    }

    /// Ties the settings service to this slot (once).
    pub(super) fn set_settings(&self, svc: Arc<super::plugin_settings::SettingsSvc>) {
        let _ = self.settings.set(svc);
    }

    /// The settings service, if the engine started one.
    pub(super) fn settings(&self) -> Option<Arc<super::plugin_settings::SettingsSvc>> {
        self.settings.get().cloned()
    }

    /// Adds a hook [`PluginsSlot::changed`] calls (the views' refresh,
    /// the Oracle provider's retry). It must return at once.
    pub(super) fn on_change(&self, hook: ChangeHook) {
        self.changed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(hook);
    }

    /// Says the loaded plugins or their state changed.
    #[cfg(test)]
    pub(super) fn changed(&self) {
        notify_changed(&self.changed);
    }

    /// The shared registry (cloned into the fan-out for dispatch).
    pub fn registry(&self) -> PluginRegistry {
        self.registry.clone()
    }

    pub(super) fn host(&self) -> Arc<StdMutex<PluginHost>> {
        Arc::clone(&self.host)
    }

    /// What the graph runtime (EG6) calls after a plugin's strikes disabled
    /// it: settle the fault into the host and refresh the Extensions tab,
    /// as the hook dispatcher does after a contained panic.
    pub(super) fn fault_notifier(&self, ui: NoticeTx) -> Arc<dyn Fn() + Send + Sync> {
        let host = self.host();
        let pk = self.packages();
        let changed = Arc::clone(&self.changed);
        Arc::new(move || {
            let faulted = host
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .poll_faults();
            if faulted > 0 {
                ui.offer(EngineNotice::PluginsChanged(rows(&host, &pk)));
                notify_changed(&changed);
            }
        })
    }
}

/// Start (PC6, D3): scans the plugins folder on a plugin thread and loads
/// the directory plugins whose `grants.toml` entry says autoload and whose
/// files still hash to it; nothing else. Those skipped because their files
/// changed are named in one [`EngineNotice::PluginsAutoloadSkipped`]. No
/// dialog can open from here.
pub(super) fn spawn_autoload(slot: &PluginsSlot, ui: NoticeTx) {
    // No plugins folder (tests, the example project): nothing to scan,
    // and nothing is said. QA-2721: `Engine::start` waits for room for
    // its own startup notices, so news at every start (and the views
    // announcement a change wakes) filled a small channel nobody read yet.
    if slot.dir.is_none() {
        return;
    }
    let host = slot.host();
    let pk = slot.packages();
    let changed = Arc::clone(&slot.changed);
    let settings = slot.settings();
    let done = off_thread(move || {
        let before = lock(&host).views().len();
        let (skipped, errors) = packages::autoload(&host, &pk);
        let loaded = lock(&host).views().len() != before;
        // The manifests' settings sections (§13.8) follow the scan.
        if let Some(svc) = settings {
            svc.poke();
        }
        (skipped, errors, loaded, rows(&host, &pk))
    });
    tokio::spawn(async move {
        let Ok((skipped, errors, loaded, rows)) = done.await else {
            return;
        };
        // Said only when something loaded (the list shows its rows when
        // Extensions is first shown otherwise).
        if loaded {
            notify_changed(&changed);
            ui.deliver(EngineNotice::PluginsChanged(rows)).await;
        }
        for e in errors {
            ui.deliver(EngineNotice::Warning(format!("Plugin not loaded · {e}")))
                .await;
        }
        if !skipped.is_empty() {
            ui.deliver(EngineNotice::PluginsAutoloadSkipped(skipped))
                .await;
        }
    });
}

/// Calls the change hooks, outside their lock.
fn notify_changed(changed: &StdMutex<Vec<ChangeHook>>) {
    let hooks = changed
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    for hook in hooks {
        hook();
    }
}

/// Loads the built-in samples into `slot` (tests of the plugin views).
#[cfg(test)]
pub(super) fn load_samples_for_test(slot: &PluginsSlot) {
    let errors = discover_and_load(&slot.host(), &slot.packages(), None, false);
    assert!(errors.is_empty(), "{errors:?}");
}

/// Runs `work` on a thread of its own and hands back its result. Plugin
/// code runs there: the thread is never joined, so a `register` that does
/// not return costs one parked thread and nothing else (the runtime's
/// shutdown does not wait for it).
fn off_thread<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> tokio::sync::oneshot::Receiver<T> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let spawned = std::thread::Builder::new()
        .name(LOAD_THREAD_NAME.to_owned())
        .spawn(move || {
            let _ = tx.send(work());
        });
    if let Err(e) = spawned {
        // The sender is dropped with the closure: the receiver errs.
        tracing::warn!(error = %e, "could not start a plugin thread");
    }
    rx
}

/// The host, whatever a panicking holder left of it.
fn lock(host: &StdMutex<PluginHost>) -> std::sync::MutexGuard<'_, PluginHost> {
    host.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Loads `plugin`: its `register` runs with the host's mutex **free**.
fn load_one(host: &StdMutex<PluginHost>, plugin: Arc<dyn Plugin>) -> Result<(), PluginError> {
    let pending = lock(host).begin_load(plugin)?;
    let registered = pending.run();
    lock(host).finish(pending, registered)
}

/// Enables plugin `id` (its `register`, if it has to run, with the host
/// free). `busy` when another call is still registering it.
fn enable_one(host: &StdMutex<PluginHost>, id: &str) -> Result<(), PluginsFailure> {
    let pending = lock(host).begin_enable(id).map_err(|e| said(&e))?;
    if let Some(pending) = pending {
        let registered = pending.run();
        lock(host)
            .finish(pending, registered)
            .map_err(|e| said(&e))?;
    }
    Ok(())
}

/// Reloads plugin `id`: its registrations are dropped and it registers
/// again; a script (`script.<stem>`) is first read again from its file
/// under `dir`, so an edited script takes effect. A script that no longer
/// compiles is reported and the loaded one stays as it is.
fn reload_one(
    host: &StdMutex<PluginHost>,
    pk: &Packages,
    dir: Option<&PathBuf>,
    id: &str,
) -> Result<(), PluginsFailure> {
    // PC6: a directory plugin is read again from its folder; files that
    // need a new answer are not loaded (an enable asks).
    if packages::is_directory(pk, id) {
        if lock(host).is_busy(id) {
            return Err(PluginsFailure::Busy(id.to_owned()));
        }
        return packages::enable_package(host, pk, id, None, Decision::Answered)
            .map_err(packages::failed);
    }
    let replacement = match script_source(dir, id) {
        Some((meta, source)) => Some(
            plugin::rhai_bridge::load_rhai(meta, &source, plugin::rhai_bridge::Budget::default())
                .map_err(|e| PluginsFailure::Other(e.to_string()))?,
        ),
        None => None,
    };
    let pending = lock(host)
        .begin_reload(id, replacement)
        .map_err(|e| said(&e))?;
    if let Some(pending) = pending {
        let registered = pending.run();
        lock(host)
            .finish(pending, registered)
            .map_err(|e| said(&e))?;
    }
    Ok(())
}

/// The script behind plugin `id`, read again: `None` for a plugin that is
/// no script of the plugins directory (or whose file is gone or too
/// large; the loaded code then registers again).
fn script_source(dir: Option<&PathBuf>, id: &str) -> Option<(plugin::PluginMeta, String)> {
    let stem = id.strip_prefix("script.")?;
    read_scripts(dir)
        .into_iter()
        .find(|(meta, _)| meta.id.strip_prefix("script.") == Some(stem))
}

/// A plugin error as the front end is told it. A busy plugin is no
/// failure: the user is told to wait.
fn said(e: &PluginError) -> PluginsFailure {
    match e {
        PluginError::Busy(id) => PluginsFailure::Busy(id.clone()),
        other => PluginsFailure::Other(other.to_string()),
    }
}

/// The built-in sample plugins the Extensions tab can load (I2): one working
/// sample per launch surface. The native demo covers all three surfaces; the
/// Rhai samples prove the scripting bridge registers through the same boundary.
///
/// `faulty` adds the two that misbehave on purpose
/// ([`hexe_core::plugin::faulty`]); they come last, so the plugin that is
/// slow to register holds up nothing that is loaded with it.
fn builtin_samples(faulty: bool) -> Vec<Result<Arc<dyn Plugin>, String>> {
    let mut samples = vec![
        Ok(plugin::demo::demo_plugin()),
        plugin::demo::rhai_demo_plugin().map_err(|e| e.to_string()),
        plugin::demo::rhai_http_demo_plugin().map_err(|e| e.to_string()),
    ];
    if faulty {
        samples.push(Ok(plugin::faulty::faulty_demo_plugin()));
    }
    samples
}

/// Loads the plugins the host does not yet have: the built-in samples plus
/// every `.rhai` script under `dir` (and, with `faulty`, the misbehaving
/// demos). Returns any load errors (worded for a toast). Never panics on a
/// bad script or a register panic — the host contains both and reports
/// them. Each plugin's `register` runs with the host's mutex free; a
/// plugin another call is still registering is skipped.
fn discover_and_load(
    host: &Arc<StdMutex<PluginHost>>,
    pk: &Packages,
    dir: Option<&PathBuf>,
    faulty: bool,
) -> Vec<String> {
    let mut errors = Vec::new();
    let known = |id: &str| {
        let host = lock(host);
        host.is_loaded(id) || host.is_busy(id)
    };
    let load = |plugin: Arc<dyn Plugin>, errors: &mut Vec<String>| {
        if known(&plugin.meta().id) {
            return;
        }
        match load_one(host, plugin) {
            // Lost a race with another load: it is there, or coming.
            Ok(()) | Err(PluginError::Busy(_) | PluginError::Duplicate(_)) => {}
            Err(e) => errors.push(e.to_string()),
        }
    };
    for sample in builtin_samples(faulty) {
        match sample {
            Ok(p) => load(p, &mut errors),
            Err(e) => errors.push(e),
        }
    }
    for (meta, source) in read_scripts(dir) {
        if known(&meta.id) {
            continue;
        }
        match plugin::rhai_bridge::load_rhai(meta, &source, plugin::rhai_bridge::Budget::default())
        {
            Ok(p) => load(p, &mut errors),
            Err(e) => errors.push(e.to_string()),
        }
    }
    // PC6: the directory plugins that need no question (nothing
    // requested, or answered for these files); one that asks waits for
    // the user's enable.
    packages::rescan(pk);
    for (package, granted) in packages::loadable(pk) {
        if known(&package.manifest.id) {
            continue;
        }
        if let Err(e) = packages::load_loadable(host, pk, &package, &granted) {
            errors.push(e);
        }
    }
    // Last of all: nothing waits behind the one that is slow to register.
    if faulty {
        load(plugin::faulty::slow_start_demo_plugin(), &mut errors);
    }
    errors
}

/// Reads the `.rhai` scripts under `dir` into `(meta, source)` pairs, capped
/// in count and size. A file that cannot be read is skipped (logged). The
/// plugin id is `script.<stem>`.
fn read_scripts(dir: Option<&PathBuf>) -> Vec<(plugin::PluginMeta, String)> {
    let Some(dir) = dir else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("rhai"))
        })
        .collect();
    files.sort();
    files.truncate(MAX_SCRIPTS);
    let mut out = Vec::new();
    for path in files {
        let source = match read_script(&path) {
            Ok(Some(s)) => s,
            Ok(None) => {
                tracing::warn!(path = %path.display(), "skipping oversized plugin script");
                continue;
            }
            Err(e) => {
                tracing::warn!(path = %path.display(), error = %e, "cannot read plugin script");
                continue;
            }
        };
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("script")
            .to_owned();
        out.push((
            plugin::PluginMeta {
                id: format!("script.{stem}"),
                name: stem.clone(),
                version: "—".to_owned(),
                // D9: a bare script is API 1.2 forever.
                api_version: packages::SCRIPT_API,
                description: format!("Rhai script {}", path.display()),
            },
            source,
        ));
    }
    out
}

/// Reads one script file: `Ok(None)` when it is over
/// [`MAX_SCRIPT_BYTES`]. Only a regular file is opened (a FIFO named
/// `*.rhai` would block the read), and the read itself is capped
/// (QA-2585): a file that grows after its size was looked at is never
/// read past the bound.
fn read_script(path: &std::path::Path) -> std::io::Result<Option<String>> {
    use std::io::Read as _;
    let meta = std::fs::metadata(path)?;
    if !meta.is_file() {
        return Err(std::io::Error::other("not a regular file"));
    }
    if meta.len() > MAX_SCRIPT_BYTES {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_SCRIPT_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_SCRIPT_BYTES {
        return Ok(None);
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

/// The loaded plugins' rows, draining any pending faults first so
/// FAULTED shows.
fn host_rows(host: &Arc<StdMutex<PluginHost>>) -> Vec<PluginRow> {
    let mut host = lock(host);
    host.poll_faults();
    host.views().iter().map(PluginRow::from_view).collect()
}

/// The Extensions rows: the loaded plugins, then the directory plugins and
/// scripts that are not loaded (PC6).
pub(super) fn rows(host: &Arc<StdMutex<PluginHost>>, pk: &Packages) -> Vec<PluginRow> {
    let loaded = host_rows(host);
    let registry = lock(host).registry().clone();
    packages::merge_rows(loaded, &registry, pk)
}

/// Request-id access to the plugin host ([`EngineHandle::plugins`]). Every
/// method returns at once and answers with one [`EngineNotice::Plugins`].
#[derive(Debug, Clone, Copy)]
pub struct PluginsApi<'a> {
    handle: &'a EngineHandle,
}

impl<'a> PluginsApi<'a> {
    pub(super) fn new(handle: &'a EngineHandle) -> Self {
        Self { handle }
    }

    fn host(&self) -> Arc<StdMutex<PluginHost>> {
        self.handle.inner.plugins.host()
    }

    /// Runs `work` on a plugin thread and answers `request` with what it
    /// says (the rows, read after it, when it says `Ok`). While it has not
    /// returned after [`SLOW_REGISTER`], the Extensions tab is told the
    /// rows as they are (`LOADING` ones included) and the views follow.
    fn run(
        &self,
        request: RequestId,
        work: impl FnOnce(&Arc<StdMutex<PluginHost>>) -> Result<Vec<String>, PluginsFailure>
            + Send
            + 'static,
    ) {
        let host = self.host();
        let ui = self.handle.inner.ui.clone();
        let changed = Arc::clone(&self.handle.inner.plugins.changed);
        let on_thread = Arc::clone(&host);
        let pk = self.handle.inner.plugins.packages();
        let mut done = off_thread(move || {
            let result = work(&on_thread);
            (result, rows(&on_thread, &pk))
        });
        tokio::spawn(async move {
            let outcome = match tokio::time::timeout(SLOW_REGISTER, &mut done).await {
                Ok(outcome) => outcome,
                Err(_) => {
                    // Still in a plugin's `register`: say what is known.
                    // `try_lock`: this is a runtime thread and must not
                    // wait, whoever holds the host.
                    let now: Option<Vec<PluginRow>> = match host.try_lock() {
                        Ok(mut h) => {
                            h.poll_faults();
                            Some(h.views().iter().map(PluginRow::from_view).collect())
                        }
                        Err(_) => None,
                    };
                    if let Some(now) = now {
                        ui.deliver(EngineNotice::PluginsChanged(now)).await;
                    }
                    notify_changed(&changed);
                    done.await
                }
            };
            notify_changed(&changed);
            let result = match outcome {
                Ok((Ok(warnings), rows)) => {
                    for w in warnings {
                        ui.deliver(EngineNotice::Warning(format!("Plugin not loaded · {w}")))
                            .await;
                    }
                    Ok(PluginsReply::List(rows))
                }
                Ok((Err(e), rows)) => {
                    // The list is still news (a busy plugin is `LOADING`).
                    ui.deliver(EngineNotice::PluginsChanged(rows)).await;
                    Err(e)
                }
                Err(_) => Err(PluginsFailure::Other(
                    "the plugin thread stopped".to_owned(),
                )),
            };
            ui.deliver(EngineNotice::Plugins { request, result }).await;
        });
    }

    /// Loads `plugin` the way [`PluginsApi::load`] loads each one it
    /// finds (tests: a plugin that is slow, stuck or faulty on purpose).
    #[cfg(test)]
    pub fn load_plugin(&self, plugin: Arc<dyn Plugin>) -> RequestId {
        let request = self.handle.next_request();
        self.run(request, move |host| {
            load_one(host, plugin)
                .map(|()| Vec::new())
                .map_err(|e| said(&e))
        });
        request
    }

    /// The loaded plugins, in load order, then the directory plugins and
    /// scripts that are not loaded (the plugins folder is scanned again
    /// first, PC6).
    pub fn list(&self) -> RequestId {
        let request = self.handle.next_request();
        let pk = self.handle.inner.plugins.packages();
        let settings = self.handle.inner.plugins.settings();
        self.run(request, move |_| {
            packages::rescan(&pk);
            // The manifests' settings sections (§13.8) follow the scan.
            if let Some(svc) = settings {
                svc.poke();
            }
            Ok(Vec::new())
        });
        request
    }

    /// Scans the plugins folder again (`extensions.rescan`, PC6): reads
    /// manifests and hashes files, runs no plugin code.
    pub fn rescan(&self) -> RequestId {
        self.list()
    }

    /// Enables directory plugin `id` (PC6): loads it, or reloads it when it
    /// is loaded, with `decision`. `expected` is the hash the user saw:
    /// files that changed since grant and load nothing
    /// ([`PackageFailure::Changed`]).
    pub fn enable_package(
        &self,
        id: String,
        expected: Option<hexe_core::plugin::package::PluginHash>,
        decision: Decision,
    ) -> RequestId {
        let request = self.handle.next_request();
        let pk = self.handle.inner.plugins.packages();
        self.run(request, move |host| {
            if lock(host).is_busy(&id) {
                return Err(PluginsFailure::Busy(id));
            }
            packages::enable_package(host, &pk, &id, expected, decision)
                .map(|()| Vec::new())
                .map_err(packages::failed)
        });
        request
    }

    /// Loads bare script `script.<stem>` alone (PC6: an `UNLOADED` script
    /// row's enable).
    pub fn enable_script(&self, stem: String) -> RequestId {
        let request = self.handle.next_request();
        let dir = self.handle.inner.plugins.dir.clone();
        self.run(request, move |host| {
            let id = format!("script.{stem}");
            let Some((meta, source)) = script_source(dir.as_ref(), &id) else {
                return Err(PluginsFailure::Other(format!("{id} · not found")));
            };
            let p = plugin::rhai_bridge::load_rhai(
                meta,
                &source,
                plugin::rhai_bridge::Budget::default(),
            )
            .map_err(|e| PluginsFailure::Other(e.to_string()))?;
            load_one(host, p).map(|()| Vec::new()).map_err(|e| said(&e))
        });
        request
    }

    /// Grants running directory plugin `id` more of what it requested
    /// (PC6 review dialog): written pinned to `expected`, applied at once.
    pub fn grant_more(
        &self,
        id: String,
        expected: hexe_core::plugin::package::PluginHash,
        caps: Vec<hexe_core::plugin::Capability>,
    ) -> RequestId {
        let request = self.handle.next_request();
        let pk = self.handle.inner.plugins.packages();
        self.run(request, move |host| {
            packages::grant_more(host, &pk, &id, expected, caps)
                .map(|()| Vec::new())
                .map_err(packages::failed)
        });
        request
    }

    /// Withdraws `cap` from plugin `id` at once (PC6); never unloads it.
    pub fn revoke(&self, id: String, cap: hexe_core::plugin::Capability) -> RequestId {
        let request = self.handle.next_request();
        let pk = self.handle.inner.plugins.packages();
        self.run(request, move |host| {
            packages::revoke(host, &pk, &id, &cap)
                .map(|()| Vec::new())
                .map_err(packages::failed)
        });
        request
    }

    /// Turns autoload on or off for plugin `id` (PC6, pinned to its hash).
    pub fn set_autoload(&self, id: String, on: bool) -> RequestId {
        let request = self.handle.next_request();
        let pk = self.handle.inner.plugins.packages();
        self.run(request, move |host| {
            packages::set_autoload(host, &pk, &id, on)
                .map(|_| Vec::new())
                .map_err(packages::failed)
        });
        request
    }

    /// Discovers and loads the built-in samples and every `.rhai` script in
    /// the plugins directory (skipping any already loaded); reads files off
    /// the UI thread. Answers with the loaded list (load errors go to a
    /// toast through [`EngineNotice::Warning`]). With
    /// [`DEMO_PLUGINS_ENV`]`=faulty` in the environment the misbehaving
    /// demo plugins are loaded too.
    pub fn load(&self) -> RequestId {
        let request = self.handle.next_request();
        let dir = self.handle.inner.plugins.dir.clone();
        let pk = self.handle.inner.plugins.packages();
        let settings = self.handle.inner.plugins.settings();
        self.run(request, move |host| {
            let errors = discover_and_load(host, &pk, dir.as_ref(), faulty_demos_wanted());
            if let Some(svc) = settings {
                svc.poke();
            }
            Ok(errors)
        });
        request
    }

    /// Installs the plugin in the ZIP archive at `archive` into the plugins
    /// folder (PC11), off the UI thread. Answers with the rows (the new
    /// plugin `UNLOADED`, its enable asking for consent as usual) or why
    /// nothing was installed. `overwrite` replaces an installed plugin of
    /// that id, unloading what was loaded from it.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the Extensions action waits for ST5 (PC11 UI)")
    )]
    pub fn install_zip(&self, archive: PathBuf, overwrite: bool) -> RequestId {
        let request = self.handle.next_request();
        let pk = self.handle.inner.plugins.packages();
        let settings = self.handle.inner.plugins.settings();
        self.run(request, move |host| {
            packages::install_zip(host, &pk, &archive, overwrite)?;
            // The manifest's settings section (§13.8) follows the scan.
            if let Some(svc) = settings {
                svc.poke();
            }
            Ok(Vec::new())
        });
        request
    }

    /// Enables a plugin (clearing a fault), re-registering it live when
    /// its registrations were dropped.
    pub fn enable(&self, id: String) -> RequestId {
        let request = self.handle.next_request();
        self.run(request, move |host| {
            enable_one(host, &id).map(|()| Vec::new())
        });
        request
    }

    /// Reloads a plugin: drops its registrations and registers it again
    /// (its views come back as new tabs under the same keys); a script is
    /// read again from its file first.
    pub fn reload(&self, id: String) -> RequestId {
        let request = self.handle.next_request();
        let dir = self.handle.inner.plugins.dir.clone();
        let pk = self.handle.inner.plugins.packages();
        self.run(request, move |host| {
            reload_one(host, &pk, dir.as_ref(), &id).map(|()| Vec::new())
        });
        request
    }

    /// Disables a plugin, dropping its registrations (keeping it loaded).
    pub fn disable(&self, id: String) -> RequestId {
        let request = self.handle.next_request();
        self.run(request, move |host| {
            let mut h = lock(host);
            if h.is_busy(&id) {
                return Err(said(&PluginError::Busy(id)));
            }
            h.disable(&id);
            Ok(Vec::new())
        });
        request
    }

    /// Unloads a plugin, dropping all its registrations. A plugin that is
    /// still registering is forgotten: what it registers is dropped when
    /// its `register` returns.
    pub fn unload(&self, id: String) -> RequestId {
        let request = self.handle.next_request();
        let pk = self.handle.inner.plugins.packages();
        self.run(request, move |host| {
            lock(host).unload(&id);
            packages::forget(&pk, &id);
            Ok(Vec::new())
        });
        request
    }
}

/// A clone of the registry plus a channel to the dispatch task, held by the
/// fan-out. Cheap to construct; forwards an exchange only when a handler is
/// registered, so a session with no plugins pays nothing.
#[derive(Clone)]
pub struct Dispatcher {
    registry: PluginRegistry,
    tx: mpsc::UnboundedSender<DispatchJob>,
    passive: PassiveGate,
}

impl std::fmt::Debug for Dispatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Dispatcher").finish_non_exhaustive()
    }
}

/// True when the scanner's passive runner reads this proxied exchange (in
/// scope, passive checks on): its plugin passive checks then run there,
/// once, and their result reaches the activity log from the runner (SC2).
pub type PassiveTakes = Arc<dyn Fn(&Target, &hexe_core::http::HttpMessage) -> bool + Send + Sync>;

/// Where the engine puts [`PassiveTakes`] once the passive runner exists
/// (the dispatcher is spawned before it).
pub type PassiveGate = Arc<std::sync::OnceLock<PassiveTakes>>;

/// One exchange handed to the dispatch task (bytes cloned so the recorder is
/// never delayed by a hook).
struct DispatchJob {
    request: hexe_core::http::HttpMessage,
    response: Option<hexe_core::http::HttpMessage>,
    source: Source,
    /// Where it went (a proxied exchange), for the passive gate.
    target: Option<Target>,
}

impl Dispatcher {
    /// Forwards `exchange` to the dispatch task when at least one handler is
    /// registered (nothing otherwise, so no bytes are cloned). `truncated`
    /// exchanges are skipped (the proxy already skipped its own hooks).
    /// The fan-out uses [`Dispatcher::offer_to`] (with the target); tests
    /// use this.
    #[cfg(test)]
    pub fn offer(
        &self,
        request: &hexe_core::http::HttpMessage,
        response: Option<&hexe_core::http::HttpMessage>,
    ) {
        if self.registry.handler_count() == 0 {
            return;
        }
        let _ = self.tx.send(DispatchJob {
            request: request.clone(),
            response: response.cloned(),
            source: Source::Proxy,
            target: None,
        });
    }

    /// [`offer`](Self::offer) for a proxied exchange to `target`: its plugin
    /// passive checks are left to the scanner's passive runner when that
    /// reads it (SC2: a check runs once per row).
    pub fn offer_to(
        &self,
        target: &Target,
        request: &hexe_core::http::HttpMessage,
        response: Option<&hexe_core::http::HttpMessage>,
    ) {
        if self.registry.handler_count() == 0 {
            return;
        }
        let _ = self.tx.send(DispatchJob {
            request: request.clone(),
            response: response.cloned(),
            source: Source::Proxy,
            target: Some(target.clone()),
        });
    }

    /// The slot the engine fills with the passive runner's gate.
    pub fn passive_gate(&self) -> PassiveGate {
        Arc::clone(&self.passive)
    }
}

/// Spawns the dispatch task and returns a [`Dispatcher`] for the fan-out.
/// Runs each exchange's `HttpHandler` and `PassiveCheck` hooks off the UI
/// thread, emitting an [`EngineNotice::PluginActivity`] when they report
/// anything and an [`EngineNotice::PluginsChanged`] when one faults.
pub fn spawn_dispatch(slot: &PluginsSlot, ui: NoticeTx) -> Dispatcher {
    let registry = slot.registry();
    let host = slot.host();
    let pk = slot.packages();
    let changed = Arc::clone(&slot.changed);
    let (tx, mut rx) = mpsc::unbounded_channel::<DispatchJob>();
    let registry_for_task = registry.clone();
    let passive: PassiveGate = Arc::default();
    let gate = Arc::clone(&passive);
    tokio::spawn(async move {
        while let Some(job) = rx.recv().await {
            let cx = PluginContext::new(job.source);
            let mut notes = Vec::new();
            let mut annotations = 0usize;
            for outcome in registry_for_task.on_request(&job.request, &cx) {
                notes.extend(outcome.notes);
                annotations += outcome.annotations.len();
            }
            if let Some(resp) = &job.response {
                for outcome in registry_for_task.on_response(&job.request, resp, &cx) {
                    notes.extend(outcome.notes);
                    annotations += outcome.annotations.len();
                }
            }
            let exchange = ObservedExchange {
                request: &job.request,
                response: job.response.as_ref(),
                source: job.source,
            };
            // SC2: an exchange the passive runner reads has its passive
            // checks run there (once), reported from there.
            let runner_takes = match (&job.target, gate.get()) {
                (Some(t), Some(takes)) => takes(t, &job.request),
                _ => false,
            };
            let findings = if runner_takes {
                Vec::new()
            } else {
                registry_for_task.passive_findings(&exchange, &cx)
            };

            let activity = PluginActivity {
                source: source_label(job.source),
                notes,
                annotations,
                findings,
                hook: None,
                row: None,
            };
            if !activity.is_empty() {
                ui.offer(EngineNotice::PluginActivity(Box::new(activity)));
            }
            // A hook may have panicked and been contained: settle the fault
            // into the host and tell the Extensions tab.
            let faulted = {
                let mut h = host.lock().unwrap_or_else(PoisonError::into_inner);
                h.poll_faults()
            };
            if faulted > 0 {
                let updated = rows(&host, &pk);
                ui.offer(EngineNotice::PluginsChanged(updated));
                // TV3: a faulted plugin's views show its fault.
                notify_changed(&changed);
            }
        }
    });
    Dispatcher {
        registry,
        tx,
        passive,
    }
}

/// Short label for a hook's [`Source`].
fn source_label(source: Source) -> &'static str {
    match source {
        Source::Proxy => "Proxy",
        Source::Recast => "Recast",
        Source::Ritual => "Ritual",
        Source::Other => "other",
        _ => "other",
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use hexe_core::http::HttpMessage;

    use super::*;
    use crate::engine::notice::{self, EngineNotice};

    const REQ: &[u8] = b"GET / HTTP/1.1\r\nHost: shop.test\r\n\r\n";
    const RESP: &[u8] = b"HTTP/1.1 200 OK\r\nSet-Cookie: s=abc\r\nContent-Length: 0\r\n\r\n";

    #[test]
    fn discover_loads_the_built_in_samples() {
        let slot = PluginsSlot::new(None);
        let errors = discover_and_load(&slot.host(), &slot.packages(), None, false);
        assert!(errors.is_empty(), "{errors:?}");
        let list = host_rows(&slot.host());
        let ids: Vec<&str> = list.iter().map(|r| r.id.as_str()).collect();
        assert!(ids.contains(&"hexe.demo"));
        assert!(ids.contains(&"hexe.demo.rhai"));
        assert!(ids.contains(&"hexe.demo.rhai_http"));
        // Re-running is idempotent (already-loaded skipped).
        assert!(discover_and_load(&slot.host(), &slot.packages(), None, false).is_empty());
        assert_eq!(host_rows(&slot.host()).len(), 3);
    }

    #[test]
    fn a_rhai_script_in_the_dir_loads_and_a_bad_one_faults() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("ok.rhai"), "fn inspect(msg) { [] }").unwrap();
        std::fs::write(
            dir.path().join("bad.rhai"),
            "fn inspect(msg) { this is not rhai",
        )
        .unwrap();
        let slot = PluginsSlot::new(Some(dir.path().to_path_buf()));
        let errors = discover_and_load(&slot.host(), &slot.packages(), slot.dir.as_ref(), false);
        // The bad script is one error; the good one loaded.
        assert_eq!(errors.len(), 1, "{errors:?}");
        let list = host_rows(&slot.host());
        assert!(list.iter().any(|r| r.id == "script.ok"));
        assert!(!list.iter().any(|r| r.id == "script.bad"));
    }

    /// QA-2721: an autoload that loads nothing says nothing and wakes no
    /// one. `Engine::start` waits for room for its own startup notices, so
    /// news from here filled a small channel nobody read yet and the start
    /// never returned.
    #[tokio::test]
    async fn an_autoload_that_loads_nothing_says_nothing() {
        let empty = tempfile::tempdir().unwrap();
        for dir in [None, Some(empty.path().to_path_buf())] {
            let slot = PluginsSlot::new(dir.clone());
            let woken = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let w = Arc::clone(&woken);
            slot.on_change(Arc::new(move || {
                w.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }));
            let (ui, mut rx) = notice::channel(1);
            spawn_autoload(&slot, ui);
            let got = tokio::time::timeout(Duration::from_millis(500), rx.recv()).await;
            assert!(
                !matches!(got, Ok(Some(_))),
                "{dir:?}: the autoload said {got:?}"
            );
            assert_eq!(
                woken.load(std::sync::atomic::Ordering::SeqCst),
                0,
                "{dir:?}"
            );
        }
    }

    #[tokio::test]
    async fn dispatch_runs_http_handler_and_passive_check() {
        let slot = PluginsSlot::new(None);
        discover_and_load(&slot.host(), &slot.packages(), None, false);
        let (ui, mut rx) = notice::channel(16);
        let dispatcher = spawn_dispatch(&slot, ui);
        let req = HttpMessage::request(REQ.to_vec());
        let resp = HttpMessage::response(RESP.to_vec());
        dispatcher.offer(&req, Some(&resp));
        let notice = tokio::time::timeout(crate::testkit::engine::WAIT, rx.recv())
            .await
            .expect("activity notice")
            .expect("channel open");
        match notice {
            EngineNotice::PluginActivity(a) => {
                // The cookie handler annotated the insecure Set-Cookie and the
                // header-hygiene check raised a finding.
                assert!(a.annotations > 0, "{a:?}");
                assert!(!a.findings.is_empty(), "{a:?}");
            }
            other => panic!("expected PluginActivity, got {other:?}"),
        }
    }

    /// SC2: a row the passive runner reads has its plugin passive checks
    /// run there, once; the dispatcher then reports no findings of its own
    /// (the handlers still run).
    #[tokio::test]
    async fn a_row_the_passive_runner_takes_is_not_checked_twice() {
        let slot = PluginsSlot::new(None);
        discover_and_load(&slot.host(), &slot.packages(), None, false);
        let (ui, mut rx) = notice::channel(16);
        let dispatcher = spawn_dispatch(&slot, ui);
        let takes: PassiveTakes = Arc::new(|_, _| true);
        assert!(dispatcher.passive_gate().set(takes).is_ok());
        let req = HttpMessage::request(REQ.to_vec());
        let resp = HttpMessage::response(RESP.to_vec());
        let target = Target::new(hexe_core::net::Scheme::Http, "shop.test", 80);
        dispatcher.offer_to(&target, &req, Some(&resp));
        let notice = tokio::time::timeout(crate::testkit::engine::WAIT, rx.recv())
            .await
            .expect("activity notice")
            .expect("channel open");
        match notice {
            EngineNotice::PluginActivity(a) => {
                assert!(a.annotations > 0, "the handlers still run: {a:?}");
                assert!(a.findings.is_empty(), "checked twice: {a:?}");
            }
            other => panic!("expected PluginActivity, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn no_handlers_means_no_dispatch() {
        let slot = PluginsSlot::new(None);
        let (ui, mut rx) = notice::channel(16);
        let dispatcher = spawn_dispatch(&slot, ui);
        let req = HttpMessage::request(REQ.to_vec());
        dispatcher.offer(&req, None);
        // Nothing is loaded, so nothing is forwarded or reported.
        let r = tokio::time::timeout(Duration::from_millis(200), rx.recv()).await;
        assert!(r.is_err(), "no activity without handlers");
    }

    #[tokio::test]
    async fn a_panicking_hook_disables_only_that_plugin() {
        let slot = PluginsSlot::new(None);
        discover_and_load(&slot.host(), &slot.packages(), None, false);
        // Add a plugin whose passive check panics.
        slot.host()
            .lock()
            .unwrap()
            .load(hexe_core::plugin::demo::panicking_demo_plugin())
            .unwrap();
        let (ui, mut rx) = notice::channel(16);
        let dispatcher = spawn_dispatch(&slot, ui);
        let req = HttpMessage::request(REQ.to_vec());
        let resp = HttpMessage::response(RESP.to_vec());
        dispatcher.offer(&req, Some(&resp));

        // Drain notices until the fault-driven refresh arrives.
        let mut faulted = None;
        for _ in 0..4 {
            match tokio::time::timeout(crate::testkit::engine::WAIT, rx.recv()).await {
                Ok(Some(EngineNotice::PluginsChanged(rows))) => {
                    faulted = Some(rows);
                    break;
                }
                Ok(Some(_)) => continue,
                _ => break,
            }
        }
        let rows = faulted.expect("a PluginsChanged after the contained panic");
        let panic = rows.iter().find(|r| r.id == "hexe.demo.panic").unwrap();
        assert_eq!(panic.state, "FAULTED");
        // The healthy demo plugin is untouched.
        let demo = rows.iter().find(|r| r.id == "hexe.demo").unwrap();
        assert_eq!(demo.state, "ENABLED");
    }

    // ---- TV5: the lifecycle never waits for plugin code (QA-2534) ----------

    use std::sync::Condvar;

    use crate::testkit::RealEngine;

    /// `(register is running, it may return)`, and what wakes on a change.
    type Gate = Arc<(StdMutex<(bool, bool)>, Condvar)>;

    /// A plugin whose `register` waits until the test lets it go.
    struct Stuck {
        gate: Gate,
    }

    impl Stuck {
        fn new() -> (Arc<Self>, Gate) {
            let gate: Gate = Arc::new((StdMutex::new((false, false)), Condvar::new()));
            (Arc::new(Self { gate: gate.clone() }), gate)
        }
    }

    impl Plugin for Stuck {
        fn meta(&self) -> plugin::PluginMeta {
            plugin::PluginMeta {
                id: "test.stuck".to_owned(),
                name: "Stuck".to_owned(),
                version: "1".to_owned(),
                api_version: plugin::API_VERSION,
                description: String::new(),
            }
        }

        fn register(&self, _r: &plugin::Registrar<'_>) -> Result<(), PluginError> {
            let (lock, cv) = &*self.gate;
            let mut g = lock.lock().unwrap();
            g.0 = true;
            cv.notify_all();
            // Bounded, so a failing test still ends.
            let _g = cv
                .wait_timeout_while(g, Duration::from_secs(60), |g| !g.1)
                .unwrap();
            Ok(())
        }
    }

    /// Waits until `register` of the stuck plugin is running.
    fn entered(gate: &(StdMutex<(bool, bool)>, Condvar)) {
        let (lock, cv) = gate;
        let (g, timeout) = cv
            .wait_timeout_while(lock.lock().unwrap(), Duration::from_secs(20), |g| !g.0)
            .unwrap();
        assert!(!timeout.timed_out() && g.0, "register never ran");
    }

    fn release(gate: &(StdMutex<(bool, bool)>, Condvar)) {
        let (lock, cv) = gate;
        lock.lock().unwrap().1 = true;
        cv.notify_all();
    }

    /// The answer to `request`.
    async fn answer(rig: &mut RealEngine, request: RequestId) -> Result<Vec<PluginRow>, String> {
        let n = rig
            .wait_for(
                "the plugins reply",
                |n| matches!(n, EngineNotice::Plugins { request: r, .. } if *r == request),
            )
            .await;
        match n {
            EngineNotice::Plugins { result, .. } => result
                .map(|PluginsReply::List(rows)| rows)
                .map_err(|e| e.to_string()),
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn an_archive_installs_through_the_handle_off_the_ui_thread() {
        use hexe_core::plugin::install::testkit::{zip_of, E};
        let config = tempfile::tempdir().unwrap();
        let plugins = config.path().join("plugins");
        let dir = plugins.clone();
        let mut rig =
            RealEngine::start_with(crate::engine::notice::UI_CHANNEL_CAPACITY, move |o| {
                o.plugins_dir = Some(dir)
            })
            .await;
        let handle = rig.engine.handle();
        let archive = config.path().join("acme.zip");
        let manifest = "[plugin]\nid = \"acme.handle\"\nname = \"A\"\nversion = \"1\"\n\
                        api = \"1.6\"\nruntime = \"rhai\"\nentry = \"main.rhai\"\n";
        std::fs::write(
            &archive,
            zip_of(&[
                E::file("plugin.toml", manifest.as_bytes()),
                E::file("main.rhai", b"fn inspect(msg) { [] }\n"),
            ]),
        )
        .unwrap();
        let started = crate::testkit::cpu::Work::start();
        let request = handle.plugins().install_zip(archive.clone(), false);
        assert!(started.cpu() < Duration::from_secs(2), "install waited");
        let rows = answer(&mut rig, request).await.unwrap();
        assert_eq!(state_of(&rows, "acme.handle"), Some("UNLOADED"));
        assert!(plugins.join("acme.handle").join("main.rhai").is_file());
        // Again without overwrite: refused, said.
        let again = handle.plugins().install_zip(archive, false);
        let err = answer(&mut rig, again).await.unwrap_err();
        assert!(
            err.starts_with("Plugin not installed · acme.handle"),
            "{err}"
        );
    }

    fn state_of<'a>(rows: &'a [PluginRow], id: &str) -> Option<&'a str> {
        rows.iter().find(|r| r.id == id).map(|r| r.state)
    }

    #[tokio::test]
    async fn a_plugin_stuck_in_register_holds_up_no_enable_disable_or_unload() {
        let mut rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        let rows = answer(&mut rig, handle.plugins().load()).await.unwrap();
        assert_eq!(state_of(&rows, "hexe.demo"), Some("ENABLED"));

        // A load that sits in `register`, started the way the engine
        // starts one: on a plugin thread, the host's mutex free.
        let (stuck, gate) = Stuck::new();
        let host = handle.inner.plugins.host();
        let loading = {
            let host = Arc::clone(&host);
            off_thread(move || load_one(&host, stuck))
        };
        entered(&gate);

        // Each call returns at once (this is the thread the UI calls
        // from) and is answered while `register` has not returned.
        let started = std::time::Instant::now();
        let disable = handle.plugins().disable("hexe.demo".to_owned());
        // `register` stays stuck until the gate opens: a call that waited for
        // it would not return at all.
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "disable waited"
        );
        let rows = answer(&mut rig, disable).await.unwrap();
        assert_eq!(state_of(&rows, "hexe.demo"), Some("DISABLED"));
        // The stuck one is listed, and says what it is doing.
        assert_eq!(state_of(&rows, "test.stuck"), Some("LOADING"));

        let rows = answer(&mut rig, handle.plugins().enable("hexe.demo".to_owned()))
            .await
            .unwrap();
        assert_eq!(state_of(&rows, "hexe.demo"), Some("ENABLED"));
        let rows = answer(&mut rig, handle.plugins().reload("hexe.demo".to_owned()))
            .await
            .unwrap();
        assert_eq!(state_of(&rows, "hexe.demo"), Some("ENABLED"));
        let rows = answer(&mut rig, handle.plugins().list()).await.unwrap();
        assert_eq!(state_of(&rows, "test.stuck"), Some("LOADING"));

        // Asked of the stuck plugin itself: busy, said, not a hang.
        for ask in 0..3 {
            let id = "test.stuck".to_owned();
            let request = match ask {
                0 => handle.plugins().enable(id),
                1 => handle.plugins().disable(id),
                _ => handle.plugins().reload(id),
            };
            let err = answer(&mut rig, request).await.unwrap_err();
            assert_eq!(err, "test.stuck is busy · still starting");
        }
        // A second load skips it and answers.
        let rows = answer(&mut rig, handle.plugins().load()).await.unwrap();
        assert_eq!(state_of(&rows, "test.stuck"), Some("LOADING"));

        // An unload forgets it, though its `register` still runs.
        let rows = answer(&mut rig, handle.plugins().unload("test.stuck".to_owned()))
            .await
            .unwrap();
        assert_eq!(state_of(&rows, "test.stuck"), None);
        let rows = answer(&mut rig, handle.plugins().unload("hexe.demo".to_owned()))
            .await
            .unwrap();
        assert_eq!(state_of(&rows, "hexe.demo"), None);

        // `register` returns at last: nothing comes back.
        release(&gate);
        tokio::time::timeout(Duration::from_secs(20), loading)
            .await
            .expect("the load ends")
            .expect("the thread answers")
            .expect("an unloaded plugin's late register is no error");
        let rows = answer(&mut rig, handle.plugins().list()).await.unwrap();
        assert_eq!(state_of(&rows, "test.stuck"), None);
        // Shutdown does not wait for anything of it either.
        rig.shutdown(Duration::from_secs(5)).await;
    }

    #[tokio::test]
    async fn a_slow_register_is_announced_as_loading_before_it_ends() {
        let mut rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        let (stuck, gate) = Stuck::new();
        // Through the API's own path: `run` with a load of the one plugin.
        let request = handle.plugins().load_plugin(stuck);
        entered(&gate);
        // Not asked for: the list with the `LOADING` row.
        let n = rig
            .wait_for("the LOADING row", |n| {
                matches!(n, EngineNotice::PluginsChanged(rows)
                    if state_of(rows, "test.stuck") == Some("LOADING"))
            })
            .await;
        assert!(matches!(n, EngineNotice::PluginsChanged(_)));
        release(&gate);
        let rows = answer(&mut rig, request).await.unwrap();
        assert_eq!(state_of(&rows, "test.stuck"), Some("ENABLED"));
        rig.shutdown(Duration::from_secs(5)).await;
    }

    #[test]
    fn the_faulty_demos_load_only_when_asked_for() {
        assert!(wants_faulty("faulty"));
        assert!(wants_faulty(" Faulty ,x"));
        assert!(!wants_faulty(""));
        assert!(!wants_faulty("1"));
        assert!(!wants_faulty("faultyish"));
        let ids = |faulty: bool| -> Vec<String> {
            builtin_samples(faulty)
                .into_iter()
                .map(|p| p.unwrap().meta().id)
                .collect()
        };
        assert!(!ids(false).iter().any(|id| id.contains("faulty")));
        assert!(ids(true).contains(&plugin::faulty::FAULTY_ID.to_owned()));
        // By default nothing of them is loaded.
        let slot = PluginsSlot::new(None);
        discover_and_load(&slot.host(), &slot.packages(), None, false);
        let list = host_rows(&slot.host());
        assert!(!list
            .iter()
            .any(|r| r.id == plugin::faulty::FAULTY_ID || r.id == plugin::faulty::SLOW_START_ID));
    }

    #[test]
    fn a_reload_reads_a_script_again_and_keeps_the_old_one_when_it_is_broken() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("t.rhai");
        let view = |row: &str| {
            format!(
                "fn views() {{ [#{{ id: \"v\", panes: [#{{ kind: \"list\" }}] }}] }}\n\
                 fn view(id) {{ #{{ panes: [#{{ kind: \"list\", rows: [\"{row}\"] }}] }} }}"
            )
        };
        std::fs::write(&file, view("one")).unwrap();
        let slot = PluginsSlot::new(Some(dir.path().to_path_buf()));
        assert!(
            discover_and_load(&slot.host(), &slot.packages(), slot.dir.as_ref(), false).is_empty()
        );
        let registry = slot.registry();
        let vid = plugin::ViewId::new("v").unwrap();
        let shown = |registry: &PluginRegistry| -> String {
            let model = registry.view_model("script.t", &vid).unwrap();
            match &model.panes[0] {
                plugin::view::PaneModel::List { rows, .. } => rows[0].text(),
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(shown(&registry), "one");
        let generation = |registry: &PluginRegistry| {
            registry
                .views()
                .iter()
                .find(|v| v.plugin_id == "script.t")
                .map(|v| v.generation)
        };
        let before = generation(&registry);
        assert!(before.is_some());
        // Edited: a reload shows the new code, as a new registration.
        std::fs::write(&file, view("two")).unwrap();
        reload_one(
            &slot.host(),
            &slot.packages(),
            slot.dir.as_ref(),
            "script.t",
        )
        .unwrap();
        assert_eq!(shown(&registry), "two");
        assert_ne!(generation(&registry), before);
        // Broken: said, and what was loaded stays.
        std::fs::write(&file, "fn views( {").unwrap();
        let err = reload_one(
            &slot.host(),
            &slot.packages(),
            slot.dir.as_ref(),
            "script.t",
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("script.t"), "{err}");
        assert_eq!(shown(&registry), "two");
        // A native plugin registers again from the code it has.
        discover_and_load(&slot.host(), &slot.packages(), None, false);
        reload_one(
            &slot.host(),
            &slot.packages(),
            slot.dir.as_ref(),
            "hexe.demo",
        )
        .unwrap();
        assert!(host_rows(&slot.host())
            .iter()
            .any(|r| r.id == "hexe.demo" && r.state == "ENABLED"));
    }

    /// QA-2581: a reload whose `register` fails (the edited script's
    /// `views()` throws) leaves the row FAULTED with the reason, no
    /// surfaces and no views; a later good reload recovers it.
    #[test]
    fn a_reload_whose_register_fails_is_a_faulted_row_with_the_reason() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("t.rhai");
        let good = "fn views() { [#{ id: \"v\", panes: [#{ kind: \"list\" }] }] }\n\
                    fn view(id) { #{ panes: [#{ kind: \"list\", rows: [\"one\"] }] } }";
        std::fs::write(&file, good).unwrap();
        let slot = PluginsSlot::new(Some(dir.path().to_path_buf()));
        assert!(
            discover_and_load(&slot.host(), &slot.packages(), slot.dir.as_ref(), false).is_empty()
        );
        let row = |slot: &PluginsSlot| -> PluginRow {
            host_rows(&slot.host())
                .into_iter()
                .find(|r| r.id == "script.t")
                .expect("listed")
        };
        assert_eq!(row(&slot).state, "ENABLED");

        std::fs::write(
            &file,
            "fn views() { throw \"no views today\"; }\nfn view(id) { #{} }",
        )
        .unwrap();
        let err = reload_one(
            &slot.host(),
            &slot.packages(),
            slot.dir.as_ref(),
            "script.t",
        )
        .unwrap_err();
        assert!(matches!(err, PluginsFailure::Other(_)), "{err:?}");
        let faulted = row(&slot);
        assert_eq!(faulted.state, "FAULTED");
        assert!(faulted.surfaces.is_empty(), "{faulted:?}");
        let reason = faulted.fault.expect("the row says why");
        assert!(err.to_string().starts_with(&reason), "{reason} / {err}");
        assert!(slot
            .registry()
            .views()
            .iter()
            .all(|v| v.plugin_id != "script.t"));

        std::fs::write(&file, good).unwrap();
        reload_one(
            &slot.host(),
            &slot.packages(),
            slot.dir.as_ref(),
            "script.t",
        )
        .unwrap();
        let back = row(&slot);
        assert_eq!(back.state, "ENABLED");
        assert!(back.fault.is_none() && !back.surfaces.is_empty());
        assert!(slot
            .registry()
            .views()
            .iter()
            .any(|v| v.plugin_id == "script.t"));
    }

    /// QA-2585: a reload empties a script's store also when its file is
    /// gone (the loaded code registers again).
    #[test]
    fn a_reload_empties_the_store_when_the_script_file_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("t.rhai");
        std::fs::write(
            &file,
            "fn views() { [#{ id: \"v\", panes: [#{ kind: \"list\" }] }] }\n\
             fn view(id) { let n = state_get(\"n\");\n\
               #{ panes: [#{ kind: \"list\", rows: [if n == () { \"empty\" } else { \"kept\" }] }] } }\n\
             fn on_view_event(id, ev) { state_set(\"n\", 1); #{} }",
        )
        .unwrap();
        let slot = PluginsSlot::new(Some(dir.path().to_path_buf()));
        assert!(
            discover_and_load(&slot.host(), &slot.packages(), slot.dir.as_ref(), false).is_empty()
        );
        let registry = slot.registry();
        let vid = plugin::ViewId::new("v").unwrap();
        let shown = |registry: &PluginRegistry| -> String {
            let model = registry.view_model("script.t", &vid).unwrap();
            match &model.panes[0] {
                plugin::view::PaneModel::List { rows, .. } => rows[0].text(),
                other => panic!("{other:?}"),
            }
        };
        registry
            .view_event(
                "script.t",
                &vid,
                plugin::ViewEvent::Invoke {
                    action: plugin::view::ActionId("a".to_owned()),
                },
            )
            .unwrap();
        assert_eq!(shown(&registry), "kept");
        std::fs::remove_file(&file).unwrap();
        reload_one(
            &slot.host(),
            &slot.packages(),
            slot.dir.as_ref(),
            "script.t",
        )
        .unwrap();
        assert_eq!(shown(&registry), "empty");
    }

    /// QA-2585: a script file is read under a hard cap, and only when it
    /// is a regular file.
    #[test]
    fn a_script_is_read_under_a_hard_cap() {
        let dir = tempfile::tempdir().unwrap();
        let limit = usize::try_from(MAX_SCRIPT_BYTES).unwrap();
        let at = dir.path().join("at.rhai");
        std::fs::write(&at, "a".repeat(limit)).unwrap();
        assert_eq!(read_script(&at).unwrap().map(|s| s.len()), Some(limit));
        let over = dir.path().join("over.rhai");
        std::fs::write(&over, "a".repeat(limit + 1)).unwrap();
        assert_eq!(read_script(&over).unwrap(), None);
        // Not text: an error, not a panic.
        let binary = dir.path().join("bin.rhai");
        std::fs::write(&binary, [0xff, 0xfe, 0x00]).unwrap();
        assert!(read_script(&binary).is_err());
        // A directory named like a script is not opened.
        let folder = dir.path().join("dir.rhai");
        std::fs::create_dir(&folder).unwrap();
        assert!(read_script(&folder).is_err());
        // `read_scripts` skips all three and keeps the one that fits.
        std::fs::write(dir.path().join("ok.rhai"), "fn inspect(msg) { [] }").unwrap();
        let ids: Vec<String> = read_scripts(Some(&dir.path().to_path_buf()))
            .into_iter()
            .map(|(meta, _)| meta.id)
            .collect();
        assert_eq!(ids, ["script.at", "script.ok"]);
    }

    /// A FIFO named `*.rhai` is never opened (it would block the read).
    #[cfg(unix)]
    #[test]
    fn a_fifo_named_like_a_script_is_not_opened() {
        let dir = tempfile::tempdir().unwrap();
        let fifo = dir.path().join("pipe.rhai");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        if !made.is_ok_and(|s| s.success()) {
            return; // no mkfifo here: nothing to check
        }
        assert!(read_script(&fifo).is_err());
        assert!(read_scripts(Some(&dir.path().to_path_buf())).is_empty());
    }
}
