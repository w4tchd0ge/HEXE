//! What the Apprentice lens shows, computed when the app hands the lens a
//! new snapshot (never while drawing, rule 4): the inbox rows in order, the
//! thread's items, the scope the cage reads. Every string that came from
//! the MCP client or the model is clamped, then escaped like traffic
//! ([`crate::apprentice::cards::safe`]), before it is kept here.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use hexe_core::apprentice::handoff::{Handoff, HandoffKind, HandoffState, Payload};

use crate::apprentice::cards::safe;
use crate::apprentice::Extras;
use crate::engine::apprentice::{ApprenticeSnapshot, ExchangeEnding, ToolState};

/// Most bytes of a row's `What` kept (it is cut to the column anyway).
const MAX_WHAT: usize = 512;
/// Most thread items kept (the newest; the snapshot already keeps at most
/// 200 exchanges and 1000 handoffs).
pub const MAX_THREAD_ITEMS: usize = 4000;
/// Most bytes of one exchange's prose the thread shows (the tail).
pub const MAX_PROSE: usize = 16 * 1024;

/// What the app hands the lens: the snapshot and what the cards need.
#[derive(Debug, Clone, Default)]
pub struct LensData {
    /// The engine's Apprentice snapshot.
    pub snap: ApprenticeSnapshot,
    /// What the window's card builder reads besides the snapshot (the
    /// Transmuter chains, the import running, the last halt).
    pub extras: Extras,
    /// The enabled include rules the cage enforces, as text (escaped).
    pub include: Vec<String>,
    /// The enabled exclude rules, as text (escaped).
    pub exclude: Vec<String>,
    /// The project is temporary (handoffs are not kept).
    pub temporary: bool,
    /// Where prompts and tool results go when the model endpoint is not on
    /// loopback (`remote · host:port`; `None`: local).
    pub remote: Option<String>,
    /// The endpoint alone (`host:port`), for the lens header.
    pub endpoint: Option<String>,
    /// The configured endpoint is remote over plain `http`: wherever the
    /// lens names it, it says `unencrypted` (as the run panel's banner).
    pub plaintext: bool,
    /// What stands in place of the word `local` (`remote · host:port ·
    /// unencrypted`, `… · not in use`; `None`: the endpoint is loopback or
    /// not set). The app's `place_label`, so the lens and the window agree.
    pub place: Option<String>,
    /// The Tier-3 autonomous run, while one is starting or active: every
    /// surface of the lens that states the Apprentice's state says it, also
    /// when the MCP server is off.
    pub run: Option<RunBrief>,
    /// Now, in Unix milliseconds (ages; set by the app, then by the lens's
    /// minute tick).
    pub now_ms: u64,
}

/// The Tier-3 autonomous run as the lens states it (AT9): never `off`
/// while one is active.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunBrief {
    /// It is being brought up (not yet running).
    pub starting: bool,
    /// It is paused.
    pub paused: bool,
    /// Requests waiting for the operator in the run panel.
    pub waiting: usize,
    /// What decides a request, in plain words (`safe sends auto · mutations
    /// ask you`, or the allow-always rule in force).
    pub asks: String,
    /// It uploads to a remote endpoint (`host:port`, escaped).
    pub remote: Option<String>,
    /// The live key that opens the run panel (`None`: palette only).
    pub key: Option<String>,
}

impl RunBrief {
    /// `running`, `paused`, `starting`, with the waiting count when
    /// something waits: `running · 2 waiting for you`.
    pub fn state_words(&self) -> String {
        let state = if self.starting {
            "starting"
        } else if self.paused {
            "paused"
        } else {
            "running"
        };
        match self.waiting {
            0 => state.to_owned(),
            n => format!("{state} · {n} waiting for you"),
        }
    }
}

/// One inbox row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboxRow {
    /// The handoff.
    pub id: u64,
    /// Its kind.
    pub kind: HandoffKind,
    /// `url2-base32 · 3 steps`, a note title, `POST https://…` (escaped).
    pub what: String,
    /// The state word (`new`, `quarantined`, `pending`, `imported`, …).
    pub state: &'static str,
    /// A decision of the user still resolves it (the dot, bold Kind).
    pub needs: bool,
    /// It waits in the confirm queue.
    pub pending: bool,
    /// When it was made (Unix ms).
    pub created_ms: u64,
}

/// One item of the thread, oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThreadItem {
    /// `> prompt` (escaped), and its `about` references.
    Prompt {
        /// The prompt.
        text: String,
        /// The references, joined (escaped).
        about: String,
    },
    /// `name · ok`.
    Tool {
        /// The tool.
        name: String,
        /// What it did.
        word: Word,
    },
    /// The model's prose (bounded; escaped when drawn): attributed by
    /// HEXE's fixed words first (`model says · <model>`, as the window),
    /// never a card.
    Prose {
        /// The model id or client name (escaped, bounded; empty without one).
        who: String,
        /// An MCP client's text (`client says · …`), not the built-in model's.
        client: bool,
        /// The prose.
        text: String,
    },
    /// How the exchange ended, in HEXE's words.
    Ending(String),
    /// A call of an external MCP client (`client · cook_recipe ok`).
    Client {
        /// The tool.
        tool: String,
        /// It succeeded.
        ok: bool,
    },
    /// A handoff summary row (`Recipe url2-base32 · imported`): opens it in
    /// the inbox.
    Handoff {
        /// The handoff.
        id: u64,
        /// Its kind word.
        kind: &'static str,
        /// Its name (escaped).
        name: String,
        /// Its state word.
        state: &'static str,
    },
}

/// What a tool line says, mapped to tokens by the renderer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Word {
    /// `ok`, `sent`, `ran` (`ok`).
    Ok(&'static str),
    /// `running`, `denied`, `expired`, `approved` (`text_muted`).
    Muted(&'static str),
    /// `waiting for you` (`warn`).
    Waiting,
    /// `refused`, `dropped`, `failed` (`danger`).
    Bad(&'static str),
}

impl LensData {
    /// The handoff `id`, if kept.
    pub fn handoff(&self, id: u64) -> Option<&Arc<Handoff>> {
        self.snap.handoffs.iter().find(|h| h.id == id)
    }

    /// The inbox rows, in display order (§7): pending requests, then new
    /// recipes and quarantined notes, then the rest; each group newest
    /// first.
    pub fn inbox(&self) -> Vec<InboxRow> {
        let mut rows: Vec<InboxRow> = self
            .snap
            .handoffs
            .iter()
            .map(|h| InboxRow {
                id: h.id,
                kind: h.kind(),
                what: what(h, &self.snap),
                state: crate::apprentice::cards::state_label(h, &self.snap),
                needs: h.needs_me(),
                pending: h.state == HandoffState::Pending,
                created_ms: h.created_unix_ms,
            })
            .collect();
        rows.sort_by(|a, b| {
            group(a)
                .cmp(&group(b))
                .then(b.created_ms.cmp(&a.created_ms))
                .then(b.id.cmp(&a.id))
        });
        rows
    }

    /// The thread, oldest first: the built-in model's exchanges and the
    /// handoffs of external MCP clients, by time; at most
    /// [`MAX_THREAD_ITEMS`] (the newest).
    pub fn thread(&self) -> Vec<ThreadItem> {
        enum Entry<'a> {
            Exchange(&'a crate::engine::apprentice::ExchangeView),
            Client(&'a Handoff),
        }
        let ms = |t: SystemTime| {
            t.duration_since(UNIX_EPOCH)
                .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        };
        let mut entries: Vec<(u64, Entry)> = self
            .snap
            .thread
            .iter()
            .map(|ex| (ms(ex.at), Entry::Exchange(ex)))
            .chain(
                self.snap
                    .handoffs
                    .iter()
                    // MCP clients' calls belong to the main thread's view.
                    .filter(|_| self.snap.shown_thread.is_main())
                    .filter(|h| h.asked.as_ref().and_then(|a| a.exchange).is_none())
                    .map(|h| (h.created_unix_ms, Entry::Client(h))),
            )
            .collect();
        entries.sort_by_key(|(t, _)| *t);
        let mut out = Vec::new();
        for (_, e) in entries {
            match e {
                // A task's result in main (AP6 §16.3): HEXE's line, then the
                // task's answer as muted prose (data, never a card).
                Entry::Exchange(ex) if ex.from_task.is_some() => {
                    let label = ex.from_task.as_deref().unwrap_or_default();
                    out.push(ThreadItem::Ending(safe(label, 256)));
                    if !ex.prose.trim().is_empty() {
                        out.push(ThreadItem::Prose {
                            who: "task".into(),
                            client: false,
                            text: ex.prose.to_string(),
                        });
                    }
                }
                Entry::Exchange(ex) => {
                    out.push(ThreadItem::Prompt {
                        text: safe(&ex.prompt, hexe_core::apprentice::handoff::MAX_PROMPT),
                        about: safe(&ex.about.join(" · "), 512),
                    });
                    let mut held = ex
                        .handoffs
                        .iter()
                        .filter_map(|id| self.handoff(*id))
                        .filter(|h| matches!(h.kind(), HandoffKind::Send | HandoffKind::Check));
                    for t in ex.tools.iter() {
                        let is_held = matches!(t.name.as_str(), "send_request" | "run_check");
                        let word = match (t.state, is_held.then(|| held.next()).flatten()) {
                            (_, Some(h)) if h.state == HandoffState::Pending => Word::Waiting,
                            (ToolState::Refused, _) => Word::Bad("refused"),
                            (ToolState::Running, _) => Word::Muted("running"),
                            (ToolState::Ok, Some(h)) => held_word(h.state),
                            (ToolState::Ok, None) => Word::Ok("ok"),
                        };
                        out.push(ThreadItem::Tool {
                            name: safe(&t.name, 64),
                            word,
                        });
                    }
                    if !ex.prose.trim().is_empty() {
                        let mut start = ex.prose.len().saturating_sub(MAX_PROSE);
                        while !ex.prose.is_char_boundary(start) {
                            start += 1;
                        }
                        let tail = ex.prose.get(start..).unwrap_or_default();
                        let who = self
                            .snap
                            .driver
                            .model
                            .as_deref()
                            .map(|m| safe(m, 128))
                            .unwrap_or_default();
                        out.push(ThreadItem::Prose {
                            who,
                            client: false,
                            text: tail.to_owned(),
                        });
                    }
                    let ending = match &ex.ending {
                        Some(ExchangeEnding::Stopped(line)) => Some(safe(line, 1024)),
                        Some(ExchangeEnding::Halted(t)) => {
                            Some(format!("Halted at {}", crate::apprentice::clock(*t)))
                        }
                        Some(ExchangeEnding::Closed) => Some("Closed with the project".to_owned()),
                        _ => None,
                    };
                    if let Some(line) = ending {
                        out.push(ThreadItem::Ending(line));
                    }
                    if ex.incomplete && ex.restored {
                        out.push(ThreadItem::Ending("· incomplete".into()));
                    }
                    for m in ex.memory.iter() {
                        out.push(ThreadItem::Ending(safe(m, 256)));
                    }
                    for id in ex.handoffs.iter() {
                        if let Some(h) = self.handoff(*id) {
                            out.push(summary(h, &self.snap));
                        }
                    }
                }
                Entry::Client(h) => {
                    let (tool, ok) = h.did.first().map_or_else(
                        || (call_of(h).to_owned(), h.kind() != HandoffKind::Refusal),
                        |d| (safe(&d.tool, 64), d.ok),
                    );
                    out.push(ThreadItem::Client { tool, ok });
                    out.push(summary(h, &self.snap));
                }
            }
        }
        let over = out.len().saturating_sub(MAX_THREAD_ITEMS);
        out.drain(..over);
        out
    }
}

/// The inbox group: 0 pending, 1 new recipes and quarantined notes, 2 the
/// rest.
fn group(r: &InboxRow) -> u8 {
    if r.pending {
        0
    } else if r.needs {
        1
    } else {
        2
    }
}

/// The tool that makes a handoff of this kind (no `did` line kept).
fn call_of(h: &Handoff) -> &'static str {
    match h.kind() {
        HandoffKind::Recipe => "cook_recipe",
        HandoffKind::Cast => "propose_cast",
        HandoffKind::Note => "add_note",
        HandoffKind::Send => "send_request",
        HandoffKind::Check => "run_check",
        HandoffKind::Refusal => "tool call",
        HandoffKind::Task => "task_start",
        HandoffKind::Memory => "memory_write",
    }
}

/// What a held call's handoff did.
fn held_word(state: HandoffState) -> Word {
    match state {
        HandoffState::Sent => Word::Ok("sent"),
        HandoffState::Ran => Word::Ok("ran"),
        HandoffState::Approved => Word::Muted("approved"),
        HandoffState::Denied(_) => Word::Muted("denied"),
        HandoffState::Expired => Word::Muted("expired"),
        _ => Word::Ok("ok"),
    }
}

/// The handoff's name in a row (escaped).
pub fn name(h: &Handoff, snap: &ApprenticeSnapshot) -> String {
    match &h.payload {
        Payload::Recipe(r) => safe(&r.name, MAX_WHAT),
        Payload::Cast(c) => safe(&c.name, MAX_WHAT),
        Payload::Note { note_id } => snap
            .notes
            .iter()
            .find(|n| n.id == *note_id)
            .map(|n| {
                let t = n
                    .title
                    .as_deref()
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or(&n.node);
                safe(t, MAX_WHAT)
            })
            .unwrap_or_else(|| "note not found".to_owned()),
        Payload::Send(s) => format!("{} {}", safe(&s.method, 32), safe(&s.url, MAX_WHAT)),
        Payload::Check(c) => format!("{} at {}", safe(&c.check_id, 128), safe(&c.point, 128)),
        Payload::Refusal(r) => safe(&r.tool, 128),
        Payload::Task(t) => format!("{} · {}", safe(&t.thread, 16), safe(&t.title, MAX_WHAT)),
        Payload::Memory(m) => safe(&m.file, 128),
    }
}

/// The inbox `What` (escaped).
pub fn what(h: &Handoff, snap: &ApprenticeSnapshot) -> String {
    match &h.payload {
        Payload::Recipe(r) => {
            let n = r.steps.len();
            let steps = if n == 1 {
                "1 step".to_owned()
            } else {
                format!("{n} steps")
            };
            format!("{} · {steps}", safe(&r.name, MAX_WHAT))
        }
        Payload::Cast(c) => format!(
            "{} · {}",
            safe(&c.name, MAX_WHAT),
            crate::tools::quick_cast::count_label(hexe_core::ritual::PayloadCount::Exact(
                c.requests
            ))
        ),
        Payload::Refusal(r) => format!("{} · {}", safe(&r.tool, 64), safe(&r.what, MAX_WHAT)),
        Payload::Memory(m) if m.deleted => format!("{} · deleted", safe(&m.file, 64)),
        Payload::Memory(m) => format!(
            "{} · {} B · +{} −{}",
            safe(&m.file, 64),
            m.bytes_after,
            m.added,
            m.removed
        ),
        // UX 5: a send or check the built-in driver asked for names its
        // thread first (`task #3 · POST /cart`, `main · GET /`), before the
        // URL that may be cut.
        Payload::Send(_) | Payload::Check(_) => match asked_thread(h) {
            Some(t) => format!("{t} · {}", name(h, snap)),
            None => name(h, snap),
        },
        _ => name(h, snap),
    }
}

/// The short name of the driver thread that asked for `h` (`main`, `task
/// #3`), if one did (an MCP client's handoff has none).
pub fn asked_thread(h: &Handoff) -> Option<String> {
    let t = h.asked.as_ref()?.thread.as_ref()?;
    Some(match t.id.strip_prefix("task-") {
        Some(n) => format!("task #{}", safe(n, 8)),
        None => safe(&t.id, 16),
    })
}

/// The thread's summary row for `h`.
fn summary(h: &Handoff, snap: &ApprenticeSnapshot) -> ThreadItem {
    ThreadItem::Handoff {
        id: h.id,
        kind: h.kind().label(),
        name: name(h, snap),
        state: crate::apprentice::cards::state_label(h, snap),
    }
}

/// An age for the inbox column: `now`, `1 m`, `12 m`, `1 h`, `3 d`.
pub fn age(now_ms: u64, then_ms: u64) -> String {
    let s = now_ms.saturating_sub(then_ms) / 1000;
    match s {
        0..=59 => "now".to_owned(),
        60..=3599 => format!("{} m", s / 60),
        3600..=86_399 => format!("{} h", s / 3600),
        _ => format!("{} d", s / 86_400),
    }
}

/// An age for the detail header: `just now`, `1 m ago`, ….
pub fn age_ago(now_ms: u64, then_ms: u64) -> String {
    match age(now_ms, then_ms).as_str() {
        "now" => "just now".to_owned(),
        a => format!("{a} ago"),
    }
}

/// `HH:MM:SS` of a Unix-ms time ([`crate::apprentice::clock`]).
pub fn clock_ms(ms: u64) -> String {
    crate::apprentice::clock(UNIX_EPOCH + std::time::Duration::from_millis(ms))
}

/// The day of a Unix-ms time on the same clock as [`clock_ms`] (for
/// "today's" activity).
pub fn day_of(ms: u64) -> i64 {
    crate::apprentice::local_secs(ms / 1000).div_euclid(86_400)
}

/// Unix ms of `t`.
pub fn unix_ms(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ages_read_as_the_spec_writes_them() {
        assert_eq!(age(59_000, 0), "now");
        assert_eq!(age(60_000, 0), "1 m");
        assert_eq!(age(12 * 60_000, 0), "12 m");
        assert_eq!(age(3_600_000, 0), "1 h");
        assert_eq!(age(3 * 86_400_000, 0), "3 d");
        assert_eq!(age(0, 5_000), "now", "a clock behind never panics");
        assert_eq!(age_ago(61_000, 0), "1 m ago");
        assert_eq!(age_ago(1_000, 0), "just now");
        assert_eq!(clock_ms(13 * 3_600_000 + 58 * 60_000 + 2_000), "13:58:02");
    }
}
