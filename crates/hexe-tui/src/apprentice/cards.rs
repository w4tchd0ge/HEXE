//! Handoff cards (`docs/ux/apprentice.md` §4): what the window draws for a
//! typed handoff. Built by HEXE from the [`Handoff`] record only, never from
//! model or client prose; every string the client could have chosen (a
//! recipe name, a step argument, a note, a URL, a refused tool name) is
//! clamped, then escaped like traffic ([`crate::ui::escape`]), before it is
//! measured or laid out (§12).

use hexe_core::apprentice::handoff::{
    clamp, CageNote, CastPayload, CheckPayload, Handoff, HandoffKind, HandoffState, Payload,
    RecipePayload, RefusalPayload, SampleResult, SendPayload,
};
use hexe_core::apprentice::{AgentNote, NoteStatus};

use super::{CardButton, Extras};
use crate::engine::apprentice::{ApprenticeSnapshot, ExchangeView};
use crate::ui::escape::escaped_text;

/// A note title or the node it is about: shown at most this many bytes.
const MAX_TITLE: usize = 256;
/// The node a note is about (stored up to 512 B; shown in 40 cells).
const MAX_NODE: usize = 512;
/// A note body (stored up to 8 KiB).
const MAX_BODY: usize = 8 * 1024;
/// Rows of a note body the window shows (the cut row included).
pub const NOTE_ROWS: usize = 4;
/// A model-chosen name in a card header (40 cells, §4.4).
pub const NAME_CELLS: u16 = 40;
/// A step argument (`key=value`): at most this many cells.
pub const ARG_CELLS: u16 = 24;
/// The share string is shown up to this many characters, then `…`.
pub const SHARE_SHOWN: usize = 50;

/// How a piece of card text is drawn (mapped to theme tokens by the
/// renderer; no new colour).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// `text`.
    Text,
    /// `text`, bold.
    Bold,
    /// `text_muted`.
    Muted,
    /// `ok`.
    Ok,
    /// `warn`.
    Warn,
    /// `danger`.
    Danger,
    /// `danger`, bold (the word `Refused`).
    DangerBold,
    /// The `string` syntax role (sample and result).
    Str,
    /// The `http.method` syntax role.
    Method,
    /// `text_disabled`, struck through (a discarded note).
    Struck,
}

/// One run of card text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seg {
    /// The text, already escaped.
    pub text: String,
    /// How it is drawn.
    pub tone: Tone,
}

impl Seg {
    /// `text` in `tone`.
    pub fn new(text: impl Into<String>, tone: Tone) -> Self {
        Self {
            text: text.into(),
            tone,
        }
    }
}

/// One recipe step for the card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// 1-based.
    pub n: usize,
    /// The operation id (escaped).
    pub op: String,
    /// `key=value` arguments (escaped).
    pub args: Vec<String>,
    /// Whether the step is on.
    pub enabled: bool,
}

/// One detail row of a card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// One line of segments (cut with `…` to fit).
    Line(Vec<Seg>),
    /// The numbered steps (one row each, or one row for all when space runs
    /// short).
    Steps(Vec<Step>),
    /// `sample <s>` and `becomes <r>` (two rows, or one).
    Sample {
        /// The sample.
        sample: String,
        /// What it became (or why a step failed).
        result: Seg,
    },
    /// The shortened share string and its length.
    Share {
        /// The whole share string (escaped; shortened when drawn).
        text: String,
        /// Its length in characters.
        len: usize,
    },
    /// Wrapped body text (a note), at most [`NOTE_ROWS`] rows.
    Body(String),
    /// A sentence of HEXE's own, wrapped whole (a refusal's lines).
    Para(Seg),
}

/// One button on a card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Btn {
    /// What it does.
    pub which: CardButton,
    /// Its label (`Imported`, `Importing…` for a recipe in those states).
    pub label: String,
    /// Disabled buttons are skipped by the arrows; a press shows `why`.
    pub enabled: bool,
    /// Why it is disabled.
    pub why: Option<String>,
}

impl Btn {
    fn on(which: CardButton) -> Self {
        Self {
            which,
            label: which.label().to_owned(),
            enabled: true,
            why: None,
        }
    }

    fn off(which: CardButton, label: impl Into<String>, why: impl Into<String>) -> Self {
        Self {
            which,
            label: label.into(),
            enabled: false,
            why: Some(why.into()),
        }
    }
}

/// A card: `Kind  title` with a state word on the right, detail rows, a
/// button row and trailing rows (a muted reason, a result).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    /// The handoff's id.
    pub id: u64,
    /// Its kind (the kind word).
    pub kind: HandoffKind,
    /// Whether a decision of the user still resolves it.
    pub needs_me: bool,
    /// Whether it is waiting in the confirm queue (y / n act on it).
    pub pending: bool,
    /// The header after the kind word.
    pub title: Vec<Seg>,
    /// The state word, right-aligned.
    pub right: Seg,
    /// Detail rows, indented 2.
    pub rows: Vec<Row>,
    /// The buttons (may be empty: a denied send has none).
    pub buttons: Vec<Btn>,
    /// The default (filled) button, by index.
    pub default: Option<usize>,
    /// Rows after the buttons: a disabled button's reason, a result.
    pub after: Vec<Vec<Seg>>,
    /// The whole card is muted (a dismissed recipe).
    pub muted: bool,
    /// The digest of the request a pending Send/Check card shows
    /// (QA-2350): Approve/Run names it, so what was read is what is sent.
    pub digest: Option<String>,
}

impl Card {
    /// The index of the filled button for a requested one (`None`: the
    /// default), never a disabled one.
    pub fn filled(&self, requested: Option<usize>) -> Option<usize> {
        requested
            .filter(|i| self.buttons.get(*i).is_some_and(|b| b.enabled))
            .or(self.default)
            .filter(|i| self.buttons.get(*i).is_some())
    }

    /// The button `which`, if the card has it.
    pub fn button(&self, which: CardButton) -> Option<&Btn> {
        self.buttons.iter().find(|b| b.which == which)
    }

    /// The next enabled button from `from` in direction `step` (+1 / -1),
    /// wrapping; `from` itself when no other one is enabled.
    pub fn step_button(&self, from: Option<usize>, forward: bool) -> Option<usize> {
        let n = self.buttons.len();
        let start = self.filled(from)?;
        for k in 1..=n {
            let i = if forward {
                (start + k) % n
            } else {
                (start + n - k % n) % n
            };
            if self.buttons.get(i).is_some_and(|b| b.enabled) {
                return Some(i);
            }
        }
        Some(start)
    }
}

/// Clamps then escapes client text.
pub fn safe(s: &str, max: usize) -> String {
    escaped_text(&clamp(s, max))
}

/// The cards the window shows, topmost first: the oldest pending send or
/// check (always shown, even from an older exchange, §3.1), then the
/// latest handoff when it is another one and not itself pending (a
/// dismissed refusal has left the window). Returns the cards and how many more pending requests wait.
pub fn shown(snapshot: &ApprenticeSnapshot, extras: &Extras) -> (Vec<Card>, usize) {
    let handoffs = &snapshot.handoffs;
    let pending: Vec<&Handoff> = handoffs
        .iter()
        .map(|h| &**h)
        .filter(|h| h.state == HandoffState::Pending)
        .collect();
    let gone = |h: &Handoff| h.kind() == HandoffKind::Refusal && h.state == HandoffState::Dismissed;
    let mut out = Vec::new();
    if let Some(p) = pending.first() {
        out.push(card(p, snapshot, extras));
    }
    // The built-in model's latest exchange (AP6): its own handoffs, in the
    // order they were made, under the topmost pending request.
    if let Some(ex) = current_exchange(snapshot) {
        for id in ex.handoffs.iter() {
            let Some(h) = handoffs.iter().map(|h| &**h).find(|h| h.id == *id) else {
                continue;
            };
            if h.state == HandoffState::Pending || gone(h) || out.iter().any(|c| c.id == h.id) {
                continue;
            }
            out.push(card(h, snapshot, extras));
        }
        return (out, pending.len().saturating_sub(1));
    }
    let latest = handoffs.iter().rev().map(|h| &**h).find(|h| !gone(h));
    // A later pending request is counted (`+N more need you`), never drawn
    // as a second card (§3.1: up to one pending card in the window; QA-1690).
    if let Some(h) = latest.filter(|h| h.state != HandoffState::Pending) {
        if out.first().is_none_or(|c| c.id != h.id) {
            out.push(card(h, snapshot, extras));
        }
    }
    (out, pending.len().saturating_sub(1))
}

/// The built-in model's exchange the window shows (AP6), if the latest thing
/// the Apprentice did was that exchange: its last one, unless a handoff an
/// MCP client made (one carrying no exchange of the thread) is newer than it.
pub fn current_exchange(snapshot: &ApprenticeSnapshot) -> Option<&ExchangeView> {
    let ex = snapshot.thread.last()?;
    let started = ex
        .at
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    let newer_elsewhere = snapshot.handoffs.iter().any(|h| {
        h.asked.as_ref().and_then(|a| a.exchange).is_none() && h.created_unix_ms > started
    });
    (!newer_elsewhere).then_some(ex)
}

/// The state word shown for `h` (QA-2014): the handoff's own, except a
/// Task's, which reads `closed` once its thread is closed (the handoff
/// itself stays `started`: it records that the main agent started it).
pub fn state_label(h: &Handoff, snapshot: &ApprenticeSnapshot) -> &'static str {
    if let Payload::Task(t) = &h.payload {
        let closed = snapshot
            .threads
            .iter()
            .any(|th| th.closed && th.id.to_string() == t.thread);
        if closed && h.state == HandoffState::Started {
            return "closed";
        }
    }
    h.state.label()
}

/// The card for one handoff.
pub fn card(h: &Handoff, snapshot: &ApprenticeSnapshot, extras: &Extras) -> Card {
    let mut c = match &h.payload {
        Payload::Recipe(r) => recipe(h, r, extras),
        Payload::Cast(k) => cast(h, k, extras),
        Payload::Note { note_id } => note(h, snapshot.notes.iter().find(|n| n.id == *note_id)),
        Payload::Send(s) => send(h, s, snapshot, extras),
        Payload::Check(k) => check(h, k, snapshot, extras),
        Payload::Refusal(r) => refusal(h, r),
        Payload::Task(t) => task(h, t, state_label(h, snapshot)),
        Payload::Memory(m) => memory(h, m, snapshot),
    };
    c.needs_me = h.needs_me();
    c.pending = h.state == HandoffState::Pending;
    c
}

fn base(h: &Handoff, title: Vec<Seg>, right: Seg) -> Card {
    Card {
        id: h.id,
        kind: h.kind(),
        needs_me: false,
        pending: false,
        title,
        right,
        rows: Vec::new(),
        buttons: Vec::new(),
        default: None,
        after: Vec::new(),
        muted: false,
        digest: None,
    }
}

/// A pending card's request (QA-2350): the bounded rows, the digest, and
/// `[ View request ]` / `[ Show values ]` between Deny and Approve/Run.
/// Without the bytes (the queue no longer holds them) Approve cannot name a
/// digest and does nothing but say so.
fn request_part(
    h: &Handoff,
    c: &mut Card,
    snapshot: &ApprenticeSnapshot,
    extras: &Extras,
    go: CardButton,
) {
    let view = snapshot.pending.iter().find(|p| p.handoff == h.id);
    let mut buttons = vec![Btn::on(CardButton::Deny)];
    match view {
        Some(p) => {
            let reveal = extras.revealed.contains(&h.id);
            c.rows
                .extend(super::request_view::card_rows(&p.request, reveal));
            c.digest = Some(p.digest.clone());
            buttons.push(Btn::on(CardButton::ViewRequest));
            if super::request_view::has_secrets(&p.request) {
                let mut b = Btn::on(CardButton::Reveal);
                if reveal {
                    b.label = "Hide values".to_owned();
                }
                buttons.push(b);
            }
        }
        None => c.rows.push(Row::Line(vec![Seg::new(
            "request  not available here · nothing is sent without it",
            Tone::Muted,
        )])),
    }
    buttons.push(Btn::on(go));
    c.buttons = buttons;
    c.default = Some(0);
}

fn plural(n: usize, one: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {one}s")
    }
}

fn recipe(h: &Handoff, r: &RecipePayload, extras: &Extras) -> Card {
    // The name is the model's data (QA-1690): drawn as a quoted string so
    // bracketed text in it (`[ Import ]`) never reads as a control; a `"`
    // in it is escaped so it cannot close the quote early. The renderer
    // adds the quotes after fitting it.
    let name = safe(&r.name, MAX_TITLE).replace('"', "\\\"");
    let mut c = base(
        h,
        vec![Seg::new(name, Tone::Str)],
        Seg::new(plural(r.steps.len(), "step"), Tone::Muted),
    );
    let steps = r
        .steps
        .iter()
        .enumerate()
        .map(|(i, s)| Step {
            n: i + 1,
            op: safe(&s.op, MAX_TITLE),
            args: s
                .args
                .iter()
                .map(|a| safe(&format!("{}={}", a.key, a.value), MAX_TITLE))
                .collect(),
            enabled: s.enabled,
        })
        .collect();
    c.rows.push(Row::Steps(steps));
    let result = match &r.result {
        SampleResult::Ok { text, truncated } => {
            let mut t = safe(text, 1024);
            if *truncated {
                t.push('…');
            }
            Seg::new(t, Tone::Str)
        }
        SampleResult::Failed { step, reason, .. } => Seg::new(
            format!("step {step} failed: {}", safe(reason, 512)),
            Tone::Danger,
        ),
        // The sample task was cancelled or panicked (QA-1605): the card is
        // kept and says so; nothing is invented.
        SampleResult::NotRun { reason } => {
            Seg::new(format!("not run: {}", safe(reason, 512)), Tone::Muted)
        }
    };
    c.rows.push(Row::Sample {
        sample: safe(&r.sample, 1024),
        result,
    });
    c.rows.push(Row::Share {
        text: safe(&r.share, hexe_core::apprentice::handoff::MAX_SHARE),
        len: r.share.chars().count(),
    });
    let chain = extras.chains.get(&h.id);
    let transmuter = match chain {
        Some(Ok(_)) => Btn::on(CardButton::Transmuter),
        Some(Err(why)) => Btn::off(CardButton::Transmuter, CardButton::Transmuter.label(), why),
        None => Btn::off(
            CardButton::Transmuter,
            CardButton::Transmuter.label(),
            "Open in Transmuter is off: the steps were not read yet",
        ),
    };
    match h.state {
        HandoffState::New => {
            let import = if extras.importing == Some(h.id) {
                Btn::off(CardButton::Import, "Importing…", "The import is running")
            } else {
                Btn::on(CardButton::Import)
            };
            c.buttons = vec![import, Btn::on(CardButton::Copy), transmuter.clone()];
            c.default = Some(0);
        }
        HandoffState::Imported => {
            c.buttons = vec![
                Btn::off(CardButton::Import, "Imported", "Already imported"),
                Btn::on(CardButton::Copy),
                transmuter.clone(),
            ];
            c.default = Some(1);
            if let Some(f) = &r.imported_as {
                c.after.push(vec![Seg::new(
                    format!("imported as recipes/{}", safe(f, 256)),
                    Tone::Ok,
                )]);
            }
        }
        _ => {
            c.muted = true;
            c.right = Seg::new("dismissed", Tone::Muted);
            c.buttons = vec![Btn::on(CardButton::Copy)];
            c.default = Some(0);
        }
    }
    if !c.muted {
        if let Some(why) = transmuter.why.filter(|_| chain.is_some()) {
            c.after.push(vec![Seg::new(why, Tone::Muted)]);
        }
    }
    c
}

/// Why a Cast card cannot open in Quick Cast: no request to fire at.
pub const CAST_NO_SOURCE: &str =
    "Open as Quick Cast needs a request · focus a request editor first";

/// Under a `context` Cast card's first / last payloads: what they show.
pub const CAST_PREVIEW_NOTE: &str = "          before the point's own encoding (preview adds it)";

/// A proposed Cast (QC4): the name, what it sends and how, the first and
/// last payload HEXE computed, the model's rationale as data, and `[ Open
/// in Quick Cast ]` (the configurator, prefilled; nothing runs before its
/// own Run). Every field is the validated Cast's, escaped.
fn cast(h: &Handoff, k: &CastPayload, extras: &Extras) -> Card {
    let name = safe(&k.name, MAX_TITLE).replace('"', "\\\"");
    let requests =
        crate::tools::quick_cast::count_label(hexe_core::ritual::PayloadCount::Exact(k.requests));
    let mut c = base(
        h,
        vec![Seg::new(name, Tone::Str)],
        Seg::new(requests, Tone::Muted),
    );
    c.rows.push(Row::Line(vec![
        Seg::new("payloads  ", Tone::Muted),
        Seg::new(safe(&k.payloads, MAX_TITLE), Tone::Text),
    ]));
    let mut how = format!(
        "{} · encoding {}",
        safe(&k.insert, 32),
        safe(&k.encoding, 32)
    );
    if !k.encode.is_empty() {
        let chain: Vec<String> = k.encode.iter().map(|e| safe(e, 64)).collect();
        how.push_str(&format!(" · encode {}", chain.join(" → ")));
    }
    c.rows.push(Row::Line(vec![
        Seg::new("insert    ", Tone::Muted),
        Seg::new(how, Tone::Text),
    ]));
    let shown = |p: &Option<String>| {
        p.as_deref()
            .map_or_else(|| "?".to_owned(), |p| safe(p, 256))
    };
    c.rows.push(Row::Line(vec![
        Seg::new("first     ", Tone::Muted),
        Seg::new(shown(&k.first), Tone::Str),
        Seg::new("  last  ", Tone::Muted),
        Seg::new(shown(&k.last), Tone::Str),
    ]));
    // QA (QC4): HEXE computes first/last without a point (the card has
    // none), so they are the encode chain's output only; with `context`
    // the configurator's preview adds the point's own encoding (`%27` here
    // can read `%2527` there). Say which one this is.
    if k.encoding == "context" {
        c.rows
            .push(Row::Line(vec![Seg::new(CAST_PREVIEW_NOTE, Tone::Muted)]));
    }
    // The model's own words, labelled as such (data, never a control).
    if let Some(r) = &k.rationale {
        c.rows.push(Row::Line(vec![
            Seg::new("why       ", Tone::Muted),
            Seg::new(safe(r, 2048), Tone::Text),
        ]));
    }
    asked_by_row(h, &mut c);
    let thread = h
        .asked
        .as_ref()
        .and_then(|a| a.thread.as_ref())
        .map(|t| t.id.as_str());
    let kept = thread.is_some_and(|t| extras.cast_threads.iter().any(|k| k == t));
    let open = match extras.cast_focus {
        Some(why) if !kept => Btn::off(CardButton::OpenCast, CardButton::OpenCast.label(), why),
        _ => Btn::on(CardButton::OpenCast),
    };
    match h.state {
        HandoffState::New | HandoffState::Opened => {
            if h.state == HandoffState::Opened {
                c.right = Seg::new("opened", Tone::Muted);
            }
            c.buttons = vec![open.clone(), Btn::on(CardButton::Dismiss)];
            c.default = Some(0);
            c.rows.push(Row::Line(vec![Seg::new(
                "Nothing runs until you press Run in Quick Cast.",
                Tone::Muted,
            )]));
        }
        _ => {
            c.muted = true;
            c.right = Seg::new("dismissed", Tone::Muted);
            c.buttons = vec![open.clone()];
            c.default = Some(0);
        }
    }
    if let Some(why) = open.why.filter(|_| !c.muted) {
        c.after.push(vec![Seg::new(why, Tone::Muted)]);
    }
    c
}

fn note(h: &Handoff, note: Option<&AgentNote>) -> Card {
    let (title, node, body) = match note {
        Some(n) => (
            n.title
                .as_deref()
                .filter(|t| !t.trim().is_empty())
                .unwrap_or(&n.node)
                .to_owned(),
            n.node.clone(),
            n.body.clone(),
        ),
        None => (
            "note not found".to_owned(),
            String::new(),
            "The note behind this handoff is gone.".to_owned(),
        ),
    };
    let right = match h.state {
        HandoffState::Quarantined => Seg::new("quarantined", Tone::Warn),
        HandoffState::Accepted => Seg::new("accepted", Tone::Ok),
        _ => Seg::new("discarded", Tone::Struck),
    };
    let struck = note.is_some_and(|n| n.status == NoteStatus::Discarded);
    let title_tone = if struck { Tone::Struck } else { Tone::Bold };
    let mut c = base(
        h,
        vec![Seg::new(safe(&title, MAX_TITLE), title_tone)],
        right,
    );
    if !node.is_empty() {
        c.rows.push(Row::Line(vec![
            Seg::new("about  ", Tone::Muted),
            Seg::new(safe(&node, MAX_NODE), Tone::Text),
        ]));
    }
    c.rows.push(Row::Body(safe(&body, MAX_BODY)));
    if h.state == HandoffState::Quarantined {
        c.buttons = vec![
            Btn::on(CardButton::Accept),
            Btn::on(CardButton::Discard),
            Btn::on(CardButton::Delete),
        ];
        c.default = Some(0);
    } else {
        c.buttons = vec![Btn::on(CardButton::Delete)];
        c.default = Some(0);
    }
    c
}

/// The cage row (`cage    in scope`): the verdict HEXE recorded.
fn cage_row(cage: CageNote) -> Row {
    let verdict = match cage {
        CageNote::InScope => "in scope",
    };
    Row::Line(vec![
        Seg::new("cage    ", Tone::Muted),
        Seg::new(verdict, Tone::Text),
    ])
}

/// The state word and trailing row of a Send/Check, and whether it waits.
fn decision(h: &Handoff, done: Option<String>) -> (Seg, Vec<Vec<Seg>>) {
    match h.state {
        HandoffState::Pending => (Seg::new("needs you", Tone::Bold), Vec::new()),
        HandoffState::Approved => (
            Seg::new("approved", Tone::Text),
            vec![vec![Seg::new("approved · on its way", Tone::Muted)]],
        ),
        HandoffState::Sent | HandoffState::Ran => (
            Seg::new(h.state.label(), Tone::Ok),
            done.map(|d| vec![Seg::new(d, Tone::Ok)])
                .into_iter()
                .collect(),
        ),
        HandoffState::Denied(reason) => (
            Seg::new("denied", Tone::Muted),
            vec![vec![Seg::new(reason.label(), Tone::Muted)]],
        ),
        _ => (
            Seg::new("expired", Tone::Muted),
            vec![vec![Seg::new(
                "expired · the session ended before you answered · nothing was sent",
                Tone::Muted,
            )]],
        ),
    }
}

fn send(h: &Handoff, s: &SendPayload, snapshot: &ApprenticeSnapshot, extras: &Extras) -> Card {
    let done = s.result.map(|r| {
        let mut t = "sent".to_owned();
        if let Some(code) = r.status {
            t.push_str(&format!(" · {code}"));
        }
        if let Some(id) = r.history_id {
            t.push_str(&format!(" · #{id}"));
        }
        t
    });
    let (right, after) = decision(h, done);
    let mut c = base(
        h,
        vec![
            Seg::new(safe(&s.method, 32), Tone::Method),
            Seg::new(" ", Tone::Text),
            Seg::new(
                safe(&s.url, hexe_core::apprentice::handoff::MAX_URL),
                Tone::Text,
            ),
        ],
        right,
    );
    c.rows.push(cage_row(s.cage));
    c.rows.push(Row::Line(vec![
        Seg::new("source  ", Tone::Muted),
        Seg::new("none named", Tone::Text),
    ]));
    asked_by_row(h, &mut c);
    c.after = after;
    if h.state == HandoffState::Pending {
        request_part(h, &mut c, snapshot, extras, CardButton::Approve);
    }
    c
}

/// Longest params line a Check card shows (a persisted handoff is
/// untrusted input).
const MAX_PARAMS: usize = 400;

fn check(h: &Handoff, k: &CheckPayload, snapshot: &ApprenticeSnapshot, extras: &Extras) -> Card {
    let done = k.result.as_ref().map(|r| {
        format!(
            "ran · {} · {}",
            safe(&r.verdict, 64).replace('_', " "),
            plural(r.requests_sent, "request")
        )
    });
    let (right, after) = decision(h, done);
    let mut c = base(
        h,
        vec![Seg::new(
            format!(
                "{} at {} · #{}",
                safe(&k.check_id, MAX_TITLE),
                safe(&k.point, MAX_TITLE),
                k.request_id
            ),
            Tone::Bold,
        )],
        right,
    );
    c.rows.push(cage_row(k.cage));
    asked_by_row(h, &mut c);
    // SC5 §6 (QA-2645): the parameters are part of what is approved, so
    // they sit on the card before its buttons, as the Ran card shows them.
    if let Some(p) = k.params.as_deref().filter(|p| !p.is_empty()) {
        c.rows.push(Row::Line(vec![
            Seg::new("params  ", Tone::Muted),
            Seg::new(safe(p, MAX_PARAMS), Tone::Text),
        ]));
    }
    // QA-2402: a check that ran is a scan task; the card names it and
    // `[ Open task ]` shows it in the Scanner (Jobs › scans).
    if let Some(t) = k.result.as_ref().and_then(|r| r.task.as_ref()) {
        c.rows.push(Row::Line(vec![
            Seg::new("scan task  ", Tone::Muted),
            Seg::new(format!("#{}", t.number), Tone::Text),
            Seg::new(
                "  · its issues are in the Scanner's Issues list",
                Tone::Muted,
            ),
        ]));
        c.buttons = vec![Btn::on(CardButton::OpenTask)];
        c.default = Some(0);
    }
    c.after = after;
    if h.state == HandoffState::Pending {
        request_part(h, &mut c, snapshot, extras, CardButton::Run);
    }
    c
}

/// `asked by task #3 · map the cart API` / `asked by main` on a Send or
/// Check card the built-in driver's thread made (design note §16.6): with
/// several threads answering, the operator sees which one a parked send
/// came from before approving it (QA-1955). An MCP client's card has no
/// thread and gets no row.
fn asked_by_row(h: &Handoff, c: &mut Card) {
    if let Some(t) = h.asked.as_ref().and_then(|a| a.thread.as_ref()) {
        c.rows.push(Row::Line(vec![
            Seg::new("asked by  ", Tone::Muted),
            Seg::new(safe(&t.label(), MAX_TITLE), Tone::Text),
        ]));
    } else if h.asked.as_ref().is_some_and(|a| a.step.is_some()) {
        c.rows.push(Row::Line(vec![
            Seg::new("asked by  ", Tone::Muted),
            Seg::new("the Tier 3 worker", Tone::Text),
        ]));
    }
}

/// A task the main agent started (AP6 §16): which tab, what it works on.
/// Nothing to decide: Dismiss only.
fn task(h: &Handoff, t: &hexe_core::apprentice::handoff::TaskPayload, state: &str) -> Card {
    let n = t.thread.strip_prefix("task-").unwrap_or(&t.thread);
    let mut c = base(
        h,
        vec![
            Seg::new(format!("#{} ", safe(n, 8)), Tone::Muted),
            Seg::new(safe(&t.title, MAX_TITLE), Tone::Bold),
        ],
        Seg::new(state, Tone::Muted),
    );
    c.rows.push(Row::Line(vec![
        Seg::new("brief  ", Tone::Muted),
        Seg::new(safe(&t.prompt, MAX_BODY), Tone::Text),
    ]));
    c.rows.push(Row::Line(vec![Seg::new(
        "Started by the main agent. It runs at the same tier; its sends wait here like any other.",
        Tone::Muted,
    )]));
    if h.state == HandoffState::Started {
        c.buttons = vec![Btn::on(CardButton::Dismiss)];
        c.default = Some(0);
    }
    c
}

/// Changed lines a Memory proposal card shows (the rest: `… N more lines`,
/// and `[ View whole ]` opens the whole text in the lens memory view).
pub const DIFF_ROWS: usize = 6;

/// `version 3 (abc123def456)`, `current (abc123def456)`, `version
/// (abc123def456)`: the one spelling of a memory version (UX 10).
pub fn version_name(seq: Option<u32>, current: bool, hash: &str) -> String {
    let hash = safe(hash, 16);
    match (seq, current) {
        (_, true) => format!("current ({hash})"),
        (Some(n), false) => format!("version {n} ({hash})"),
        (None, false) => format!("version ({hash})"),
    }
}

/// The diff rows of a proposal: `+ line` / `− line`, escaped (control,
/// bidi and zero-width characters visible), at most `rows`, then an honest
/// `… N more lines`.
pub fn diff_rows(p: &hexe_core::apprentice::memory::DiffPreview, rows: usize) -> Vec<Row> {
    let mut out = Vec::new();
    for l in p.lines.iter().take(rows) {
        let mut text = safe(
            &l.text,
            hexe_core::apprentice::memory::MAX_PREVIEW_LINE_BYTES,
        );
        if l.cut {
            text.push('…');
        }
        let (mark, tone) = if l.added {
            ("+ ", Tone::Ok)
        } else {
            ("− ", Tone::Danger)
        };
        out.push(Row::Line(vec![Seg::new(mark, tone), Seg::new(text, tone)]));
    }
    let more = p.lines.len().saturating_sub(rows) + p.more;
    if more > 0 {
        out.push(Row::Line(vec![Seg::new(
            format!("… {more} more {}", if more == 1 { "line" } else { "lines" }),
            Tone::Muted,
        )]));
    }
    out
}

/// A memory write (AP6 §14.5): name, size, version, a line-diff summary.
/// In `on` mode the write happened (no button applies anything; the memory
/// view reverts); a `review` proposal shows what Accept writes (the changed
/// lines, bounded and escaped; `[ View whole ]` opens all of it) and waits
/// for Accept / Discard (QA-1956).
fn memory(
    h: &Handoff,
    m: &hexe_core::apprentice::handoff::MemoryPayload,
    snapshot: &ApprenticeSnapshot,
) -> Card {
    let right = match h.state {
        HandoffState::Proposed => Seg::new("proposed", Tone::Warn),
        HandoffState::Accepted => Seg::new("accepted", Tone::Ok),
        HandoffState::Discarded => Seg::new("discarded", Tone::Struck),
        HandoffState::Expired => Seg::new("expired", Tone::Muted),
        _ if m.deleted => Seg::new("deleted", Tone::Muted),
        _ => Seg::new("written", Tone::Muted),
    };
    let mut c = base(
        h,
        vec![Seg::new(safe(&m.file, MAX_TITLE), Tone::Bold)],
        right,
    );
    let size = match (m.bytes_before, m.deleted) {
        (_, true) => "deleted · its last version is kept".to_owned(),
        (None, false) => format!("new · {} B", m.bytes_after),
        (Some(b), false) => format!("{b} B → {} B", m.bytes_after),
    };
    c.rows.push(Row::Line(vec![
        Seg::new("size  ", Tone::Muted),
        Seg::new(size, Tone::Text),
    ]));
    let mut lines = vec![
        Seg::new("lines  ", Tone::Muted),
        Seg::new(format!("+{} −{}", m.added, m.removed), Tone::Text),
    ];
    if !m.version.is_empty() {
        lines.push(Seg::new(
            format!("  · {}", version_name(None, false, &m.version)),
            Tone::Muted,
        ));
    }
    // AP6 §15.6: a background write says so in words, short enough that
    // the 68-cell window keeps it whole (QA-2172: `by observer`, like
    // `by main`).
    lines.push(Seg::new(
        format!("  · by {}", safe(&m.writer, 16)),
        Tone::Muted,
    ));
    c.rows.push(Row::Line(lines));
    match h.state {
        HandoffState::Proposed => {
            let open = snapshot.memory.proposals.iter().find(|p| p.id == h.id);
            match open {
                Some(p) => c.rows.extend(diff_rows(&p.preview, DIFF_ROWS)),
                None => c.rows.push(Row::Line(vec![Seg::new(
                    "The proposed text is no longer open · nothing was written.",
                    Tone::Muted,
                )])),
            }
            c.rows.push(Row::Line(vec![Seg::new(
                "The file changes only if you accept.",
                Tone::Muted,
            )]));
            let view = if open.is_some() {
                Btn::on(CardButton::View)
            } else {
                Btn::off(
                    CardButton::View,
                    "View whole",
                    "The proposal is no longer open",
                )
            };
            let accept = if open.is_some() {
                Btn::on(CardButton::Accept)
            } else {
                Btn::off(
                    CardButton::Accept,
                    "Accept",
                    "The proposal is no longer open",
                )
            };
            c.buttons = vec![Btn::on(CardButton::Discard), view, accept];
            c.default = Some(0);
        }
        HandoffState::Written => {
            c.rows.push(Row::Line(vec![Seg::new(
                "Review, revert or delete it in the lens memory view.",
                Tone::Muted,
            )]));
            c.buttons = vec![Btn::on(CardButton::Dismiss)];
            c.default = Some(0);
        }
        _ => {}
    }
    c
}

fn refusal(h: &Handoff, r: &RefusalPayload) -> Card {
    let mut title = vec![Seg::new(safe(&r.tool, MAX_TITLE), Tone::Bold)];
    if r.repeat > 1 {
        title.push(Seg::new(format!(" ×{}", r.repeat), Tone::Muted));
    }
    let mut c = base(h, title, Seg::new("refused", Tone::Danger));
    c.rows
        .push(Row::Para(Seg::new(safe(&r.what, 512), Tone::Text)));
    if let Some(why) = &r.why {
        c.rows
            .push(Row::Para(Seg::new(safe(why, 512), Tone::Muted)));
    }
    if let Some(instead) = &r.instead {
        c.rows
            .push(Row::Para(Seg::new(safe(instead, 512), Tone::Muted)));
    }
    let said = [Some(&r.what), r.why.as_ref(), r.instead.as_ref()]
        .into_iter()
        .flatten()
        .any(|t| t.contains("Nothing was"));
    if !said {
        c.rows.push(Row::Line(vec![Seg::new(
            "Nothing was changed.",
            Tone::Muted,
        )]));
    }
    if h.asked.as_ref().is_some_and(|a| a.step.is_some()) {
        asked_by_row(h, &mut c);
    }
    if h.state == HandoffState::Refused {
        c.buttons = vec![Btn::on(CardButton::Dismiss)];
        c.default = Some(0);
    }
    c
}
