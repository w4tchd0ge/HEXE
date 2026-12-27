//! The quarantined, attributed agent-notes layer (§11.2).
//!
//! Everything the Apprentice emits as a note lands here, **never** in the
//! operator's per-row history comment. A note is attributed (`source =
//! apprentice`, type-enforced), timestamped, pinned to a graph node, and born
//! [`NoteStatus::Quarantined`]: the operator reviews it and either
//! [`accepts`](NoteStore::set_status) or [`discards`](NoteStore::set_status)
//! it. The layer is diffable (JSON lines) and deletable
//! ([`NoteStore::remove`]).
//!
//! The store is a small in-memory, `Arc`-shared log guarded by a plain mutex;
//! every operation is O(1)/O(n) over a capped vector and never blocks. The
//! TUI engine persists a [`snapshot`](NoteStore::snapshot) to
//! `<project>/apprentice/notes.jsonl` off the UI thread; tests use it purely
//! in memory.

use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Most notes kept (older ones are dropped oldest-first once the cap is hit).
pub const MAX_NOTES: usize = 2000;
/// Longest note body, in bytes (retrieval-not-ingestion applies to writes too).
pub const MAX_BODY: usize = 8 * 1024;
/// Longest note title, in bytes.
pub const MAX_TITLE: usize = 256;
/// Longest node reference, in bytes.
pub const MAX_NODE: usize = 512;

/// Largest `notes.jsonl` read back: [`MAX_NOTES`] notes at their caps fit
/// even when every byte is written as a six-byte JSON escape, so no file
/// HEXE wrote is over it (a larger one is set aside, not read).
pub const MAX_FILE: u64 = 128 * 1024 * 1024;
/// Largest id read back; no log counts this far, and the next id must fit.
const MAX_ID: u64 = u64::MAX / 2;

/// Who wrote a note. Only ever the Apprentice — the type makes the attribution
/// un-forgeable, so an agent note can never be confused for an operator one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoteSource {
    /// The local-LLM Apprentice agent (§11).
    #[serde(rename = "apprentice")]
    Apprentice,
}

impl NoteSource {
    /// The stable lowercase tag.
    pub const fn tag(self) -> &'static str {
        match self {
            Self::Apprentice => "apprentice",
        }
    }
}

/// Where a quarantined note is in the operator's review.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteStatus {
    /// Written by the agent, not yet reviewed (the default on creation).
    Quarantined,
    /// The operator kept it.
    Accepted,
    /// The operator rejected it (kept in the log until removed, for audit).
    Discarded,
}

impl NoteStatus {
    /// A short label for the drawer.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Quarantined => "quarantined",
            Self::Accepted => "accepted",
            Self::Discarded => "discarded",
        }
    }
}

/// One agent note: attributed, timestamped, pinned to a node, reviewable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentNote {
    /// Monotonic id within this engagement's note log.
    pub id: u64,
    /// When it was written (Unix milliseconds).
    pub created_unix_ms: u64,
    /// Who wrote it (always [`NoteSource::Apprentice`]).
    pub source: NoteSource,
    /// The graph node reference the note is about (free text, e.g.
    /// `host:shop.example`), as the agent named it.
    pub node: String,
    /// Optional short title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The note body (agent-authored, untrusted text; render escaped).
    pub body: String,
    /// Review state; born [`NoteStatus::Quarantined`].
    pub status: NoteStatus,
}

/// A thread-safe, `Arc`-shareable log of agent notes.
#[derive(Clone, Default)]
pub struct NoteStore {
    inner: Arc<Mutex<Inner>>,
}

#[derive(Default)]
struct Inner {
    next_id: u64,
    notes: Vec<AgentNote>,
}

impl std::fmt::Debug for NoteStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NoteStore").finish_non_exhaustive()
    }
}

impl NoteStore {
    /// A new, empty note log.
    pub fn new() -> Self {
        Self::default()
    }

    /// Rebuilds a store from previously [`snapshot`](Self::snapshot)ted notes
    /// (e.g. loaded from `notes.jsonl`). Ids continue past the largest seen.
    /// The file may come from someone else, so the caps of [`Self::add`]
    /// apply again and a note with an id no log reaches is dropped.
    pub fn from_notes(mut notes: Vec<AgentNote>) -> Self {
        notes.retain(|n| n.id <= MAX_ID);
        let over = notes.len().saturating_sub(MAX_NOTES);
        notes.drain(..over);
        for n in &mut notes {
            n.node = clamp(&n.node, MAX_NODE);
            n.title = n.title.as_deref().map(|t| clamp(t, MAX_TITLE));
            n.body = clamp(&n.body, MAX_BODY);
        }
        let next_id = notes.iter().map(|n| n.id).max().map_or(0, |m| m + 1);
        Self {
            inner: Arc::new(Mutex::new(Inner { next_id, notes })),
        }
    }

    /// Writes a new quarantined note, truncating over-long fields to their
    /// caps. Returns the stored note (with its assigned id and timestamp).
    pub fn add(&self, node: &str, title: Option<&str>, body: &str) -> AgentNote {
        let note = AgentNote {
            id: 0, // replaced below under the lock
            created_unix_ms: now_ms(),
            source: NoteSource::Apprentice,
            node: clamp(node, MAX_NODE),
            title: title.map(|t| clamp(t, MAX_TITLE)).filter(|t| !t.is_empty()),
            body: clamp(body, MAX_BODY),
            status: NoteStatus::Quarantined,
        };
        // Lock held only for the vector push; no await inside.
        let mut inner = self.lock();
        let id = inner.next_id;
        inner.next_id += 1;
        let mut stored = note;
        stored.id = id;
        inner.notes.push(stored.clone());
        if inner.notes.len() > MAX_NOTES {
            let drop = inner.notes.len() - MAX_NOTES;
            inner.notes.drain(0..drop);
        }
        stored
    }

    /// Every note, oldest first.
    pub fn list(&self) -> Vec<AgentNote> {
        self.lock().notes.clone()
    }

    /// Just the notes still awaiting review.
    pub fn quarantined(&self) -> Vec<AgentNote> {
        self.lock()
            .notes
            .iter()
            .filter(|n| n.status == NoteStatus::Quarantined)
            .cloned()
            .collect()
    }

    /// How many notes are still quarantined.
    pub fn quarantined_count(&self) -> usize {
        self.lock()
            .notes
            .iter()
            .filter(|n| n.status == NoteStatus::Quarantined)
            .count()
    }

    /// Moves a note's review state (accept / discard). Returns false for an
    /// unknown id.
    pub fn set_status(&self, id: u64, status: NoteStatus) -> bool {
        let mut inner = self.lock();
        match inner.notes.iter_mut().find(|n| n.id == id) {
            Some(n) => {
                n.status = status;
                true
            }
            None => false,
        }
    }

    /// Deletes a note entirely. Returns false for an unknown id.
    pub fn remove(&self, id: u64) -> bool {
        let mut inner = self.lock();
        let before = inner.notes.len();
        inner.notes.retain(|n| n.id != id);
        inner.notes.len() != before
    }

    /// A clone of every note, for persistence/diffing.
    pub fn snapshot(&self) -> Vec<AgentNote> {
        self.list()
    }

    /// Serialises the log as newline-delimited JSON (one note per line) for a
    /// diffable, deletable on-disk layer.
    pub fn to_jsonl(&self) -> String {
        let mut out = String::new();
        for note in self.lock().notes.iter() {
            // In-memory structs round-trip; a serialisation failure is
            // impossible, but never panic — skip the line instead.
            if let Ok(line) = serde_json::to_string(note) {
                out.push_str(&line);
                out.push('\n');
            }
        }
        out
    }

    /// Parses a newline-delimited JSON note log. Malformed lines are skipped
    /// (never panics), so a hand-edited or partially-written file still loads.
    pub fn from_jsonl(text: &str) -> Self {
        let notes = text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .filter_map(|l| serde_json::from_str::<AgentNote>(l).ok())
            .collect();
        Self::from_notes(notes)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        // A poisoned lock only means a prior panic while mutating; recover the
        // guard rather than propagate the panic (rule: never crash the engine).
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// Truncates `s` to at most `max` bytes on a char boundary.
fn clamp(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_owned();
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_owned()
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_notes_are_quarantined_and_attributed() {
        let store = NoteStore::new();
        let n = store.add("host:shop.example", Some("auth"), "uses JWT in cookie");
        assert_eq!(n.source, NoteSource::Apprentice);
        assert_eq!(n.status, NoteStatus::Quarantined);
        assert_eq!(n.id, 0);
        assert_eq!(store.quarantined_count(), 1);
    }

    #[test]
    fn review_moves_status_and_remove_deletes() {
        let store = NoteStore::new();
        let a = store.add("host:a", None, "one");
        let b = store.add("host:b", None, "two");
        assert!(store.set_status(a.id, NoteStatus::Accepted));
        assert!(store.set_status(b.id, NoteStatus::Discarded));
        assert_eq!(store.quarantined_count(), 0);
        assert!(!store.set_status(999, NoteStatus::Accepted));
        assert!(store.remove(a.id));
        assert!(!store.remove(a.id));
        assert_eq!(store.list().len(), 1);
    }

    #[test]
    fn fields_are_clamped_to_caps() {
        let store = NoteStore::new();
        let big = "x".repeat(MAX_BODY + 100);
        let n = store.add(&"n".repeat(MAX_NODE + 10), None, &big);
        assert!(n.body.len() <= MAX_BODY);
        assert!(n.node.len() <= MAX_NODE);
    }

    #[test]
    fn jsonl_round_trips_and_skips_garbage() {
        let store = NoteStore::new();
        store.add("host:a", Some("t"), "body");
        store.add("param:id", None, "another");
        let jsonl = store.to_jsonl();
        let mut with_garbage = jsonl.clone();
        with_garbage.push_str("{ not valid json\n\n");
        let reloaded = NoteStore::from_jsonl(&with_garbage);
        assert_eq!(reloaded.list().len(), 2);
        // Ids continue past the largest reloaded id.
        let fresh = reloaded.add("host:c", None, "c");
        assert_eq!(fresh.id, 2);
    }

    /// CRASHFILES-10: a received log is held to the caps, and an id at the
    /// end of the range does not overflow the next one.
    #[test]
    fn a_received_log_is_held_to_the_caps() {
        let mut note = NoteStore::new().add("host:a", None, "x");
        note.body = "b".repeat(MAX_BODY + 1);
        let mut last = note.clone();
        last.id = u64::MAX;
        let mut notes = vec![note; MAX_NOTES + 1];
        notes.push(last);
        let store = NoteStore::from_notes(notes);
        assert_eq!(store.list().len(), MAX_NOTES);
        assert!(store.list().iter().all(|n| n.body.len() == MAX_BODY));
        assert_eq!(store.add("host:b", None, "next").id, 1);
    }

    #[test]
    fn oldest_notes_drop_at_the_cap() {
        let store = NoteStore::new();
        for i in 0..(MAX_NOTES + 5) {
            store.add("host:a", None, &i.to_string());
        }
        assert_eq!(store.list().len(), MAX_NOTES);
        // The earliest ids are gone; the newest remain.
        assert!(store.list().iter().all(|n| n.id >= 5));
    }
}
