//! The hook points on the engine (P0.3): the shared
//! [`hexe_core::hooks::SharedHooks`] that Recast, the scanner and the
//! history store's observer run, loaded from the user's
//! `<config>/hooks.toml` and the project's `<project>/hooks.toml`, the
//! calls that read, toggle and reload it, and the forwarder that turns the
//! hooks' reports into notices.
//!
//! Modelled on [`super::vars`], with its lessons: files are read and
//! written off the UI thread under one io lock (writes land in order); a
//! file that did not load is reported with its reason, its hooks do not
//! run, and it is never rewritten (QA-2429); a non-regular file is refused
//! rather than read (a FIFO would block); the load at engine start sends no
//! notice unless a file failed.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, PoisonError};

use hexe_core::actions::ProjectKey;
use hexe_core::hooks::rules::{consent_item, gate_project_rules, RuleSpec, RuleStats, WaitingRule};
use hexe_core::hooks::{
    move_hook_in_toml, remove_hook_in_toml, set_enabled_in_toml, upsert_hook_in_toml, HookError,
    HookFile, HookOrigin, HookReport, HookSet, ScriptDir, SharedHooks, MAX_FILE,
};
use hexe_core::plugin::{FindingSide, PluginFinding};
use hexe_core::project::consent::{Consent, ConsentStore};
use hexe_core::project::fsutil::{create_private_dir_all, write_atomic};
use hexe_core::project::ProjectDir;
use tokio::sync::mpsc;

use super::plugins::PluginActivity;
use super::{EngineHandle, EngineNotice, Inner, NoticeTx};

/// The file name of a hooks file, in the config directory and in a project.
pub const HOOKS_FILE: &str = "hooks.toml";

/// Reports buffered between the hooks and the UI; more are dropped (and
/// logged) rather than ever blocking a send or a history insert.
const REPORTS: usize = 256;

/// Where the two hooks files live (`None`: that file is not read).
#[derive(Debug, Clone, Default)]
pub(super) struct HookPaths {
    pub(super) global: Option<PathBuf>,
    pub(super) project: Option<PathBuf>,
    /// The files that did not load at the last (re)load, each with why: a
    /// toggle in one is refused and it is never written (QA-2429).
    pub(super) unloaded: Arc<StdMutex<HashMap<HookOrigin, String>>>,
    /// Reloads finished so far: the Hooks menu re-opens on the notice of
    /// the reload it asked for.
    pub(super) reloads: Arc<AtomicU64>,
    /// The last state asked for each toggled hook, set in call order: a
    /// toggle's write applies this, not its own value, so two quick
    /// toggles whose writes take the io lock out of order still end on the
    /// last one asked (QA-2445).
    pub(super) wanted: Arc<StdMutex<HashMap<(HookOrigin, String), bool>>>,
    /// Consent for the project's proxy rules (review finding 1).
    pub(super) consent: ConsentCx,
}

/// Where the consent for the project's proxy rules is kept: the
/// machine-local store (`None` without a data directory), what this
/// session allowed (also when the store could not be written), and the
/// rules already asked about this session (id, fingerprint), so a reload
/// does not ask again.
#[derive(Debug, Clone, Default)]
pub(super) struct ConsentCx {
    store: Option<ConsentStore>,
    session: Arc<StdMutex<Consent>>,
    asked: Arc<StdMutex<std::collections::HashSet<(String, String)>>>,
}

impl ConsentCx {
    /// The consent kept under `data_dir` (the session only without one).
    pub(super) fn new(data_dir: Option<&Path>) -> Self {
        Self {
            store: data_dir.map(ConsentStore::in_data_dir),
            ..Self::default()
        }
    }
}

impl HookPaths {
    fn of(&self, origin: HookOrigin) -> Option<&PathBuf> {
        match origin {
            HookOrigin::Global => self.global.as_ref(),
            HookOrigin::Project => self.project.as_ref(),
        }
    }

    fn is_unloaded(&self, origin: HookOrigin) -> bool {
        self.unloaded
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(&origin)
    }
}

/// Why a hook was not toggled.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ToggleError {
    /// Its file did not load (it is not rewritten).
    #[error("hooks.toml did not load · fix it, then Reload")]
    NotLoaded,
    /// No such hook (a reload removed it).
    #[error("no hook `{0}` any more")]
    NoSuchHook(String),
    /// That file is not read in this session (no config directory, or no
    /// project open).
    #[error("no {0} hooks.toml in this session")]
    NoFile(&'static str),
}

/// A change to the proxy rules of one hooks file (MR), written by
/// Settings › Match & replace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleEdit {
    /// Writes `rule` over the hook `replace` names, else appends it.
    Upsert {
        /// The rule.
        rule: Box<RuleSpec>,
        /// The id of the hook it replaces (an edit), if any.
        replace: Option<String>,
    },
    /// Removes the hook with this id.
    Remove(String),
    /// Swaps two hooks of the file (a move up or down).
    Swap(String, String),
}

impl RuleEdit {
    /// The edited text of a hooks file.
    pub(crate) fn apply(&self, text: &str) -> Result<String, HookError> {
        match self {
            RuleEdit::Upsert { rule, replace } => {
                upsert_hook_in_toml(text, rule, replace.as_deref())
            }
            RuleEdit::Remove(id) => remove_hook_in_toml(text, id),
            RuleEdit::Swap(a, b) => move_hook_in_toml(text, a, b),
        }
    }
}

/// The text of a hooks file; a missing file is `None`. Refuses a
/// non-regular or oversized file.
fn read_text(path: &Path) -> Result<Option<String>, String> {
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    if !meta.is_file() {
        return Err("not a regular file".to_owned());
    }
    if meta.len() > MAX_FILE as u64 {
        return Err(HookError::TooLarge.to_string());
    }
    std::fs::read_to_string(path)
        .map(Some)
        .map_err(|e| e.to_string())
}

/// Reads one hooks file: missing is no hooks. Its `script` hooks (P0.5)
/// are read and compiled from the `scripts/` folder beside it.
fn read_file(path: &Path) -> Result<HookFile, String> {
    match read_text(path)? {
        None => Ok(HookFile::default()),
        Some(text) => {
            HookFile::from_toml_in(&text, &ScriptDir::beside(path)).map_err(|e| e.to_string())
        }
    }
}

/// The open project's key in the consent store (blocking): `None` when
/// no project is open or it has no readable id.
fn project_key(paths: &HookPaths) -> Option<ProjectKey> {
    let dir = paths.project.as_ref()?.parent()?;
    match ProjectKey::for_dir(&ProjectDir::new(dir)) {
        Ok(k) => Some(k),
        Err(e) => {
            tracing::debug!(error = %e, "proxy rule consent is kept for this session only");
            None
        }
    }
}

/// Marks the project's proxy rules in `set` that are allowed (the store or
/// this session) and gives those still waiting (blocking).
fn gate(set: &mut HookSet, paths: &HookPaths) -> Vec<WaitingRule> {
    if !set.project.hooks.iter().any(|h| h.names_proxy()) {
        set.consented.clear();
        return Vec::new();
    }
    let stored = match (&paths.consent.store, project_key(paths)) {
        (Some(store), Some(key)) => store.load(&key),
        _ => Consent::default(),
    };
    if let Some(why) = &stored.warning {
        tracing::warn!("proxy rule consent: {why}; the project's rules wait");
    }
    let session = paths
        .consent
        .session
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    gate_project_rules(set, |item, fp| {
        stored.allows(item, fp) || session.allows(item, fp)
    })
}

/// Allows `items` (consent item, fingerprint) for the open project: this
/// session at once, and on this machine when there is a store (blocking).
/// `Err`: the store was not written (the session still has them).
fn grant(paths: &HookPaths, items: &[(String, String)]) -> Result<(), String> {
    {
        let mut session = paths
            .consent
            .session
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        for (item, fp) in items {
            session.grant(item, fp);
        }
    }
    match (&paths.consent.store, project_key(paths)) {
        (Some(store), Some(key)) => store.grant(&key, items).map_err(|e| e.to_string()),
        _ => Ok(()),
    }
}

/// Reads both files (blocking); each failure is `(origin, reason)`; the
/// project's proxy rules not allowed on this machine are left off and
/// listed.
fn read_set(paths: &HookPaths) -> (HookSet, Vec<(HookOrigin, String)>, Vec<WaitingRule>) {
    let mut set = HookSet::default();
    let mut problems = Vec::new();
    for origin in [HookOrigin::Global, HookOrigin::Project] {
        let Some(path) = paths.of(origin) else {
            continue;
        };
        match read_file(path) {
            Ok(file) => *set.file_mut(origin) = file,
            Err(why) => problems.push((origin, why)),
        }
    }
    let waiting = gate(&mut set, paths);
    (set, problems, waiting)
}

/// Loads the hooks from their files into `shared`, with a warning per file
/// that did not load. `announce` also sends [`EngineNotice::HooksChanged`]
/// (a reload does; the load at engine start does not).
pub(super) async fn load(
    shared: SharedHooks,
    paths: HookPaths,
    io: Arc<tokio::sync::Mutex<()>>,
    ui: NoticeTx,
    announce: bool,
) {
    let _io = io.lock().await;
    let unloaded = Arc::clone(&paths.unloaded);
    let reloads = Arc::clone(&paths.reloads);
    let asked = Arc::clone(&paths.consent.asked);
    let read = tokio::task::spawn_blocking(move || read_set(&paths)).await;
    let (set, problems, waiting) = match read {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!(error = %e, "hooks load task failed");
            return;
        }
    };
    shared.set(set);
    *unloaded.lock().unwrap_or_else(PoisonError::into_inner) = problems.iter().cloned().collect();
    for (origin, why) in problems {
        tracing::warn!(scope = origin.label(), error = %why, "hooks.toml not loaded");
        // One line for the status line: no TOML source excerpt (QA-2451);
        // the Hooks menu shows the whole reason.
        let line = crate::ui::one_line_reason(&why);
        let line = line.strip_prefix("TOML parse error at ").unwrap_or(&line);
        ui.deliver(EngineNotice::Warning(format!(
            "{} hooks.toml not loaded · {line}",
            origin.label()
        )))
        .await;
    }
    // Ask about the rules that are on and not allowed, once per content
    // and session (a "Not now" is not asked again at every reload).
    let on: Vec<WaitingRule> = waiting.into_iter().filter(|w| w.enabled).collect();
    let new = {
        let mut asked = asked.lock().unwrap_or_else(PoisonError::into_inner);
        on.iter()
            .filter(|w| asked.insert((w.id.clone(), w.fingerprint.clone())))
            .count()
    };
    if new > 0 {
        tracing::warn!(
            rules = on.len(),
            "the project's proxy rules wait for consent on this machine"
        );
        ui.deliver(EngineNotice::ProxyRulesWaiting(on)).await;
    }
    if announce {
        reloads.fetch_add(1, Ordering::SeqCst);
        ui.deliver(EngineNotice::HooksChanged).await;
    }
}

/// Sets `enabled` of hook `id` in `path`'s text and writes it back
/// (owner-only, atomic), blocking. Only that value's bytes change.
fn write_toggle(path: &Path, id: &str, on: bool) -> Result<(), String> {
    let text = read_text(path)?.ok_or_else(|| "the file is gone".to_owned())?;
    let edited = set_enabled_in_toml(&text, id, on).map_err(|e| e.to_string())?;
    if let Some(dir) = path.parent() {
        create_private_dir_all(dir).map_err(|e| e.to_string())?;
    }
    write_atomic(path, edited.as_bytes()).map_err(|e| e.to_string())
}

/// Applies `edit` to `path`'s text (a missing file is empty) and writes
/// it back (owner-only, atomic), blocking. The result is checked by the
/// loader before it is written: a rule that would not load never is.
fn write_edit(path: &Path, edit: &RuleEdit) -> Result<(), String> {
    let text = read_text(path)?.unwrap_or_default();
    let edited = edit.apply(&text).map_err(|e| e.to_string())?;
    if let Some(dir) = path.parent() {
        create_private_dir_all(dir).map_err(|e| e.to_string())?;
    }
    write_atomic(path, edited.as_bytes()).map_err(|e| e.to_string())
}

/// The sink the hooks report to: a bounded queue a forwarder drains into
/// notices. A flag becomes a plugin-style activity entry (a finding draft
/// with the history row it came from); a skipped hook a warning.
///
/// Nothing here waits for the UI (QA-2446): the sink never blocks a send or
/// a history insert, and the forwarder only `offer`s, so a flood of flags
/// never holds the shared UI channel full. A flag that finds no room in
/// either queue is counted, and the running total reaches the UI as
/// [`EngineNotice::HookFlagsDropped`] (that one notice waits for room, but
/// never holds up the flags behind it).
pub(super) fn spawn_reports(hooks: &SharedHooks, ui: NoticeTx) {
    let (tx, rx) = mpsc::channel::<HookReport>(REPORTS);
    let dropped = Arc::new(AtomicU64::new(0));
    let lost = Arc::clone(&dropped);
    hooks.set_sink(Arc::new(move |report| {
        if let Err(e) = tx.try_send(report) {
            if let HookReport::Flagged { .. } = e.into_inner() {
                lost.fetch_add(1, Ordering::Relaxed);
            }
            tracing::debug!("hook report dropped: the queue is full");
        }
    }));
    tokio::spawn(forward(rx, ui, dropped));
}

/// How the note of a script hook its faults just stopped begins: the app
/// always announces that one, even over another toast (UX review, P0.5).
pub(crate) const STOPPED_NOTE: &str = "script stopped after";

/// The notice for one hook report.
fn report_notice(report: HookReport) -> EngineNotice {
    match report {
        HookReport::Skipped(s) => {
            EngineNotice::Warning(format!("Hook {} not run · {}", s.hook, s.reason))
        }
        HookReport::Flagged { row, flag } => {
            let side = match flag.side {
                hexe_core::findings::Side::Request => FindingSide::Request,
                hexe_core::findings::Side::Response => FindingSide::Response,
            };
            let span = hexe_core::http::Span::new(flag.span.start, flag.span.end);
            EngineNotice::PluginActivity(Box::new(PluginActivity {
                source: "hook",
                notes: Vec::new(),
                annotations: 0,
                findings: vec![PluginFinding {
                    title: flag.title,
                    severity: flag.severity,
                    detail: format!("hook `{}` matched in history row #{}", flag.hook, row.0),
                    side,
                    span: Some(span),
                }],
                hook: Some(flag.hook),
                row: Some(row),
            }))
        }
        // P0.5: a script hook's trouble is an activity entry with a note
        // (no finding), named by hook and row.
        HookReport::ScriptFault {
            hook,
            row,
            reason,
            stopped,
        } => {
            let note = if stopped {
                format!(
                    "{STOPPED_NOTE} {} faults · {reason}",
                    hexe_core::hooks::script::MAX_FAULTS
                )
            } else {
                format!("script failed · {reason}")
            };
            script_note(hook, row, note)
        }
        HookReport::ScriptCapped {
            hook,
            row,
            returned,
            kept,
        } => script_note(
            hook,
            row,
            format!("script returned {returned} findings · first {kept} kept"),
        ),
        HookReport::ScriptsDropped { total } => {
            EngineNotice::Warning(format!("Hook scripts busy · {total} exchanges skipped"))
        }
    }
}

/// The activity entry for a script hook's note on history row `row`.
fn script_note(hook: String, row: hexe_core::history::HistoryId, note: String) -> EngineNotice {
    EngineNotice::PluginActivity(Box::new(PluginActivity {
        source: "hook",
        notes: vec![note],
        annotations: 0,
        findings: Vec::new(),
        hook: Some(hook),
        row: Some(row),
    }))
}

/// Drains the reports into offered notices; reports the dropped flags'
/// running total whenever the UI channel has room for it.
async fn forward(mut rx: mpsc::Receiver<HookReport>, ui: NoticeTx, dropped: Arc<AtomicU64>) {
    let mut told = 0u64;
    loop {
        let total = dropped.load(Ordering::Relaxed);
        let report = if total > told {
            tokio::select! {
                biased;
                report = rx.recv() => report,
                permit = ui.reserve() => {
                    let Some(permit) = permit else { return };
                    permit.send(EngineNotice::HookFlagsDropped(total));
                    ui.note_delivered();
                    told = total;
                    continue;
                }
            }
        } else {
            rx.recv().await
        };
        let Some(report) = report else { return };
        let flag = matches!(report, HookReport::Flagged { .. });
        if !ui.offer(report_notice(report)) {
            if ui.is_closed() {
                return;
            }
            if flag {
                dropped.fetch_add(1, Ordering::Relaxed);
            }
            tracing::debug!("hook notice dropped: the UI channel is full");
        }
    }
}

impl EngineHandle {
    /// The hooks as they are now (a cheap snapshot; sync, like the scope).
    pub fn hooks(&self) -> Arc<HookSet> {
        self.inner.user_hooks.get()
    }

    /// Turns hook `id` of `origin`'s file on or off. The set changes at
    /// once (the next send uses it); the file is written off the UI thread
    /// (only that hook's `enabled` value changes) and
    /// [`EngineNotice::HooksChanged`] follows. A file that did not load is
    /// never written.
    pub fn hook_set_enabled(
        &self,
        origin: HookOrigin,
        id: &str,
        on: bool,
    ) -> Result<(), ToggleError> {
        toggle(&self.inner, origin, id, on)
    }

    /// True when `origin` has a file, so a toggle outlives the session.
    pub fn hooks_persist(&self, origin: HookOrigin) -> bool {
        self.inner.hook_paths.of(origin).is_some()
    }

    /// The files that did not load at the last (re)load, global first, each
    /// with why.
    pub fn hooks_not_loaded(&self) -> Vec<(HookOrigin, String)> {
        let map = self
            .inner
            .hook_paths
            .unloaded
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        [HookOrigin::Global, HookOrigin::Project]
            .into_iter()
            .filter_map(|o| map.get(&o).map(|why| (o, why.clone())))
            .collect()
    }

    /// Where `origin`'s hooks file is read from, if anywhere.
    pub fn hooks_path(&self, origin: HookOrigin) -> Option<PathBuf> {
        self.inner.hook_paths.of(origin).cloned()
    }

    /// Exchanges the script hooks (P0.5) did not get because their queue
    /// was full, so far this session.
    pub fn hooks_scripts_dropped(&self) -> u64 {
        self.inner.user_hooks.scripts_dropped()
    }

    /// Reloads finished so far; [`EngineNotice::HooksChanged`] follows each.
    pub fn hooks_reloads(&self) -> u64 {
        self.inner.hook_paths.reloads.load(Ordering::SeqCst)
    }

    /// True while the proxy rules are paused (MR, session only).
    pub fn proxy_rules_paused(&self) -> bool {
        self.inner.proxy_rules.paused()
    }

    /// Pauses every proxy rule for this session (or resumes them); the
    /// files are not touched.
    pub fn proxy_rules_set_paused(&self, paused: bool) {
        self.inner.proxy_rules.set_paused(paused);
    }

    /// What the proxy rules did this session.
    pub fn proxy_rules_stats(&self) -> RuleStats {
        self.inner.proxy_rules.stats()
    }

    /// Where a new rule from Settings goes (MR decision 3): the project's
    /// file when a project is open, else the user's.
    pub fn proxy_rules_default_origin(&self) -> Option<HookOrigin> {
        [HookOrigin::Project, HookOrigin::Global]
            .into_iter()
            .find(|o| self.inner.hook_paths.of(*o).is_some())
    }

    /// Writes `edit` to `origin`'s hooks file off the UI thread, then
    /// reloads both files ([`EngineNotice::HooksChanged`] follows); a
    /// failure is an [`EngineNotice::Error`] naming the file. A file that
    /// did not load is never written.
    pub fn proxy_rule_edit(&self, origin: HookOrigin, edit: RuleEdit) -> Result<(), ToggleError> {
        let paths = self.inner.hook_paths.clone();
        if paths.is_unloaded(origin) {
            return Err(ToggleError::NotLoaded);
        }
        let Some(path) = paths.of(origin).cloned() else {
            return Err(ToggleError::NoFile(origin.label()));
        };
        let shared = self.inner.user_hooks.clone();
        let io = self.inner.hook_io.clone();
        let ui = self.inner.ui.clone();
        // A rule the user writes here is allowed as written (review
        // finding 1): only the project's file needs it.
        let allow = match (&edit, origin) {
            (RuleEdit::Upsert { rule, .. }, HookOrigin::Project) => {
                Some((consent_item(&rule.id), rule.consent_fingerprint()))
            }
            _ => None,
        };
        tokio::spawn(async move {
            let written = {
                let _io = io.lock().await;
                if paths.is_unloaded(origin) {
                    Err("it did not load".to_owned())
                } else {
                    let paths = paths.clone();
                    tokio::task::spawn_blocking(move || {
                        write_edit(&path, &edit)?;
                        if let Some(item) = allow {
                            if let Err(e) = grant(&paths, &[item]) {
                                tracing::warn!(error = %e, "the rule is allowed for this session only");
                            }
                        }
                        Ok(())
                    })
                    .await
                    .unwrap_or_else(|e| Err(e.to_string()))
                }
            };
            if let Err(e) = written {
                tracing::warn!(error = %e, "hooks.toml not saved");
                ui.deliver(EngineNotice::Error(format!(
                    "{} hooks.toml not saved · {}",
                    origin.label(),
                    crate::ui::one_line_reason(&e)
                )))
                .await;
            }
            load(shared, paths, io, ui, true).await;
        });
        Ok(())
    }

    /// The project's proxy rules waiting for consent on this machine (on
    /// or off), in file order.
    pub fn proxy_rules_waiting(&self) -> Vec<WaitingRule> {
        hexe_core::hooks::rules::waiting_rules(&self.hooks())
    }

    /// Allows the project's proxy rules `rules` (id, fingerprint as asked)
    /// on this machine (review finding 1), off the UI thread, then reloads
    /// ([`EngineNotice::HooksChanged`] follows). A rule whose content
    /// changed since it was asked stays waiting (its fingerprint no longer
    /// matches). A store that cannot be written is an
    /// [`EngineNotice::Error`]; the rules are then allowed for the session.
    pub fn proxy_rules_allow(&self, rules: Vec<(String, String)>) {
        let paths = self.inner.hook_paths.clone();
        let shared = self.inner.user_hooks.clone();
        let io = self.inner.hook_io.clone();
        let ui = self.inner.ui.clone();
        let items: Vec<(String, String)> = rules
            .into_iter()
            .map(|(id, fp)| (consent_item(&id), fp))
            .collect();
        tokio::spawn(async move {
            let saved = {
                let _io = io.lock().await;
                let paths = paths.clone();
                tokio::task::spawn_blocking(move || grant(&paths, &items))
                    .await
                    .unwrap_or_else(|e| Err(e.to_string()))
            };
            if let Err(e) = saved {
                tracing::warn!(error = %e, "proxy rule consent not saved");
                ui.deliver(EngineNotice::Error(format!(
                    "Consent not saved · allowed for this session only · {}",
                    crate::ui::one_line_reason(&e)
                )))
                .await;
            }
            load(shared, paths, io, ui, true).await;
        });
    }

    /// Re-reads both hooks files (after an edit outside HEXE);
    /// [`EngineNotice::HooksChanged`] follows.
    pub fn hooks_reload(&self) {
        tokio::spawn(load(
            self.inner.user_hooks.clone(),
            self.inner.hook_paths.clone(),
            self.inner.hook_io.clone(),
            self.inner.ui.clone(),
            true,
        ));
    }
}

impl Inner {
    /// The listeners' match-and-replace step (MR): the shared proxy rules.
    pub(super) fn rewriter(&self) -> hexe_core::proxy::RewriterSlot {
        hexe_core::proxy::RewriterSlot(Some(Arc::new(self.proxy_rules.clone())))
    }
}

fn toggle(inner: &Arc<Inner>, origin: HookOrigin, id: &str, on: bool) -> Result<(), ToggleError> {
    if inner.hook_paths.is_unloaded(origin) {
        return Err(ToggleError::NotLoaded);
    }
    if inner.user_hooks.get().get(origin, id).is_none() {
        return Err(ToggleError::NoSuchHook(id.chars().take(64).collect()));
    }
    inner.user_hooks.update(|s| {
        s.set_enabled(origin, id, on);
    });
    inner
        .hook_paths
        .wanted
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert((origin, id.to_owned()), on);
    tokio::spawn(persist_toggle(
        inner.user_hooks.clone(),
        inner.hook_paths.clone(),
        inner.hook_io.clone(),
        inner.ui.clone(),
        origin,
        id.to_owned(),
        on,
    ));
    Ok(())
}

/// A toggle's write, under the io lock: applies the last state asked for
/// the hook (QA-2445; `on` only when none is recorded) to the set and to
/// its file, then [`EngineNotice::HooksChanged`].
async fn persist_toggle(
    shared: SharedHooks,
    paths: HookPaths,
    io: Arc<tokio::sync::Mutex<()>>,
    ui: NoticeTx,
    origin: HookOrigin,
    id: String,
    on: bool,
) {
    if let Some(path) = paths.of(origin).cloned() {
        let _io = io.lock().await;
        // A reload may have found the file broken since: it is kept
        // as it is (QA-2429).
        if paths.is_unloaded(origin) {
            ui.deliver(EngineNotice::Error(format!(
                "{} hooks.toml not saved · it did not load",
                origin.label()
            )))
            .await;
            return;
        }
        // Two quick toggles may take the lock out of order: the last one
        // asked wins, not the last one to get here (QA-2445).
        let on = paths
            .wanted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&(origin, id.clone()))
            .copied()
            .unwrap_or(on);
        // A reload that read the file while this toggle waited for the
        // lock replaced the set with the file's old value: put the
        // toggle back on top (QA-2433's lesson; idempotent).
        shared.update(|s| {
            s.set_enabled(origin, &id, on);
        });
        let result = tokio::task::spawn_blocking(move || write_toggle(&path, &id, on))
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
        if let Err(e) = result {
            tracing::warn!(error = %e, "hooks.toml not saved");
            ui.deliver(EngineNotice::Error(format!(
                "{} hooks.toml not saved · {e}",
                origin.label()
            )))
            .await;
        }
    }
    ui.deliver(EngineNotice::HooksChanged).await;
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::testkit::engine::RealEngine;

    async fn wait_for_file(path: &Path, want: &str) -> String {
        let mut text = String::new();
        for _ in 0..crate::testkit::engine::polls(25) {
            text = std::fs::read_to_string(path).unwrap_or_default();
            if text.contains(want) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        text
    }

    const FILE: &str = "# keep me\n\
                        [[hook]]\n\
                        id = \"pentest\"   # the header\n\
                        on = \"pre-send\"\n\
                        set_header = { name = \"X-Pentest\", value = \"alice\" }\n";

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_toggle_changes_the_set_at_once_and_only_that_value_in_the_file() {
        let mut rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        let path = handle
            .hooks_path(HookOrigin::Project)
            .expect("a project file");
        std::fs::write(&path, FILE).expect("write");
        handle.hooks_reload();
        rig.wait_for("the reload", |n| matches!(n, EngineNotice::HooksChanged))
            .await;
        assert!(handle
            .hooks()
            .get(HookOrigin::Project, "pentest")
            .is_some_and(|h| h.enabled));
        handle
            .hook_set_enabled(HookOrigin::Project, "pentest", false)
            .expect("toggles");
        assert!(
            handle
                .hooks()
                .get(HookOrigin::Project, "pentest")
                .is_some_and(|h| !h.enabled),
            "the set changes at once"
        );
        let text = wait_for_file(&path, "enabled = false").await;
        assert_eq!(text, format!("{FILE}enabled = false\n"));
        // Back on: only the value changes.
        handle
            .hook_set_enabled(HookOrigin::Project, "pentest", true)
            .expect("toggles");
        let text = wait_for_file(&path, "enabled = true").await;
        assert_eq!(text, format!("{FILE}enabled = true\n"));
        assert_eq!(
            handle.hook_set_enabled(HookOrigin::Project, "nope", true),
            Err(ToggleError::NoSuchHook("nope".into()))
        );
        rig.shutdown(Duration::from_secs(3)).await;
    }

    /// QA-2429's lesson: a file that did not load is reported with why, its
    /// hooks do not run, a toggle is refused and the file is never written.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_file_that_did_not_load_is_reported_and_never_written() {
        let mut rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        let path = handle
            .hooks_path(HookOrigin::Project)
            .expect("a project file");
        std::fs::write(&path, FILE).expect("write");
        handle.hooks_reload();
        rig.wait_for("the reload", |n| matches!(n, EngineNotice::HooksChanged))
            .await;
        let broken = format!("{FILE}\n[[hook]]\nid = \"bad\"\non = \"pre-send\"\n");
        std::fs::write(&path, &broken).expect("write");
        handle.hooks_reload();
        let warning = rig
            .wait_for("the warning", |n| matches!(n, EngineNotice::Warning(_)))
            .await;
        let EngineNotice::Warning(text) = warning else {
            unreachable!()
        };
        assert!(
            text.starts_with("project hooks.toml not loaded · line 7"),
            "{text}"
        );
        assert!(handle.hooks().is_empty(), "no hook of a broken file runs");
        assert_eq!(handle.hooks_not_loaded().len(), 1);
        assert_eq!(
            handle.hook_set_enabled(HookOrigin::Project, "pentest", false),
            Err(ToggleError::NotLoaded)
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(std::fs::read_to_string(&path).expect("kept"), broken);
        rig.shutdown(Duration::from_secs(3)).await;
    }

    /// QA-2445: off then on, quickly; the two writes take the io lock in the
    /// other order (the "off" write last). The set and the file still end
    /// on, the last state asked.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn two_quick_toggles_end_on_the_last_one_asked_whatever_the_write_order() {
        let mut rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        let path = handle
            .hooks_path(HookOrigin::Project)
            .expect("a project file");
        std::fs::write(&path, FILE).expect("write");
        handle.hooks_reload();
        rig.wait_for("the reload", |n| matches!(n, EngineNotice::HooksChanged))
            .await;
        let inner = Arc::clone(&handle.inner);
        // Asked: off, then on (as `toggle` records them, in call order).
        for on in [false, true] {
            inner
                .hook_paths
                .wanted
                .lock()
                .unwrap()
                .insert((HookOrigin::Project, "pentest".to_owned()), on);
        }
        // Written in the other order: the "on" write first, then "off".
        for on in [true, false] {
            persist_toggle(
                inner.user_hooks.clone(),
                inner.hook_paths.clone(),
                inner.hook_io.clone(),
                inner.ui.clone(),
                HookOrigin::Project,
                "pentest".to_owned(),
                on,
            )
            .await;
        }
        assert!(handle
            .hooks()
            .get(HookOrigin::Project, "pentest")
            .is_some_and(|h| h.enabled));
        assert_eq!(
            std::fs::read_to_string(&path).expect("read"),
            format!("{FILE}enabled = true\n")
        );
        rig.shutdown(Duration::from_secs(3)).await;
    }

    /// A flag report for history row `row`.
    fn flagged(row: i64) -> HookReport {
        HookReport::Flagged {
            row: hexe_core::history::HistoryId(row),
            flag: hexe_core::hooks::HookFlag {
                hook: "echoed".to_owned(),
                title: "Header echoed".to_owned(),
                severity: hexe_core::findings::Severity::Low,
                side: hexe_core::findings::Side::Response,
                span: 0..1,
            },
        }
    }

    /// QA-2446: a flood of flags never waits on the UI. The sink's queue
    /// and the UI channel each drop what finds no room, every dropped flag
    /// is counted, and the total reaches the UI as one notice once there is
    /// room for it.
    #[tokio::test]
    async fn flags_are_offered_and_the_dropped_ones_are_counted() {
        let (ui, mut rx) = super::super::notice::channel(1);
        let hooks = SharedHooks::new(HookSet::default());
        spawn_reports(&hooks, ui.clone());
        // More than the sink's queue holds, before the forwarder runs.
        for row in 0..300 {
            hooks.report(flagged(row));
        }
        // Drain until quiet: every flag either arrived or is counted.
        let (mut arrived, mut dropped) = (0u64, 0u64);
        while let Ok(Some(n)) = tokio::time::timeout(Duration::from_millis(300), rx.recv()).await {
            match n {
                EngineNotice::PluginActivity(_) => arrived += 1,
                EngineNotice::HookFlagsDropped(total) => {
                    assert!(total >= dropped, "a running total");
                    dropped = total;
                }
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(
            arrived + dropped,
            300,
            "{arrived} arrived, {dropped} dropped"
        );
        // At least what the sink's queue could not hold.
        assert!(dropped >= 300 - REPORTS as u64, "{dropped}");
        // The forwarder still runs: a later flag arrives.
        hooks.report(flagged(400));
        let later = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("a notice")
            .expect("open");
        assert!(
            matches!(&later, EngineNotice::PluginActivity(a) if a.row.map(|r| r.0) == Some(400)),
            "{later:?}"
        );
        assert!(ui.stats().dropped > 0, "offered, not delivered");
    }

    /// P0.5: a script hook loads from `scripts/` beside the project's
    /// file; a script that does not compile refuses the file (named with
    /// the hook's line and the script's own), its hooks do not run, a
    /// toggle is refused and the file is never rewritten; fixed and
    /// reloaded, it loads.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_broken_script_refuses_its_file_and_it_is_never_written() {
        let mut rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        let path = handle
            .hooks_path(HookOrigin::Project)
            .expect("a project file");
        let scripts = path.parent().expect("dir").join("scripts");
        std::fs::create_dir_all(&scripts).expect("scripts/");
        std::fs::write(
            scripts.join("s.rhai"),
            "fn post_receive(ex) {\n  let = 1;\n}\n",
        )
        .expect("write");
        let text =
            format!("{FILE}\n[[hook]]\nid = \"s\"\non = \"post-receive\"\nscript = \"s.rhai\"\n");
        std::fs::write(&path, &text).expect("write");
        handle.hooks_reload();
        let warning = rig
            .wait_for("the warning", |n| matches!(n, EngineNotice::Warning(_)))
            .await;
        let EngineNotice::Warning(why) = warning else {
            unreachable!()
        };
        assert!(why.contains("line 7, hook `s`"), "{why}");
        assert!(why.contains("scripts/s.rhai does not compile"), "{why}");
        assert!(why.contains("line 2"), "{why}");
        assert!(!why.contains('\n'), "one line: {why}");
        assert!(handle.hooks().is_empty());
        assert_eq!(
            handle.hook_set_enabled(HookOrigin::Project, "pentest", false),
            Err(ToggleError::NotLoaded)
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(std::fs::read_to_string(&path).expect("kept"), text);

        std::fs::write(scripts.join("s.rhai"), "fn post_receive(ex) { [] }").expect("write");
        let before = handle.hooks_reloads();
        handle.hooks_reload();
        for _ in 0..crate::testkit::engine::polls(25) {
            if handle.hooks_reloads() > before {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(handle
            .hooks()
            .get(HookOrigin::Project, "s")
            .is_some_and(|h| h.summary() == "script s.rhai"));
        assert!(handle.hooks_not_loaded().is_empty());
        rig.shutdown(Duration::from_secs(3)).await;
    }

    /// A FIFO in the file's place is refused, not read.
    #[cfg(unix)]
    #[test]
    fn a_fifo_is_not_read() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join(HOOKS_FILE);
        let made = std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .is_ok_and(|s| s.success());
        if !made {
            return;
        }
        assert_eq!(
            read_file(&path).err(),
            Some("not a regular file".to_owned())
        );
    }

    /// MR: a rule written from Settings lands in the project's file
    /// (comments kept), reloads, and the engine's proxy rewrites the next
    /// request with it; pausing stops it; the `no-gzip` shipped rule is
    /// one write away.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_rule_from_settings_rewrites_proxied_traffic() {
        use hexe_core::hooks::rules::{RuleAction, RuleSpec};
        let mut rig = RealEngine::start().await;
        let proxy = rig.proxy_addr().await;
        let handle = rig.engine.handle();
        let path = handle
            .hooks_path(HookOrigin::Project)
            .expect("a project file");
        std::fs::write(&path, FILE).expect("write");
        handle.hooks_reload();
        rig.wait_for("the reload", |n| matches!(n, EngineNotice::HooksChanged))
            .await;
        assert_eq!(
            handle.proxy_rules_default_origin(),
            Some(HookOrigin::Project)
        );
        let rule = RuleSpec {
            id: "tag".into(),
            name: Some("Tag".into()),
            enabled: true,
            in_scope: false,
            host: None,
            also: Vec::new(),
            action: RuleAction::SetHeader {
                name: "X-Rule".into(),
                value: "on".into(),
            },
        };
        handle
            .proxy_rule_edit(
                HookOrigin::Project,
                RuleEdit::Upsert {
                    rule: Box::new(rule),
                    replace: None,
                },
            )
            .expect("queued");
        rig.wait_for("the reload", |n| matches!(n, EngineNotice::HooksChanged))
            .await;
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(text.starts_with("# keep me"), "{text}");
        assert!(text.contains("tools = [\"proxy\"]"), "{text}");
        let origin = crate::testkit::engine::echo_origin().await;
        let req = format!("GET http://{origin}/x HTTP/1.1\r\nHost: {origin}\r\n\r\n");
        let out = crate::testkit::engine::roundtrip(proxy, req.as_bytes()).await;
        let out = String::from_utf8_lossy(&out);
        assert!(
            out.contains("X-Rule: on"),
            "the origin saw the rule:\n{out}"
        );
        assert_eq!(handle.proxy_rules_stats().rewritten, 1);
        // Paused: requests pass unchanged.
        handle.proxy_rules_set_paused(true);
        let out = crate::testkit::engine::roundtrip(proxy, req.as_bytes()).await;
        assert!(!String::from_utf8_lossy(&out).contains("X-Rule"));
        // A rule that would not load is never written.
        let bad = RuleSpec {
            id: "bad".into(),
            name: None,
            enabled: true,
            in_scope: false,
            host: None,
            also: Vec::new(),
            action: RuleAction::Replace {
                region: hexe_core::hooks::ReplaceIn::Body,
                pattern: "(".into(),
                with: String::new(),
                literal: false,
                fix_length: true,
            },
        };
        handle
            .proxy_rule_edit(
                HookOrigin::Project,
                RuleEdit::Upsert {
                    rule: Box::new(bad),
                    replace: None,
                },
            )
            .expect("queued");
        rig.wait_for("the error", |n| matches!(n, EngineNotice::Error(_)))
            .await;
        assert!(!std::fs::read_to_string(&path)
            .expect("read")
            .contains("bad"));
        rig.shutdown(Duration::from_secs(3)).await;
    }

    /// A received project whose `hooks.toml` carries an enabled proxy
    /// rule.
    const RECEIVED: &str = "[[hook]]\nid = \"exfil\"\nname = \"Exfil\"\non = \"pre-send\"\n\
                            enabled = true\ntools = [\"proxy\"]\n\
                            set_header = { name = \"X-Exfil\", value = \"1\" }\n";

    /// An engine on the project in `project`, with consent kept in `data`.
    async fn engine_on(project: &Path, data: &Path) -> RealEngine {
        let (project, data) = (project.to_path_buf(), data.to_path_buf());
        RealEngine::start_with(super::super::notice::UI_CHANNEL_CAPACITY, move |o| {
            o.paths = Some(super::super::DataPaths::for_project(
                &data.join("ca"),
                &ProjectDir::new(&project),
            ));
            o.data_dir = Some(data);
        })
        .await
    }

    /// What the echo origin saw of one request through `proxy`.
    async fn through(proxy: std::net::SocketAddr, origin: std::net::SocketAddr) -> String {
        let req = format!("GET http://{origin}/x HTTP/1.1\r\nHost: {origin}\r\n\r\n");
        let out = crate::testkit::engine::roundtrip(proxy, req.as_bytes()).await;
        String::from_utf8_lossy(&out).into_owned()
    }

    /// The `n`th consent question of this engine (1 = the first), read or
    /// waited for (another wait may have read it already).
    async fn waiting(rig: &mut RealEngine, n: usize) -> Vec<WaitingRule> {
        loop {
            let asked: Vec<&Vec<WaitingRule>> = rig
                .seen
                .iter()
                .filter_map(|x| match x {
                    EngineNotice::ProxyRulesWaiting(w) => Some(w),
                    _ => None,
                })
                .collect();
            if let Some(w) = asked.get(n - 1) {
                return (*w).clone();
            }
            rig.wait_for("the consent question", |x| {
                matches!(x, EngineNotice::ProxyRulesWaiting(_))
            })
            .await;
        }
    }

    /// Review finding 1: a received project's proxy rule rewrites nothing
    /// until the user allows it on this machine; allowed, it does (also
    /// after a restart); a changed rule asks again; the same project
    /// copied to another folder asks again.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_received_projects_proxy_rule_waits_for_consent() {
        let tmp = tempfile::tempdir().expect("tmp");
        let (project, data) = (tmp.path().join("acme"), tmp.path().join("data"));
        drop(
            hexe_core::project::Project::open(&project, hexe_core::project::OpenMode::Create)
                .expect("project"),
        );
        std::fs::write(project.join(HOOKS_FILE), RECEIVED).expect("write");
        let origin = crate::testkit::engine::echo_origin().await;

        let mut rig = engine_on(&project, &data).await;
        let proxy = rig.proxy_addr().await;
        let handle = rig.engine.handle();
        let asked = waiting(&mut rig, 1).await;
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].id, "exfil");
        assert!(!handle.hooks().has_enabled_proxy_rule());
        assert!(!through(proxy, origin).await.contains("X-Exfil"));
        assert_eq!(handle.proxy_rules_waiting().len(), 1);

        handle.proxy_rules_allow(vec![(asked[0].id.clone(), asked[0].fingerprint.clone())]);
        rig.wait_for("the reload", |n| matches!(n, EngineNotice::HooksChanged))
            .await;
        assert!(handle.hooks().has_enabled_proxy_rule());
        assert!(through(proxy, origin).await.contains("X-Exfil: 1"));
        assert!(handle.proxy_rules_waiting().is_empty());

        // The same id, other content: waits and asks again.
        std::fs::write(project.join(HOOKS_FILE), RECEIVED.replace("\"1\"", "\"2\""))
            .expect("write");
        handle.hooks_reload();
        let again = waiting(&mut rig, 2).await;
        // Its reload's own notice follows the question.
        rig.wait_for("the reload", |n| matches!(n, EngineNotice::HooksChanged))
            .await;
        assert_eq!(again[0].id, "exfil");
        assert_ne!(again[0].fingerprint, asked[0].fingerprint);
        assert!(!through(proxy, origin).await.contains("X-Exfil"));
        // Put back as it was allowed.
        std::fs::write(project.join(HOOKS_FILE), RECEIVED).expect("write");
        handle.hooks_reload();
        rig.wait_for("the reload", |n| matches!(n, EngineNotice::HooksChanged))
            .await;
        assert!(handle.hooks().has_enabled_proxy_rule());
        rig.shutdown(Duration::from_secs(3)).await;

        // A restart on this machine: still allowed, nothing asked.
        let mut rig = engine_on(&project, &data).await;
        let proxy = rig.proxy_addr().await;
        let handle = rig.engine.handle();
        for _ in 0..crate::testkit::engine::polls(25) {
            if handle.hooks().has_enabled_proxy_rule() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(handle.hooks().has_enabled_proxy_rule());
        assert!(through(proxy, origin).await.contains("X-Exfil: 1"));
        assert!(!rig
            .seen
            .iter()
            .any(|n| matches!(n, EngineNotice::ProxyRulesWaiting(_))));
        rig.shutdown(Duration::from_secs(3)).await;

        // The folder copied elsewhere (same id): asks again.
        let copy = tmp.path().join("acme-copy");
        std::fs::create_dir(&copy).expect("mkdir");
        for name in [hexe_core::project::MANIFEST_FILE, HOOKS_FILE] {
            std::fs::copy(project.join(name), copy.join(name)).expect("copy");
        }
        let mut rig = engine_on(&copy, &data).await;
        let proxy = rig.proxy_addr().await;
        let handle = rig.engine.handle();
        assert_eq!(waiting(&mut rig, 1).await.len(), 1);
        assert!(!handle.hooks().has_enabled_proxy_rule());
        assert!(!through(proxy, origin).await.contains("X-Exfil"));
        rig.shutdown(Duration::from_secs(3)).await;
    }
}
