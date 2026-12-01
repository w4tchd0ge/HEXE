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

use hexe_core::hooks::{
    set_enabled_in_toml, HookError, HookFile, HookOrigin, HookReport, HookSet, ScriptDir,
    SharedHooks, MAX_FILE,
};
use hexe_core::plugin::{FindingSide, PluginFinding};
use hexe_core::project::fsutil::{create_private_dir_all, write_atomic};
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

/// Reads both files (blocking); each failure is `(origin, reason)`.
fn read_set(paths: &HookPaths) -> (HookSet, Vec<(HookOrigin, String)>) {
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
    (set, problems)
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
    let read = tokio::task::spawn_blocking(move || read_set(&paths)).await;
    let (set, problems) = match read {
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
        for _ in 0..200 {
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
                        set_header = { name = \"X-Pentest\", value = \"elisa\" }\n";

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
        for _ in 0..200 {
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
}
