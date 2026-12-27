//! Canary sightings (BX7, G5; `docs/ux/hexglass.md` §10): a canary that
//! HEXE's browser saw reach a DOM sink (`innerHTML`, `document.write`, …).
//!
//! Until BX7 every canary hit was a traffic transaction ([`super::CanaryHit`]
//! carries a `txn`). A sighting has none: the page's own script put the token
//! into a sink. So sightings get their own store, persisted with the project
//! in `<project>/canary-sightings.json` (owner-only, written atomically), and
//! **link** to the history row of the page that carried them; they never
//! become hits (design §13.3: hits stay wire-only).
//!
//! - **Untrusted input.** [`parse_sighting`] reads the bridge's
//!   `canary.sighting` body: every field is checked and capped here (snippet
//!   ≤ [`MAX_SNIPPET`] and stack ≤ [`MAX_STACK`] characters, URLs ≤
//!   [`MAX_URL`] bytes); over a cap is an error naming the field, never a
//!   panic (proptest below).
//! - **Unknown ids** are the caller's check (the canary engine knows the
//!   active set); [`SightingStore::note_unknown`] counts what it dropped.
//! - **Folding.** A repeat of the same canary, sink, page and snippet adds
//!   to its row's count instead of a new row.
//! - **Per-origin room** (§10.3). A row counts under its frame's origin
//!   (`scheme://host:port`; the page's when the frame has none). One origin
//!   keeps at most [`MAX_PER_ORIGIN`] rows and gives up its own oldest for a
//!   new one; when the store's [`MAX_SIGHTINGS`] are full (more than eight
//!   origins), the oldest row of the origin holding the most goes, the new
//!   row's own origin on a tie. So a page flooding sightings gives up its
//!   own rows: it never pushes out the rows of a site holding as few as it
//!   does, and never takes one below its fair share of a full store. The
//!   rows each origin lost are counted ([`SightingStore::evicted`]).
//! - **A reopened file is untrusted** ([`SightingStore::open`]): every cap
//!   is applied again and what fails is dropped (counts logged).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tokio::sync::Notify;

use super::CanaryId;
use crate::assets::validate::{self, HttpUrl};
use crate::project::fsutil;

/// The store's file in the project directory.
pub const FILE: &str = "canary-sightings.json";
/// Longest snippet, in characters.
pub const MAX_SNIPPET: usize = 512;
/// Longest stack, in characters.
pub const MAX_STACK: usize = 2048;
/// Longest page or frame URL, in bytes.
pub const MAX_URL: usize = 2048;
/// Most sightings kept.
pub const MAX_SIGHTINGS: usize = 1024;
/// Most sightings kept for one origin (an eighth of the store: eight sites
/// fill it before any takes room from another).
pub const MAX_PER_ORIGIN: usize = 128;
/// Most origins whose evictions are counted (the rest are not).
const MAX_EVICTED_ORIGINS: usize = 256;
/// Longest `id` read (a canary token is far shorter).
const MAX_ID: usize = 64;
/// Largest `when_ms` (`2^53 - 1`, what a JavaScript number holds exactly).
const MAX_WHEN: u64 = (1 << 53) - 1;
/// Largest file read (the caps keep a real one far below).
const MAX_FILE: u64 = 32 << 20;
/// The file format's version.
const VERSION: u32 = 1;

/// The DOM sink a sighting says the canary reached (§10.2), by its wire
/// name (`where`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Sink {
    /// `Element.innerHTML` / `ShadowRoot.innerHTML` set.
    InnerHtml,
    /// `Element.outerHTML` set.
    OuterHtml,
    /// `Element.insertAdjacentHTML`.
    InsertAdjacentHtml,
    /// `Range.createContextualFragment`.
    CreateContextualFragment,
    /// `document.write` / `writeln`.
    DocumentWrite,
    /// The `Function` constructor.
    Function,
    /// `setTimeout` with a string.
    SetTimeout,
    /// `setInterval` with a string.
    SetInterval,
    /// `setAttribute(NS)` on an event handler or URL attribute.
    SetAttribute,
    /// `HTMLScriptElement.src` set.
    ScriptSrc,
    /// `HTMLIFrameElement.src` set.
    IframeSrc,
    /// `HTMLIFrameElement.srcdoc` set.
    IframeSrcdoc,
    /// `HTMLAnchorElement.href` set.
    AHref,
}

impl Sink {
    /// Every sink, in §10.2's order.
    pub const ALL: [Sink; 13] = [
        Sink::InnerHtml,
        Sink::OuterHtml,
        Sink::InsertAdjacentHtml,
        Sink::CreateContextualFragment,
        Sink::DocumentWrite,
        Sink::Function,
        Sink::SetTimeout,
        Sink::SetInterval,
        Sink::SetAttribute,
        Sink::ScriptSrc,
        Sink::IframeSrc,
        Sink::IframeSrcdoc,
        Sink::AHref,
    ];

    /// The wire name (`where`), also what the UI shows.
    pub const fn as_str(self) -> &'static str {
        match self {
            Sink::InnerHtml => "innerHTML",
            Sink::OuterHtml => "outerHTML",
            Sink::InsertAdjacentHtml => "insertAdjacentHTML",
            Sink::CreateContextualFragment => "createContextualFragment",
            Sink::DocumentWrite => "document.write",
            Sink::Function => "Function",
            Sink::SetTimeout => "setTimeout",
            Sink::SetInterval => "setInterval",
            Sink::SetAttribute => "setAttribute",
            Sink::ScriptSrc => "script.src",
            Sink::IframeSrc => "iframe.src",
            Sink::IframeSrcdoc => "iframe.srcdoc",
            Sink::AHref => "a.href",
        }
    }

    /// Parses a wire name.
    pub fn parse(s: &str) -> Option<Sink> {
        Sink::ALL.into_iter().find(|k| k.as_str() == s)
    }
}

impl Serialize for Sink {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Sink {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Sink::parse(&s).ok_or_else(|| serde::de::Error::custom("not a sink"))
    }
}

/// A `canary.sighting` body, checked (§10.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SightingReport {
    /// The token the page carried (well-formed; whether it is a canary is
    /// the caller's check).
    pub canary: CanaryId,
    /// The page (the tab's URL, from the browser), checked.
    pub page: HttpUrl,
    /// The frame's URL: an http(s) URL as written by [`HttpUrl`]'s
    /// `Display`, `about:blank` or `about:srcdoc`.
    pub frame_url: String,
    /// The sink.
    pub sink: Sink,
    /// Text around the token (page-reported).
    pub snippet: String,
    /// The page's stack at the sink (page-reported; may be empty).
    pub stack: String,
    /// The browser's clock, Unix milliseconds.
    pub when_ms: i64,
}

/// Why a `canary.sighting` body was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SightingError {
    /// A field is missing, the wrong shape or over its cap.
    #[error("{field}: {message}")]
    Bad {
        /// The field (`id`, `url`, …).
        field: &'static str,
        /// Why.
        message: &'static str,
    },
}

fn bad(field: &'static str, message: &'static str) -> SightingError {
    SightingError::Bad { field, message }
}

/// A page URL a sighting may carry: absolute http(s), ≤ [`MAX_URL`] bytes.
fn page_url(s: &str) -> Option<HttpUrl> {
    if s.len() > MAX_URL {
        return None;
    }
    validate::http_url(s).ok()
}

/// `scheme://host:port` of the frame's URL when it is http(s), else of
/// the page's; "" when neither is (a row that cannot be stored).
fn origin_key(frame_url: &str, url: &str) -> String {
    page_url(frame_url)
        .or_else(|| page_url(url))
        .map(|u| format!("{}://{}:{}", u.scheme.as_str(), u.host, u.port))
        .unwrap_or_default()
}

/// A frame URL a sighting may carry, as stored; `None` when it is not one.
fn frame_url(s: &str) -> Option<String> {
    if s == "about:blank" || s == "about:srcdoc" {
        return Some(s.to_owned());
    }
    page_url(s).map(|u| u.to_string())
}

/// `s` when it has 1..=`max` characters (`allow_empty`: 0..=`max`).
fn text<'a>(
    body: &'a Map<String, Value>,
    field: &'static str,
    max: usize,
    allow_empty: bool,
) -> Result<&'a str, SightingError> {
    let s = match body.get(field) {
        Some(Value::String(s)) => s.as_str(),
        None | Some(Value::Null) if allow_empty => "",
        _ => return Err(bad(field, "must be a string")),
    };
    // Bytes first: a character is at most 4 bytes, so a longer string is
    // over the cap without counting it.
    if s.len() > max * 4 || s.chars().count() > max {
        return Err(bad(field, "over its cap"));
    }
    if s.is_empty() && !allow_empty {
        return Err(bad(field, "must not be empty"));
    }
    Ok(s)
}

/// Reads a `canary.sighting` body (untrusted: the page wrote the snippet
/// and the stack; the worker took the URLs from the browser).
pub fn parse_sighting(body: &Map<String, Value>) -> Result<SightingReport, SightingError> {
    let id = match body.get("id") {
        Some(Value::String(s)) if s.len() <= MAX_ID => s,
        _ => return Err(bad("id", "must be a canary token")),
    };
    let canary = CanaryId::parse(id).map_err(|_| bad("id", "must be a canary token"))?;
    let page = match body.get("url") {
        Some(Value::String(s)) => page_url(s),
        _ => None,
    }
    .ok_or_else(|| bad("url", "must be an absolute http(s) URL of 2 KiB or less"))?;
    let frame = match body.get("frame_url") {
        Some(Value::String(s)) => frame_url(s),
        _ => None,
    }
    .ok_or_else(|| {
        bad(
            "frame_url",
            "must be an http(s) URL, about:blank or about:srcdoc",
        )
    })?;
    let sink = match body.get("where") {
        Some(Value::String(s)) => Sink::parse(s),
        _ => None,
    }
    .ok_or_else(|| bad("where", "not a watched sink"))?;
    let snippet = text(body, "snippet", MAX_SNIPPET, false)?;
    if !snippet.contains(canary.as_str()) {
        return Err(bad("snippet", "must contain the token"));
    }
    let stack = text(body, "stack", MAX_STACK, true)?;
    let when_ms = match body.get("when_ms") {
        Some(Value::Number(n)) => n.as_u64().filter(|w| *w <= MAX_WHEN),
        _ => None,
    }
    .and_then(|w| i64::try_from(w).ok())
    .ok_or_else(|| bad("when_ms", "must be milliseconds since 1970"))?;
    Ok(SightingReport {
        canary,
        page,
        frame_url: frame,
        sink,
        snippet: snippet.to_owned(),
        stack: stack.to_owned(),
        when_ms,
    })
}

/// One sighting as kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sighting {
    /// Its number (grows; never reused in a project).
    pub n: u64,
    /// The canary.
    pub canary: CanaryId,
    /// The sink.
    #[serde(rename = "where")]
    pub sink: Sink,
    /// The page's URL.
    pub url: String,
    /// The frame's URL.
    pub frame_url: String,
    /// Text around the token (page-reported).
    pub snippet: String,
    /// The page's stack (page-reported).
    #[serde(default)]
    pub stack: String,
    /// The browser's clock at the first sighting, Unix milliseconds.
    pub when_ms: i64,
    /// HEXE's clock at the first sighting.
    pub seen_ms: i64,
    /// HEXE's clock at the latest repeat.
    pub last_ms: i64,
    /// How many times it was seen (repeats fold in).
    pub count: u32,
    /// The history row of the page that carried it (the "page" link).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<i64>,
}

impl Sighting {
    /// The page URL, checked again (a hand-edited file is untrusted).
    pub fn page_url(&self) -> Option<HttpUrl> {
        page_url(&self.url)
    }

    /// The origin the row counts under (see the module header).
    pub fn origin(&self) -> String {
        origin_key(&self.frame_url, &self.url)
    }

    fn same_as(&self, r: &SightingReport, url: &str) -> bool {
        self.canary == r.canary
            && self.sink == r.sink
            && self.url == url
            && self.snippet == r.snippet
    }
}

/// What [`SightingStore::record`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recorded {
    /// The row's number.
    pub n: u64,
    /// A new row (else a repeat folded into one).
    pub new: bool,
    /// The row's page link after recording.
    pub page: Option<i64>,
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

#[derive(Debug, Default, Serialize, Deserialize)]
struct FileBody {
    version: u32,
    #[serde(default)]
    next: u64,
    #[serde(default)]
    unknown: u64,
    #[serde(default)]
    sightings: Vec<Sighting>,
    /// Rows each origin lost to the caps.
    #[serde(default)]
    evicted: BTreeMap<String, u64>,
}

#[derive(Debug, Default)]
struct Rows {
    rows: Vec<Sighting>,
    next: u64,
    unknown: u64,
    /// Rows kept per origin (always the count of `rows` by [`Sighting::origin`]).
    per_origin: HashMap<String, usize>,
    /// Rows each origin lost to the caps.
    evicted: BTreeMap<String, u64>,
}

impl Rows {
    /// Recounts `per_origin` from the rows.
    fn recount(&mut self) {
        self.per_origin.clear();
        for r in &self.rows {
            *self.per_origin.entry(r.origin()).or_default() += 1;
        }
    }

    /// Removes the oldest row of `origin` and counts it; false if it has none.
    fn evict_oldest_of(&mut self, origin: &str) -> bool {
        let Some(at) = self.rows.iter().position(|r| r.origin() == origin) else {
            return false;
        };
        self.rows.remove(at);
        if let Some(n) = self.per_origin.get_mut(origin) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                self.per_origin.remove(origin);
            }
        }
        if self.evicted.len() < MAX_EVICTED_ORIGINS || self.evicted.contains_key(origin) {
            let e = self.evicted.entry(origin.to_owned()).or_default();
            *e = e.saturating_add(1);
        }
        true
    }

    /// Makes room for one new row of `origin` (see the module header).
    fn make_room(&mut self, origin: &str) {
        if self.per_origin.get(origin).copied().unwrap_or(0) >= MAX_PER_ORIGIN {
            self.evict_oldest_of(origin);
        }
        while self.rows.len() >= MAX_SIGHTINGS {
            let mine = self.per_origin.get(origin).copied().unwrap_or(0);
            // The origin holding the most rows; the new row's own on a tie.
            let largest = self
                .per_origin
                .iter()
                .filter(|(o, n)| **n > mine && o.as_str() != origin)
                .max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)))
                .map(|(o, _)| o.clone());
            let victim = largest.unwrap_or_else(|| origin.to_owned());
            if !self.evict_oldest_of(&victim) {
                // Counts out of step with the rows: recount, then drop the
                // store's oldest so the loop always ends.
                self.recount();
                if self.rows.is_empty() {
                    break;
                }
                self.rows.remove(0);
                self.recount();
            }
        }
    }
}

/// The project's canary sightings (one per project; cheap to share).
#[derive(Debug)]
pub struct SightingStore {
    /// The file, or `None` for a store kept in memory only.
    path: Option<PathBuf>,
    rows: Mutex<Rows>,
    /// Serialises the writes, so they land in order.
    io: tokio::sync::Mutex<()>,
    changed: Arc<Notify>,
}

impl SightingStore {
    /// An empty store kept in memory only.
    pub fn in_memory() -> Self {
        Self::with(None, FileBody::default())
    }

    fn with(path: Option<PathBuf>, body: FileBody) -> Self {
        Self {
            path,
            rows: Mutex::new(tidy(body)),
            io: tokio::sync::Mutex::new(()),
            changed: Arc::new(Notify::new()),
        }
    }

    /// Opens the store in `project_dir` (blocking: call it off the UI
    /// thread). A missing file is an empty store; an unreadable one is set
    /// aside (never deleted) and the store starts empty, with the error.
    pub fn open(project_dir: &Path) -> (Self, Option<StoreError>) {
        let path = project_dir.join(FILE);
        match load(&path) {
            Ok(body) => (Self::with(Some(path), body), None),
            Err(e) => (Self::with(Some(path), FileBody::default()), Some(e)),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Rows> {
        self.rows.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Woken after every change.
    pub fn changed(&self) -> Arc<Notify> {
        Arc::clone(&self.changed)
    }

    /// Every sighting, oldest first.
    pub fn snapshot(&self) -> Vec<Sighting> {
        self.lock().rows.clone()
    }

    /// The sightings of `canary`, oldest first.
    pub fn of(&self, canary: &CanaryId) -> Vec<Sighting> {
        self.lock()
            .rows
            .iter()
            .filter(|s| &s.canary == canary)
            .cloned()
            .collect()
    }

    /// How many rows are kept.
    pub fn len(&self) -> usize {
        self.lock().rows.len()
    }

    /// True when none is kept.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// How many sightings of unknown ids were dropped (in this project).
    pub fn unknown(&self) -> u64 {
        self.lock().unknown
    }

    /// Rows each origin lost to the per-origin and store caps (in this
    /// project), by `scheme://host:port`.
    pub fn evicted(&self) -> BTreeMap<String, u64> {
        self.lock().evicted.clone()
    }

    /// Rows kept for `origin` (`scheme://host:port`).
    pub fn kept_for(&self, origin: &str) -> usize {
        self.lock().per_origin.get(origin).copied().unwrap_or(0)
    }

    /// Counts one sighting of an id that is no active canary (dropped);
    /// returns the new total.
    pub fn note_unknown(&self) -> u64 {
        let mut g = self.lock();
        g.unknown = g.unknown.saturating_add(1);
        g.unknown
    }

    /// Records `report` at `now_ms` with the page's history row (when
    /// found), in memory; call [`Self::save`] to persist.
    pub fn record(&self, report: &SightingReport, page: Option<i64>, now_ms: i64) -> Recorded {
        let url = report.page.to_string();
        let mut g = self.lock();
        let rec = if let Some(row) = g.rows.iter_mut().find(|s| s.same_as(report, &url)) {
            row.count = row.count.saturating_add(1);
            row.last_ms = now_ms;
            if page.is_some() {
                row.page = page;
            }
            Recorded {
                n: row.n,
                new: false,
                page: row.page,
            }
        } else {
            let n = g.next.max(1);
            g.next = n + 1;
            let origin = origin_key(&report.frame_url, &url);
            g.make_room(&origin);
            *g.per_origin.entry(origin).or_default() += 1;
            g.rows.push(Sighting {
                n,
                canary: report.canary.clone(),
                sink: report.sink,
                url,
                frame_url: report.frame_url.clone(),
                snippet: report.snippet.clone(),
                stack: report.stack.clone(),
                when_ms: report.when_ms,
                seen_ms: now_ms,
                last_ms: now_ms,
                count: 1,
                page,
            });
            Recorded { n, new: true, page }
        };
        drop(g);
        self.changed.notify_one();
        rec
    }

    /// Drops every sighting of `canary` (it was deleted); returns how many.
    pub fn remove_canary(&self, canary: &CanaryId) -> usize {
        let mut g = self.lock();
        let before = g.rows.len();
        g.rows.retain(|s| &s.canary != canary);
        let gone = before - g.rows.len();
        if gone > 0 {
            g.recount();
        }
        drop(g);
        if gone > 0 {
            self.changed.notify_one();
        }
        gone
    }

    /// Writes the store as it is now (blocking pool). A memory-only store
    /// writes nothing.
    pub async fn save(&self) -> Result<(), StoreError> {
        let Some(path) = self.path.clone() else {
            return Ok(());
        };
        let _order = self.io.lock().await;
        let body = {
            let g = self.lock();
            FileBody {
                version: VERSION,
                next: g.next,
                unknown: g.unknown,
                sightings: g.rows.clone(),
                evicted: g.evicted.clone(),
            }
        };
        let bytes = serde_json::to_vec(&body).map_err(|e| StoreError::Io(e.to_string()))?;
        tokio::task::spawn_blocking(move || fsutil::write_bounded(&path, &bytes, MAX_FILE))
            .await
            .map_err(|e| StoreError::Io(e.to_string()))?
            .map_err(|e| StoreError::Io(fsutil::io_reason(&e)))
    }
}

/// Reads the file; a missing one is empty, a bad one is set aside.
fn load(path: &Path) -> Result<FileBody, StoreError> {
    let bytes = match fsutil::read_bounded(path, MAX_FILE) {
        Ok(b) => b,
        Err(fsutil::ReadError::NotFound) => return Ok(FileBody::default()),
        Err(fsutil::ReadError::Io(e)) => return Err(StoreError::Io(fsutil::io_reason(&e))),
        Err(_) => return Err(set_aside(path)),
    };
    match serde_json::from_slice::<FileBody>(&bytes) {
        Ok(b) if b.version == VERSION => Ok(b),
        _ => Err(set_aside(path)),
    }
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

/// Whether a reopened row is one [`SightingStore::record`] could have made.
fn row_ok(s: &Sighting) -> bool {
    let chars = |t: &str, max: usize| t.len() <= max * 4 && t.chars().count() <= max;
    CanaryId::parse(s.canary.as_str()).is_ok()
        && s.page_url().is_some()
        && frame_url(&s.frame_url).is_some()
        && !s.snippet.is_empty()
        && chars(&s.snippet, MAX_SNIPPET)
        && s.snippet.contains(s.canary.as_str())
        && chars(&s.stack, MAX_STACK)
        && s.count >= 1
        && s.n >= 1
        && s.page.is_none_or(|p| p >= 1)
}

/// Drops what a recording could not have made, duplicate numbers, rows
/// past an origin's [`MAX_PER_ORIGIN`] and past [`MAX_SIGHTINGS`] (the
/// newest kept); keeps `next` above every row.
fn tidy(body: FileBody) -> Rows {
    let total = body.sightings.len();
    let mut rows: Vec<Sighting> = body.sightings.into_iter().filter(row_ok).collect();
    rows.sort_by_key(|s| s.n);
    rows.dedup_by_key(|s| s.n);
    // Newest first: each origin keeps its newest rows.
    let mut kept: HashMap<String, usize> = HashMap::new();
    let mut keep = vec![false; rows.len()];
    for (i, r) in rows.iter().enumerate().rev() {
        let n = kept.entry(r.origin()).or_default();
        if *n < MAX_PER_ORIGIN {
            *n += 1;
            keep[i] = true;
        }
    }
    let mut flags = keep.into_iter();
    rows.retain(|_| flags.next().unwrap_or(false));
    let over = rows.len().saturating_sub(MAX_SIGHTINGS);
    rows.drain(..over);
    let dropped = total - rows.len();
    if dropped > 0 {
        tracing::warn!(
            dropped,
            "canary sightings: the file held rows a sighting cannot make; dropped"
        );
    }
    let next = rows
        .iter()
        .map(|s| s.n.saturating_add(1))
        .max()
        .unwrap_or(1)
        .max(body.next)
        .max(1);
    let mut evicted = body.evicted;
    while evicted.len() > MAX_EVICTED_ORIGINS {
        evicted.pop_last();
    }
    let mut out = Rows {
        rows,
        next,
        unknown: body.unknown,
        per_origin: HashMap::new(),
        evicted,
    };
    out.recount();
    out
}

#[cfg(test)]
#[path = "sightings_tests.rs"]
mod tests;
