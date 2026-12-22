//! The user's extensions in HEXE's browser, the engine side (BX-E,
//! `docs/design/managed-browser.md` §5.1, [`hexe_core::browser::user_ext`]).
//!
//! - The catalogue is `[browser.extensions]` of the user's `config.toml`
//!   (in [`BrowserSettings::user_extensions`]); the project's list is
//!   `[settings.browser] extensions = [...]` in `project.toml`.
//! - [`EngineHandle::browser_ext_inspect`] inspects every catalogue folder
//!   on the blocking pool and answers [`EngineNotice::BrowserExtensions`]
//!   (name, path, on in this project, manifest, refusal, consent).
//! - [`EngineHandle::browser_ext_set`] turns one on or off for the
//!   project: the manifest is written, and turning one on **on this
//!   machine** allows its files as they are now (the toggle is the
//!   consent, as for plugin autoload); a received or copied project, or
//!   changed files, wait for [`EngineHandle::browser_ext_allow_and_plan`]
//!   (the launch's question).
//! - [`plan_list`] is what a launch loads: the project's entries that are
//!   allowed for exactly their current files; the rest are lines (refused,
//!   not in the catalogue) or wait for the question.
//!
//! Consent is kept in the project consent store
//! ([`hexe_core::project::consent::ConsentStore`], item `browser-ext:<name>`)
//! and for the session when the store cannot be written. Nothing here is on
//! the agent surface: every call loads code into the browser.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex, PoisonError};

use hexe_core::actions::ProjectKey;
use hexe_core::browser::user_ext::{self, Inspected, Refusal, ToLoad};
use hexe_core::browser::BrowserSettings;
use hexe_core::project::consent::{Consent, ConsentStore};
use hexe_core::project::ProjectDir;

use super::notice::EngineNotice;
use super::{EngineHandle, Inner};

/// The table under `[settings]` in `project.toml` that holds the list.
pub const PROJECT_TABLE: &str = "browser";
/// Its key.
pub const PROJECT_KEY: &str = "extensions";

/// Whether the project's entry may load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Allowed {
    /// Allowed on this machine for exactly these files.
    Yes,
    /// Never allowed on this machine (a received or copied project, or a
    /// store that could not be read).
    New,
    /// Allowed before; the files (or the folder) changed since.
    Changed,
}

/// One catalogue entry as Settings and the launch see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtView {
    /// The catalogue name.
    pub name: String,
    /// The folder, as configured.
    pub path: String,
    /// The project turns it on.
    pub on: bool,
    /// What the folder holds: its manifest and hash, or why it is refused.
    pub status: Result<Inspected, Refusal>,
    /// Consent for the current files (meaningful when inspected).
    pub allowed: Allowed,
    /// The consent fingerprint of the current files (empty when refused).
    pub fingerprint: String,
}

impl ExtView {
    /// True when it is on but waits for the user's question.
    pub fn waits(&self) -> bool {
        self.on && self.status.is_ok() && self.allowed != Allowed::Yes
    }
}

/// An entry of the project's list that is not in the catalogue (a received
/// project naming an extension this machine does not list).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unlisted(pub String);

/// The engine's consent for user extensions: the machine-local store and
/// what this session allowed.
#[derive(Debug, Default)]
pub(super) struct ExtSlot {
    session: StdMutex<Consent>,
    /// Held while `project.toml` is rewritten (writes land in order).
    io: tokio::sync::Mutex<()>,
}

fn store(inner: &Inner) -> Option<ConsentStore> {
    inner
        .options
        .data_dir
        .as_deref()
        .map(ConsentStore::in_data_dir)
}

fn project_dir(inner: &Inner) -> Option<ProjectDir> {
    inner
        .options
        .paths
        .as_ref()
        .map(|p| ProjectDir::new(p.project_dir.clone()))
}

/// The project's list (blocking): valid names, in order, each once.
pub fn read_project_list(dir: &ProjectDir) -> Vec<String> {
    let Ok(settings) = hexe_core::project::read_settings(dir) else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    let list = settings
        .get(PROJECT_TABLE)
        .and_then(toml::Value::as_table)
        .and_then(|t| t.get(PROJECT_KEY))
        .and_then(toml::Value::as_array);
    for v in list.into_iter().flatten() {
        if let Some(n) = v.as_str() {
            if user_ext::valid_name(n)
                && !out.iter().any(|x| x == n)
                && out.len() < user_ext::MAX_LOADED
            {
                out.push(n.to_owned());
            }
        }
    }
    out
}

/// Writes the project's list (blocking).
fn write_project_list(dir: &ProjectDir, list: &[String]) -> Result<(), String> {
    hexe_core::project::update_settings(dir, |s| {
        let table = s
            .entry(PROJECT_TABLE)
            .or_insert_with(|| toml::Value::Table(toml::Table::new()));
        if !table.is_table() {
            *table = toml::Value::Table(toml::Table::new());
        }
        if let Some(t) = table.as_table_mut() {
            if list.is_empty() {
                t.remove(PROJECT_KEY);
            } else {
                t.insert(
                    PROJECT_KEY.into(),
                    toml::Value::Array(list.iter().cloned().map(toml::Value::String).collect()),
                );
            }
        }
        if table.as_table().is_some_and(toml::Table::is_empty) {
            s.remove(PROJECT_TABLE);
        }
    })
    .map_err(|e| e.to_string())
}

/// What the store and the session allow for the open project (blocking).
fn consent(inner: &Inner, dir: Option<&ProjectDir>) -> Consent {
    let mut c = match (store(inner), dir.and_then(|d| ProjectKey::for_dir(d).ok())) {
        (Some(s), Some(k)) => {
            let c = s.load(&k);
            if let Some(why) = &c.warning {
                tracing::warn!("browser extension consent: {why}; extensions wait");
            }
            c
        }
        _ => Consent::default(),
    };
    let session = inner
        .browser_ext
        .session
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    for (item, fp) in session.items() {
        c.grant(&item, &fp);
    }
    c
}

/// Allows `items` (name, fingerprint) for the open project: this session
/// at once, on this machine when there is a store (blocking).
fn grant(inner: &Inner, dir: Option<&ProjectDir>, items: &[(String, String)]) {
    let items: Vec<(String, String)> = items
        .iter()
        .filter(|(n, _)| user_ext::valid_name(n))
        .map(|(n, fp)| (user_ext::consent_item(n), fp.clone()))
        .collect();
    {
        let mut s = inner
            .browser_ext
            .session
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        for (item, fp) in &items {
            s.grant(item, fp);
        }
    }
    if let (Some(s), Some(k)) = (store(inner), dir.and_then(|d| ProjectKey::for_dir(d).ok())) {
        if let Err(e) = s.grant(&k, &items) {
            tracing::warn!(error = %e, "browser extension consent not saved; this session only");
        }
    }
}

/// Inspects the catalogue against the project's list and consent
/// (blocking): one view per catalogue entry, in catalogue order, and the
/// project's names the catalogue does not hold.
pub(super) fn views(
    inner: &Inner,
    catalogue: &[(String, String)],
) -> (Vec<ExtView>, Vec<Unlisted>) {
    let dir = project_dir(inner);
    let list = dir.as_ref().map(read_project_list).unwrap_or_default();
    let consent = consent(inner, dir.as_ref());
    let mut out = Vec::with_capacity(catalogue.len());
    for (name, path) in catalogue {
        let source = PathBuf::from(path);
        let status = if user_ext::valid_name(name) {
            user_ext::inspect(&source)
        } else {
            Err(Refusal::BadName)
        };
        let fingerprint = status
            .as_ref()
            .map(|i| user_ext::fingerprint(&source, &i.hash))
            .unwrap_or_default();
        let item = user_ext::consent_item(name);
        let allowed = if !fingerprint.is_empty() && consent.allows(&item, &fingerprint) {
            Allowed::Yes
        } else if consent.knows(&item) {
            Allowed::Changed
        } else {
            Allowed::New
        };
        out.push(ExtView {
            name: name.clone(),
            path: path.clone(),
            on: list.iter().any(|n| n == name),
            status,
            allowed,
            fingerprint,
        });
    }
    let unlisted = list
        .into_iter()
        .filter(|n| !catalogue.iter().any(|(c, _)| c == n))
        .map(Unlisted)
        .collect();
    (out, unlisted)
}

/// What a launch loads and says (blocking): the allowed entries, the
/// confirm dialog's lines for the rest, and those waiting for the question.
pub(super) fn plan_list(
    inner: &Inner,
    settings: &BrowserSettings,
) -> (Vec<ToLoad>, Vec<String>, Vec<ExtView>, ExtReport) {
    let (views, unlisted) = views(inner, &settings.user_extensions);
    // What Settings shows follows the launch's own look at the folders.
    let report = ExtReport {
        views: views.clone(),
        unlisted: unlisted.iter().map(|u| u.0.clone()).collect(),
    };
    let mut load = Vec::new();
    let mut lines = Vec::new();
    let mut waiting = Vec::new();
    for v in views.into_iter().filter(|v| v.on) {
        match &v.status {
            Err(why) => lines.push(format!("{} · refused · {why}", v.name)),
            Ok(_) if v.allowed == Allowed::Yes => load.push(ToLoad {
                name: v.name.clone(),
                source: PathBuf::from(&v.path),
                fingerprint: v.fingerprint.clone(),
            }),
            Ok(_) => {
                lines.push(format!(
                    "{} · not loaded · {}",
                    v.name,
                    match v.allowed {
                        Allowed::Changed => "changed since you allowed it",
                        _ => "not allowed on this machine yet",
                    }
                ));
                waiting.push(v);
            }
        }
    }
    for Unlisted(n) in unlisted {
        lines.push(format!(
            "{n} · not loaded · not in your extension list (Settings › Browser)"
        ));
    }
    (load, lines, waiting, report)
}

impl EngineHandle {
    /// Inspects `catalogue` (`(name, folder)`, `~` expanded) against the
    /// open project on the blocking pool; answered by
    /// [`EngineNotice::BrowserExtensions`].
    pub fn browser_ext_inspect(&self, catalogue: Vec<(String, String)>) {
        let inner = self.inner.clone();
        tokio::spawn(async move {
            deliver_views(&inner, catalogue).await;
        });
    }

    /// Turns `name` on (`on`) or off for the open project; turning it on
    /// allows its current files on this machine. Answered by
    /// [`EngineNotice::BrowserExtensions`]; `Err` in the notice's error.
    /// `catalogue` is what Settings shows (the folder of `name` is read
    /// from it).
    pub fn browser_ext_set(&self, catalogue: Vec<(String, String)>, name: String, on: bool) {
        let inner = self.inner.clone();
        tokio::spawn(async move {
            let _io = inner.browser_ext.io.lock().await;
            let i2 = inner.clone();
            let c2 = catalogue.clone();
            let result = tokio::task::spawn_blocking(move || set(&i2, &c2, &name, on))
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
            if let Err(e) = result {
                inner
                    .ui
                    .deliver(EngineNotice::BrowserExtensionsFailed(e))
                    .await;
            }
            deliver_views(&inner, catalogue).await;
        });
    }

    /// Allows `items` (name, fingerprint) on this machine (Settings'
    /// question was answered Allow); answered by
    /// [`EngineNotice::BrowserExtensions`] for `catalogue`.
    pub fn browser_ext_allow(
        &self,
        catalogue: Vec<(String, String)>,
        items: Vec<(String, String)>,
    ) {
        let inner = self.inner.clone();
        tokio::spawn(async move {
            allow(&inner, items).await;
            deliver_views(&inner, catalogue).await;
        });
    }

    /// Allows `items` (name, fingerprint) on this machine (the launch's
    /// question was answered Allow), then plans the launch again.
    pub fn browser_ext_allow_and_plan(&self, items: Vec<(String, String)>) {
        let inner = self.inner.clone();
        let handle = self.clone();
        tokio::spawn(async move {
            allow(&inner, items).await;
            handle.browser_plan();
        });
    }

    /// The user extensions the running browser loaded (the `ext n` chip).
    pub fn browser_ext_loaded(&self) -> usize {
        self.inner
            .browser
            .user_loaded
            .load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// Grants `items` off the async threads.
async fn allow(inner: &Arc<Inner>, items: Vec<(String, String)>) {
    let i2 = inner.clone();
    let _ = tokio::task::spawn_blocking(move || {
        let dir = project_dir(&i2);
        grant(&i2, dir.as_ref(), &items);
    })
    .await;
}

/// Turns `name` on or off (blocking).
fn set(inner: &Inner, catalogue: &[(String, String)], name: &str, on: bool) -> Result<(), String> {
    let Some(dir) = project_dir(inner) else {
        return Err("No project open · extensions are turned on per project".to_owned());
    };
    if !user_ext::valid_name(name) {
        return Err(format!("{name:?} is not an extension name"));
    }
    let path = catalogue.iter().find(|(n, _)| n == name).map(|(_, p)| p);
    let Some(path) = path.filter(|_| on) else {
        if on {
            return Err(format!("{name} is not in your extension list"));
        }
        let mut list = read_project_list(&dir);
        list.retain(|n| n != name);
        return write_project_list(&dir, &list);
    };
    let mut list = read_project_list(&dir);
    {
        let source = Path::new(path);
        let got =
            user_ext::inspect(source).map_err(|why| format!("{name} not turned on · {why}"))?;
        if !list.iter().any(|n| n == name) {
            list.push(name.to_owned());
        }
        write_project_list(&dir, &list)?;
        grant(
            inner,
            Some(&dir),
            &[(name.to_owned(), user_ext::fingerprint(source, &got.hash))],
        );
    }
    Ok(())
}

async fn deliver_views(inner: &Arc<Inner>, catalogue: Vec<(String, String)>) {
    let i2 = inner.clone();
    let Ok((views, unlisted)) = tokio::task::spawn_blocking(move || views(&i2, &catalogue)).await
    else {
        return;
    };
    inner
        .ui
        .deliver(EngineNotice::BrowserExtensions(Arc::new(ExtReport {
            views,
            unlisted: unlisted.into_iter().map(|u| u.0).collect(),
        })))
        .await;
}

/// The catalogue as inspected, for Settings.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExtReport {
    /// One view per catalogue entry.
    pub views: Vec<ExtView>,
    /// Names the project turns on that the catalogue does not hold.
    pub unlisted: Vec<String>,
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn the_project_list_is_read_and_written_in_settings_browser() {
        let tmp = tempfile::tempdir().unwrap();
        let p = hexe_core::project::Project::open(
            &tmp.path().join("p"),
            hexe_core::project::OpenMode::Create,
        )
        .unwrap();
        let dir = p.dir().clone();
        assert!(read_project_list(&dir).is_empty());
        write_project_list(&dir, &["a".into(), "b".into()]).unwrap();
        assert_eq!(read_project_list(&dir), ["a", "b"]);
        let text = std::fs::read_to_string(dir.manifest()).unwrap();
        assert!(text.contains("[settings.browser]"), "{text}");
        write_project_list(&dir, &[]).unwrap();
        assert!(read_project_list(&dir).is_empty());
        assert!(!std::fs::read_to_string(dir.manifest())
            .unwrap()
            .contains("browser"));
        // Junk in a received manifest is skipped, never loaded.
        hexe_core::project::update_settings(&dir, |s| {
            let mut t = toml::Table::new();
            t.insert(
                PROJECT_KEY.into(),
                toml::Value::Array(vec![
                    toml::Value::String("../x".into()),
                    toml::Value::Integer(3),
                    toml::Value::String("ok".into()),
                    toml::Value::String("ok".into()),
                ]),
            );
            s.insert(PROJECT_TABLE.into(), toml::Value::Table(t));
        })
        .unwrap();
        assert_eq!(read_project_list(&dir), ["ok"]);
    }

    /// An engine on the project in `project`, with consent kept in `data`.
    async fn engine_on(project: &Path, data: &Path) -> crate::testkit::engine::RealEngine {
        let (project, data) = (project.to_path_buf(), data.to_path_buf());
        crate::testkit::engine::RealEngine::start_with(
            super::super::notice::UI_CHANNEL_CAPACITY,
            move |o| {
                o.paths = Some(super::super::DataPaths::for_project(
                    &data.join("ca"),
                    &ProjectDir::new(&project),
                ));
                o.data_dir = Some(data);
            },
        )
        .await
    }

    /// The view of the one catalogue entry, inspected now.
    async fn look(
        rig: &mut crate::testkit::engine::RealEngine,
        catalogue: &[(String, String)],
    ) -> ExtView {
        rig.engine.handle().browser_ext_inspect(catalogue.to_vec());
        answer(rig).await
    }

    /// The view in the next extension report. Every call of the handle is
    /// answered by exactly one report, so a test reads one per call: a
    /// report left unread would be taken for the answer of the next call.
    async fn answer(rig: &mut crate::testkit::engine::RealEngine) -> ExtView {
        match rig
            .wait_for("the extension report", |n| {
                matches!(n, EngineNotice::BrowserExtensions(_))
            })
            .await
        {
            EngineNotice::BrowserExtensions(r) => r.views.first().cloned().expect("a view"),
            _ => unreachable!(),
        }
    }

    /// A received project's extension list loads nothing until allowed on
    /// this machine; allowed it is (also after a restart); changed files
    /// wait again; the project copied to another folder asks again. The
    /// launch's list holds only what is allowed.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_received_projects_extensions_wait_for_consent() {
        let tmp = tempfile::tempdir().unwrap();
        let (project, data) = (tmp.path().join("acme"), tmp.path().join("data"));
        let p = hexe_core::project::Project::open(&project, hexe_core::project::OpenMode::Create)
            .unwrap();
        // Received: the list names `probe`, nothing allowed here.
        write_project_list(p.dir(), &["probe".into()]).unwrap();
        drop(p);
        let ext = tmp.path().join("probe");
        std::fs::create_dir(&ext).unwrap();
        std::fs::write(
            ext.join("manifest.json"),
            r#"{"manifest_version":3,"name":"Probe","version":"1.0"}"#,
        )
        .unwrap();
        let catalogue = vec![("probe".to_owned(), ext.display().to_string())];

        let mut rig = engine_on(&project, &data).await;
        let v = look(&mut rig, &catalogue).await;
        assert!(v.on);
        assert_eq!(v.allowed, Allowed::New);
        assert!(v.waits());
        let settings = BrowserSettings {
            user_extensions: catalogue.clone(),
            ..BrowserSettings::default()
        };
        let inner = rig.engine.handle().inner.clone();
        let (load, lines, waiting, report) = plan_list(&inner, &settings);
        assert!(load.is_empty(), "nothing loads before Allow");
        // Settings gets the launch's look too (real-app run: the list
        // showed `allowed` for files the launch found changed).
        assert_eq!(
            report.views.first().map(|v| v.allowed.clone()),
            Some(Allowed::New)
        );
        assert_eq!(waiting.len(), 1);
        assert!(
            lines[0].contains("not allowed on this machine"),
            "{lines:?}"
        );

        rig.engine.handle().browser_ext_allow(
            catalogue.clone(),
            vec![("probe".into(), v.fingerprint.clone())],
        );
        // The allow's own report, not a second inspection racing it: that
        // left one report unread, which the next look took for its answer
        // (seen under a loaded gate: `Yes` where `Changed` was expected).
        let v = answer(&mut rig).await;
        assert_eq!(v.allowed, Allowed::Yes);
        let (load, _, waiting, _) = plan_list(&inner, &settings);
        assert_eq!(load.len(), 1);
        assert!(waiting.is_empty());

        // Changed files wait again.
        std::fs::write(ext.join("bg.js"), "// new\n").unwrap();
        assert_eq!(look(&mut rig, &catalogue).await.allowed, Allowed::Changed);
        std::fs::remove_file(ext.join("bg.js")).unwrap();
        rig.shutdown(std::time::Duration::from_secs(3)).await;

        // A restart on this machine: still allowed.
        let mut rig = engine_on(&project, &data).await;
        assert_eq!(look(&mut rig, &catalogue).await.allowed, Allowed::Yes);
        rig.shutdown(std::time::Duration::from_secs(3)).await;

        // The project copied elsewhere asks again.
        let copy = tmp.path().join("acme-copy");
        std::fs::create_dir(&copy).unwrap();
        std::fs::copy(
            project.join(hexe_core::project::MANIFEST_FILE),
            copy.join(hexe_core::project::MANIFEST_FILE),
        )
        .unwrap();
        let mut rig = engine_on(&copy, &data).await;
        let v = look(&mut rig, &catalogue).await;
        assert!(v.on);
        assert_eq!(v.allowed, Allowed::New);
        rig.shutdown(std::time::Duration::from_secs(3)).await;
    }
}
