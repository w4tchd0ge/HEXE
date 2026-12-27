//! The browser-observation store (BX6, G4; `docs/ux/hexglass.md` §9.4):
//! what HEXE's browser captured, per origin, persisted with the project in
//! `<project>/browser-observations.json` (owner-only, written atomically).
//!
//! - **In scope only.** [`ObservationStore::record`] takes a capture whose
//!   page (the document the browser read, so a path rule holds too) is in
//!   scope (an include rule takes it, no exclude does; an empty scope holds
//!   nothing here) and stores each endpoint only when it is in scope too;
//!   the others are counted, never stored. What the Map reads
//!   ([`ObservationStore::in_scope`], [`ObservationStore::endpoints_in_scope`])
//!   is filtered by the scope as it is now.
//! - **A reopened file is untrusted.** [`ObservationStore::open`] applies
//!   the capture caps and the values rule again and drops what fails (counts
//!   logged, never values).
//! - **Digests by default.** The store keeps what the capture carried: names,
//!   sizes, SHA-256 and the JWT flag, and a value only when the capture
//!   asked for values ([`super::capture`] refuses a value otherwise).
//! - **Latest capture wins** for an origin's cookies and storage; its
//!   endpoints are a union (capped). At most [`MAX_ORIGINS`] origins: the one
//!   captured longest ago goes first.
//!
//! The graph folds the store in through `graph::feed::browser`; the store
//! rows stay the truth. Reads are in memory; [`ObservationStore::save`]
//! writes on the blocking pool.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

use super::capture::{
    cookie_name, origin_text, parse_origin, sha_ok, storage_key, Capture, CookieObs, How,
    StorageObs, MAX_COOKIES, MAX_COOKIE_VALUE, MAX_KEYS, MAX_SIZE, MAX_STORAGE_VALUE,
    MAX_VALUES_TOTAL,
};
use crate::assets::validate::{self, HttpUrl};
use crate::project::fsutil;
use crate::scope::{Scope, ScopeStatus, UrlParts};

/// The store's file in the project directory.
pub const FILE: &str = "browser-observations.json";
/// Most origins kept.
pub const MAX_ORIGINS: usize = 64;
/// Most endpoints kept per origin.
pub const MAX_ENDPOINTS_PER_ORIGIN: usize = 512;
/// Largest file read (the caps keep a real one far below).
const MAX_FILE: u64 = 64 << 20;
/// The file format's version.
const VERSION: u32 = 1;

/// An endpoint a page named, kept under its own origin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndpointObs {
    /// The path, query dropped (`/api/orders`).
    pub path: String,
    /// How the page named it (the first way seen).
    pub how: How,
}

/// What the browser showed of one origin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OriginObs {
    /// `https://shop.example` (the scheme's default port left out).
    pub origin: String,
    /// The latest capture that touched it, Unix milliseconds.
    pub captured_ms: i64,
    /// Path and query of the latest page captured on it (its cookies and
    /// storage are that page's; the Map shows them while it is in scope).
    /// `None` for an origin only endpoints named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    /// The latest capture of this origin kept values.
    #[serde(default)]
    pub values: bool,
    /// The latest capture's cookies.
    #[serde(default)]
    pub cookies: Vec<CookieObs>,
    /// The latest capture's `localStorage`.
    #[serde(default)]
    pub local: Vec<StorageObs>,
    /// The latest capture's `sessionStorage`.
    #[serde(default)]
    pub session: Vec<StorageObs>,
    /// Every endpoint seen on it (union, capped).
    #[serde(default)]
    pub endpoints: Vec<EndpointObs>,
}

impl OriginObs {
    /// The origin, checked again (a hand-edited file is untrusted).
    pub fn url(&self) -> Option<HttpUrl> {
        parse_origin(&self.origin)
    }

    fn empty(origin: String, at: i64) -> Self {
        Self {
            origin,
            captured_ms: at,
            page: None,
            values: false,
            cookies: Vec::new(),
            local: Vec::new(),
            session: Vec::new(),
            endpoints: Vec::new(),
        }
    }
}

/// What one capture recorded (the `recorded` reply).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Recorded {
    /// Cookies kept.
    pub cookies: usize,
    /// Storage keys kept (both areas).
    pub storage_keys: usize,
    /// In-scope endpoints the capture named.
    pub endpoints: usize,
    /// Endpoints outside the scope: counted, not stored.
    pub dropped_out_of_scope: usize,
    /// Values were kept.
    pub values: bool,
}

/// Why a capture was not recorded.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RecordError {
    /// The capture's origin is not in scope: nothing was stored.
    #[error("the origin is out of scope")]
    OutOfScope,
}

/// Why the store's file could not be used.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// Reading or writing failed.
    #[error("{0}")]
    Io(String),
    /// The file is not a store this version reads (it was set aside).
    #[error("{} was unreadable and was set aside as {}", .file.display(), .moved.display())]
    Corrupt {
        /// The file.
        file: PathBuf,
        /// Where it went.
        moved: PathBuf,
    },
}

#[derive(Debug, Serialize, Deserialize)]
struct FileBody {
    version: u32,
    origins: Vec<OriginObs>,
}

/// The project's browser observations (one per project; cheap to share).
#[derive(Debug)]
pub struct ObservationStore {
    /// The file, or `None` for a store kept in memory only.
    path: Option<PathBuf>,
    origins: Mutex<BTreeMap<String, OriginObs>>,
    /// Serialises the writes, so they land in order.
    io: tokio::sync::Mutex<()>,
    changed: Arc<Notify>,
}

fn parts(u: &HttpUrl) -> UrlParts<'_> {
    UrlParts::new(u.scheme, &u.host, u.port, &u.target)
}

/// The path of a URL as the Map spells it (query dropped).
fn path_of(u: &HttpUrl) -> String {
    u.target.split('?').next().unwrap_or("/").to_owned()
}

impl ObservationStore {
    /// An empty store kept in memory only.
    pub fn in_memory() -> Self {
        Self::with(None, Vec::new())
    }

    fn with(path: Option<PathBuf>, rows: Vec<OriginObs>) -> Self {
        let origins = tidy(rows);
        Self {
            path,
            origins: Mutex::new(origins),
            io: tokio::sync::Mutex::new(()),
            changed: Arc::new(Notify::new()),
        }
    }

    /// Opens the store in `project_dir` (blocking: call it off the UI
    /// thread). A missing file is an empty store; an unreadable one is set
    /// aside (never deleted) and the store starts empty, with the error to
    /// say so.
    pub fn open(project_dir: &Path) -> (Self, Option<StoreError>) {
        let path = project_dir.join(FILE);
        match load(&path) {
            Ok(rows) => (Self::with(Some(path), rows), None),
            Err(e) => (Self::with(Some(path), Vec::new()), Some(e)),
        }
    }

    /// Woken after every change (the world task listens).
    pub fn changed(&self) -> Arc<Notify> {
        Arc::clone(&self.changed)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, OriginObs>> {
        self.origins.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Every origin, in origin order.
    pub fn snapshot(&self) -> Vec<OriginObs> {
        self.lock().values().cloned().collect()
    }

    /// What the Map shows under `scope` as it is now: an origin's cookies
    /// and storage while its captured page is in scope, its endpoints that
    /// are in scope; an origin with neither is left out. (The world task
    /// and the Map's extras read it off the UI thread.)
    pub fn in_scope(&self, scope: &Scope) -> Vec<OriginObs> {
        let g = self.lock();
        g.values()
            .filter_map(|o| {
                let url = o.url()?;
                let page = page_in_scope(o, &url, scope);
                let endpoints: Vec<EndpointObs> = o
                    .endpoints
                    .iter()
                    .filter(|e| endpoint_in_scope(&url, &e.path, scope))
                    .cloned()
                    .collect();
                if !page && endpoints.is_empty() {
                    return None;
                }
                let mut row = if page {
                    OriginObs {
                        endpoints: Vec::new(),
                        ..o.clone()
                    }
                } else {
                    OriginObs::empty(o.origin.clone(), o.captured_ms)
                };
                row.endpoints = endpoints;
                Some(row)
            })
            .collect()
    }

    /// The endpoints in `scope` now, per origin: all the Map's discovered
    /// rows need (no cookie, no storage, no value).
    pub fn endpoints_in_scope(&self, scope: &Scope) -> Vec<(HttpUrl, Vec<EndpointObs>)> {
        let g = self.lock();
        g.values()
            .filter_map(|o| {
                let url = o.url()?;
                let eps: Vec<EndpointObs> = o
                    .endpoints
                    .iter()
                    .filter(|e| endpoint_in_scope(&url, &e.path, scope))
                    .cloned()
                    .collect();
                (!eps.is_empty()).then_some((url, eps))
            })
            .collect()
    }

    /// Records `capture` at `now_ms` against `scope` (in memory; call
    /// [`Self::save`] to persist). Out-of-scope origins record nothing.
    pub fn record(
        &self,
        capture: &Capture,
        scope: &Scope,
        now_ms: i64,
    ) -> Result<Recorded, RecordError> {
        let in_scope = |u: &HttpUrl| scope.url_status(&parts(u)) == ScopeStatus::InScope;
        // The page the browser read, not its origin's root: a path include
        // takes it, a path exclude refuses it, HEXE-side.
        if !in_scope(&capture.page) {
            return Err(RecordError::OutOfScope);
        }
        let mut rec = Recorded {
            cookies: capture.cookies.len(),
            storage_keys: capture.local.len() + capture.session.len(),
            values: capture.values,
            ..Recorded::default()
        };
        let mut g = self.lock();
        let key = origin_text(&capture.origin);
        {
            let e = g
                .entry(key.clone())
                .or_insert_with(|| OriginObs::empty(key.clone(), now_ms));
            e.captured_ms = now_ms;
            e.page = Some(capture.page.target.clone());
            e.values = capture.values;
            e.cookies = capture.cookies.clone();
            e.local = capture.local.clone();
            e.session = capture.session.clone();
        }
        for ep in &capture.endpoints {
            if !in_scope(&ep.url) {
                rec.dropped_out_of_scope += 1;
                continue;
            }
            rec.endpoints += 1;
            let origin = origin_text(&ep.url);
            let e = g
                .entry(origin.clone())
                .or_insert_with(|| OriginObs::empty(origin, now_ms));
            e.captured_ms = now_ms;
            let path = path_of(&ep.url);
            if !e.endpoints.iter().any(|x| x.path == path)
                && e.endpoints.len() < MAX_ENDPOINTS_PER_ORIGIN
            {
                e.endpoints.push(EndpointObs { path, how: ep.how });
            }
        }
        // The origin captured longest ago goes first (never this one).
        while g.len() > MAX_ORIGINS {
            let oldest = g
                .values()
                .filter(|o| o.origin != key)
                .min_by_key(|o| o.captured_ms)
                .map(|o| o.origin.clone());
            match oldest {
                Some(o) => g.remove(&o),
                None => break,
            };
        }
        drop(g);
        self.changed.notify_one();
        Ok(rec)
    }

    /// Writes the store as it is now (blocking pool). A memory-only store
    /// writes nothing.
    pub async fn save(&self) -> Result<(), StoreError> {
        let Some(path) = self.path.clone() else {
            return Ok(());
        };
        let _order = self.io.lock().await;
        let body = FileBody {
            version: VERSION,
            origins: self.snapshot(),
        };
        let bytes = serde_json::to_vec(&body).map_err(|e| StoreError::Io(e.to_string()))?;
        tokio::task::spawn_blocking(move || fsutil::write_bounded(&path, &bytes, MAX_FILE))
            .await
            .map_err(|e| StoreError::Io(e.to_string()))?
            .map_err(|e| StoreError::Io(fsutil::io_reason(&e)))
    }
}

/// Reads the file; a missing one is empty, a bad one is set aside.
fn load(path: &Path) -> Result<Vec<OriginObs>, StoreError> {
    let bytes = match fsutil::read_bounded(path, MAX_FILE) {
        Ok(b) => b,
        Err(fsutil::ReadError::NotFound) => return Ok(Vec::new()),
        Err(fsutil::ReadError::Io(e)) => return Err(StoreError::Io(fsutil::io_reason(&e))),
        Err(_) => return Err(set_aside(path)),
    };
    match serde_json::from_slice::<FileBody>(&bytes) {
        Ok(b) if b.version == VERSION => Ok(b.origins),
        _ => Err(set_aside(path)),
    }
}

/// Whether `o`'s captured page is in `scope` (a row written before the page
/// was kept stands for its origin's root).
fn page_in_scope(o: &OriginObs, url: &HttpUrl, scope: &Scope) -> bool {
    let target = o.page.as_deref().unwrap_or("/");
    scope.url_status(&UrlParts::new(url.scheme, &url.host, url.port, target))
        == ScopeStatus::InScope
}

fn endpoint_in_scope(url: &HttpUrl, path: &str, scope: &Scope) -> bool {
    scope.url_status(&UrlParts::new(url.scheme, &url.host, url.port, path)) == ScopeStatus::InScope
}

/// A path the store keeps: what [`path_of`] makes of a checked URL.
fn path_ok(origin: &str, path: &str) -> bool {
    path.starts_with('/')
        && !path.contains(['?', '#'])
        && validate::http_url(&format!("{origin}{path}")).is_ok()
}

/// What [`tidy`] dropped from a reopened file (counts only: never a value).
#[derive(Debug, Default, PartialEq, Eq)]
struct Dropped {
    origins: usize,
    entries: usize,
    values: usize,
}

/// Drops what a capture could not have recorded: the caps, the values rule
/// (a value only on a row whose capture kept values) and [`MAX_ORIGINS`]
/// (the newest kept). A reopened file is untrusted (hand-edited, corrupt).
fn tidy(rows: Vec<OriginObs>) -> BTreeMap<String, OriginObs> {
    let mut d = Dropped::default();
    let mut out: BTreeMap<String, OriginObs> = BTreeMap::new();
    for mut o in rows {
        let Some(url) = o.url() else {
            d.origins += 1;
            continue;
        };
        // The key is the origin as a capture spells it.
        o.origin = origin_text(&url);
        if out.contains_key(&o.origin) {
            d.origins += 1;
            continue;
        }
        if o.page.as_deref().is_some_and(|p| {
            validate::http_url(&format!("{}{p}", o.origin)).is_err() || !p.starts_with('/')
        }) {
            o.page = None;
            d.entries += 1;
        }
        let mut total = 0usize;
        let values = o.values;
        let mut keep_value = |v: &mut Option<String>, max: usize| {
            if let Some(text) = v.take() {
                if values && text.len() <= max && total + text.len() <= MAX_VALUES_TOTAL {
                    total += text.len();
                    *v = Some(text);
                } else {
                    d.values += 1;
                }
            }
        };
        let before = o.cookies.len();
        let mut names: Vec<String> = Vec::new();
        o.cookies.retain(|c| {
            let ok = cookie_name(&c.name)
                && sha_ok(&c.sha256)
                && c.size <= MAX_SIZE
                && !names.contains(&c.name);
            if ok {
                names.push(c.name.clone());
            }
            ok
        });
        o.cookies.truncate(MAX_COOKIES);
        for c in &mut o.cookies {
            keep_value(&mut c.value, MAX_COOKIE_VALUE);
        }
        let mut cut = before - o.cookies.len();
        for area in [&mut o.local, &mut o.session] {
            let before = area.len();
            let mut keys: Vec<String> = Vec::new();
            area.retain(|i| {
                let ok = storage_key(&i.key)
                    && sha_ok(&i.sha256)
                    && i.size <= MAX_SIZE
                    && !keys.contains(&i.key);
                if ok {
                    keys.push(i.key.clone());
                }
                ok
            });
            area.truncate(MAX_KEYS);
            for i in area.iter_mut() {
                keep_value(&mut i.value, MAX_STORAGE_VALUE);
                i.value_omitted &= values;
            }
            cut += before - area.len();
        }
        let before = o.endpoints.len();
        let mut paths: Vec<String> = Vec::new();
        let origin = o.origin.clone();
        o.endpoints.retain(|e| {
            let ok = path_ok(&origin, &e.path) && !paths.contains(&e.path);
            if ok {
                paths.push(e.path.clone());
            }
            ok
        });
        o.endpoints.truncate(MAX_ENDPOINTS_PER_ORIGIN);
        cut += before - o.endpoints.len();
        d.entries += cut;
        out.insert(o.origin.clone(), o);
    }
    // At most MAX_ORIGINS: the ones captured longest ago go first.
    if out.len() > MAX_ORIGINS {
        let mut by_age: Vec<(i64, String)> = out
            .values()
            .map(|o| (o.captured_ms, o.origin.clone()))
            .collect();
        by_age.sort();
        let extra = out.len() - MAX_ORIGINS;
        for (_, k) in by_age.into_iter().take(extra) {
            out.remove(&k);
            d.origins += 1;
        }
    }
    if d != Dropped::default() {
        tracing::warn!(
            origins = d.origins,
            entries = d.entries,
            values = d.values,
            "Hexglass: the browser-observation file held what a capture cannot record; dropped"
        );
    }
    out
}

fn set_aside(path: &Path) -> StoreError {
    match fsutil::quarantine(path) {
        Ok(moved) => StoreError::Corrupt {
            file: path.to_path_buf(),
            moved,
        },
        Err(e) => StoreError::Io(fsutil::io_reason(&e)),
    }
}

#[cfg(test)]
#[path = "observations_tests.rs"]
mod tests;
