//! Signals: what the user planted (canaries and Oracle payloads, both
//! "tokens" here) and what came back, joined into one read model
//! (`docs/ux/signals.md`).
//!
//! Pure functions over data the engine gathered: the canaries and their
//! traffic hits, the sightings of HEXE's browser, the payload records, the
//! Oracle interactions and the links from [`crate::oast::planted`]. Nothing
//! here reads a store, sends anything or files a finding.
//!
//! # Decisions
//!
//! - **A card is a burst**, not a hit: interactions of one payload that follow
//!   each other within [`BURST_GAP`] are one event (a resolver's lookups and
//!   the request after them). A canary has one card, however many responses
//!   echo it.
//! - A canary in a **request** is planted; in a **response** or the DOM it
//!   came back.
//! - Scanner payloads are left out ([`is_scan_note`]): their hits belong to
//!   their scan.
//! - Ritual payloads that wait fold into one row per attack.
//! - A payload asked for by id ([`Sources::asked`]) has its card whatever its
//!   note says.
//! - **A callback names a request only when no other can be behind it**
//!   ([`Card::cause_of`]). An earlier request can always call back late (a
//!   queue, a page rendered again), so every request sent before HEXE had the
//!   callback stays possible, whatever the clocks say; two of them are "not
//!   sure", listed with the likeliest first ([`Card::candidates`]).
//! - A request on its way, one without a history row, a tool that was given
//!   the payload and HEXE's own load of it are possible too
//!   ([`Card::unlinked`]). What HEXE cannot know of (a payload pasted into
//!   another program) the view says in words.
//! - The Oracle server's clock only orders the candidates; no single callback
//!   is trusted to correct it ([`Clocks`]).

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::IpAddr;
use std::ops::{Range, RangeInclusive};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::canary::pairing::{self_triggered, short_id};
use crate::canary::sightings::Sighting;
use crate::canary::{Canary, CanaryHit, CanaryId};
use crate::findings::Side;
use crate::history::{HistoryId, ToolSource};
use crate::oast::planted::{redact_path, PlantedTotals, Planting, Unlinked};
use crate::oast::store::{one_line, InteractionSummary, OastSeq, PayloadSummary};
use crate::oast::{InteractionKind, PayloadId};

/// Interactions of one payload this close together are one card.
pub const BURST_GAP: Duration = Duration::from_secs(10);
/// Most returns kept on one card (the first and the newest; the rest are
/// counted).
pub const MAX_RETURNS: usize = 256;
/// Most requests kept on one canary's card (the newest).
pub const MAX_PLANTS: usize = 1_000;
/// How far a clock is trusted to be right while the data shows no larger
/// error.
pub const CLOCK_SLACK: Duration = Duration::from_secs(5);
/// How far apart two hits may have been received for one to say something
/// about the server's clock at the other.
const CLOCK_NEAR: Duration = Duration::from_secs(60 * 60);
/// How long before a return the likely request was sent at most.
pub const LIKELY_WITHIN: Duration = Duration::from_secs(60);
/// How long before it every other possible request was sent at least.
pub const OTHERS_BEFORE: Duration = Duration::from_secs(10 * 60);
/// A server time this close to the time of receipt is HEXE's own stand-in for
/// a missing one in rows stored before [`InteractionSummary::no_server_time`]
/// was: it says no more than "before we got it".
const NO_SERVER_TIME: Duration = Duration::from_millis(50);
/// Most cards of hits.
pub const MAX_CARDS: usize = 1_000;
/// Most waiting rows.
pub const MAX_WAITING: usize = 500;
/// Longest token name (chars).
const MAX_NAME_CHARS: usize = 60;

/// Something the user planted.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Token {
    /// An Oracle payload.
    Payload(PayloadId),
    /// A canary.
    Canary(CanaryId),
}

/// A card's stable identity: it stays when the burst grows.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CardKey {
    /// The token.
    pub token: Token,
    /// The burst's first interaction (0 for a canary and a waiting token).
    pub first: i64,
}

impl CardKey {
    /// The key of a waiting token, and of a canary's one card.
    pub fn of(token: Token) -> Self {
        Self { token, first: 0 }
    }
}

/// A request that carried the token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plant {
    /// The history row (it may be gone).
    pub entry: HistoryId,
    /// The tool that sent it.
    pub source: ToolSource,
    /// Method (target text, one line).
    pub method: String,
    /// `host[:port]` (target text, one line).
    pub host: String,
    /// Path without query values (target text, one line).
    pub path: String,
    /// When it was sent, if known.
    pub at: Option<SystemTime>,
    /// Where the token stands in the raw request.
    pub span: Range<usize>,
    /// The upstream proxy or the target refused it (407): it may not have
    /// reached the target, and is named for no return by itself.
    pub refused: bool,
}

/// How a token came back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Via {
    /// Something contacted the Oracle server.
    Callback {
        /// The stored interaction.
        seq: OastSeq,
        /// Protocol.
        kind: InteractionKind,
        /// Who called (often a resolver, not the target).
        from: IpAddr,
        /// One line (server-controlled text, sanitised).
        detail: String,
        /// HEXE's own load called it, not the target.
        own: bool,
    },
    /// A response in the traffic carried the canary.
    Traffic {
        /// The exchange, as a request that can be shown.
        exchange: Plant,
        /// The match form (`base64`).
        form: String,
        /// The form's index in the canary.
        form_index: usize,
        /// Where it stands in the raw response.
        span: Range<usize>,
    },
    /// The canary reached a DOM sink in HEXE's browser.
    Dom {
        /// The sighting's number.
        n: u64,
        /// The sink (`innerHTML`).
        sink: &'static str,
        /// The history row of the page, if known.
        page: Option<HistoryId>,
    },
}

/// One return of a token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Return {
    /// How.
    pub via: Via,
    /// When it happened, as well as is known (local clock).
    pub at: Option<SystemTime>,
    /// When HEXE had it, by the clock that dates the requests (callbacks
    /// only): it happened before that, how long before is not certain.
    pub received: Option<SystemTime>,
}

impl Return {
    /// The exchange that held the token when it came back: the response with
    /// the echo, or the page.
    fn exchange(&self) -> Option<HistoryId> {
        match &self.via {
            Via::Callback { .. } => None,
            Via::Traffic { exchange, .. } => Some(exchange.entry),
            Via::Dom { page, .. } => *page,
        }
    }

    /// The last moment a request behind it can have been sent, by HEXE's
    /// clock, which may have been set a little in between.
    fn until(&self) -> Option<SystemTime> {
        self.received.or(self.at).map(|t| later(t, CLOCK_SLACK))
    }

    /// Whether `plant` can be behind it, with every doubt about the clocks.
    fn may_follow(&self, plant: &Plant) -> bool {
        self.exchange() == Some(plant.entry)
            || match (self.until(), plant.at) {
                (Some(until), Some(sent)) => sent <= until,
                _ => true,
            }
    }

    /// Whether `plant` was sent before it, as far as the data shows.
    fn follows(&self, plant: &Plant) -> bool {
        let Some(sent) = plant.at else {
            return self.after_row(plant);
        };
        match (self.at, self.received) {
            (Some(at), Some(got)) => sent <= got && sent <= later(at, CLOCK_SLACK),
            (Some(at), None) => sent <= at || self.exchange() == Some(plant.entry),
            (None, _) => self.after_row(plant),
        }
    }

    /// Without times the order of the history rows is all there is.
    fn after_row(&self, plant: &Plant) -> bool {
        self.exchange().is_some_and(|e| plant.entry.0 <= e.0)
    }
}

/// Which request a return is put down to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    /// `Card::plants[i]`.
    Request(usize),
    /// `Card::plants[i]` stands out ([`Card::cause_of`]), but others can be
    /// behind it: never to be shown or filed as certain.
    Probably(usize),
    /// More than one request can be behind it, or one HEXE has no row of.
    Unsure,
    /// No request before the return is recorded.
    Unknown,
}

/// How often a card's token came back, per path.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    /// DNS lookups.
    pub dns: usize,
    /// HTTP requests.
    pub http: usize,
    /// SMTP sessions.
    pub smtp: usize,
    /// Responses in the traffic.
    pub traffic: usize,
    /// DOM sightings.
    pub dom: usize,
}

impl Counts {
    /// All of them.
    pub fn total(&self) -> usize {
        self.dns + self.http + self.smtp + self.traffic + self.dom
    }

    fn add(&mut self, via: &Via) {
        *match via {
            Via::Callback { kind, .. } => match kind {
                InteractionKind::Dns => &mut self.dns,
                InteractionKind::Http => &mut self.http,
                InteractionKind::Smtp => &mut self.smtp,
            },
            Via::Traffic { .. } => &mut self.traffic,
            Via::Dom { .. } => &mut self.dom,
        } += 1;
    }
}

/// A token with what is known about it: a burst of hits, or one that waits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    /// Identity.
    pub key: CardKey,
    /// The user's name for it (note, custom data or label), else a short id.
    pub name: String,
    /// What copying the token again gives (`<custom>.<id>.<server>`, or the
    /// canary's token).
    pub text: String,
    /// The user's note on a payload (empty: none).
    pub note: String,
    /// The canary's definition (`None` for a payload).
    pub canary: Option<Box<Canary>>,
    /// When the token was made, if known.
    pub created: Option<SystemTime>,
    /// False for a canary switched off.
    pub active: bool,
    /// The requests that carried it, oldest first.
    pub plants: Vec<Plant>,
    /// When it may have been sent in a request that is not in `plants`: one
    /// still on its way, one that left no history row, a tool that was given
    /// it, HEXE's own load, any before links were recorded, or a canary's
    /// oldest requests, which are not kept.
    pub unlinked: Vec<RangeInclusive<SystemTime>>,
    /// What came back, oldest first (at most [`MAX_RETURNS`]).
    pub returns: Vec<Return>,
    /// Every return read, kept or not.
    pub counts: Counts,
    /// Returns that are not in `returns`: cut here, or not read.
    pub cut: usize,
}

impl Card {
    /// When it last came back.
    pub fn latest(&self) -> Option<SystemTime> {
        self.returns.iter().filter_map(|r| r.at).max()
    }

    /// The request return `i` is put down to. One is named only when no
    /// other that HEXE knows of can be behind it, and never one that was sent
    /// after the return. Of several, one may be the likely one: the request
    /// whose own answer echoed the canary, or one sent at most
    /// [`LIKELY_WITHIN`] before the return while each other one was sent at
    /// least [`OTHERS_BEFORE`] before it. One that was refused
    /// ([`Plant::refused`]) is never named, and a doubt about the others.
    pub fn cause_of(&self, i: usize) -> Cause {
        let Some(ret) = self.returns.get(i) else {
            return Cause::Unknown;
        };
        if let Via::Callback { own, .. } = &ret.via {
            // HEXE itself is behind it, or nothing dates it.
            if *own || ret.at.is_none() || ret.received.is_none() {
                return Cause::Unknown;
            }
        }
        if self.may_be_unlinked(i) {
            return Cause::Unsure;
        }
        let possible: Vec<usize> = (0..self.plants.len())
            .filter(|n| ret.may_follow(&self.plants[*n]))
            .collect();
        match possible.as_slice() {
            [] => Cause::Unknown,
            // The only one, unless it seems to be later than the return.
            [n] if ret.follows(&self.plants[*n]) && !self.plants[*n].refused => Cause::Request(*n),
            _ => self
                .stands_out(ret, &possible)
                .map_or(Cause::Unsure, Cause::Probably),
        }
    }

    /// The one of the `possible` requests that is clearly the likeliest.
    fn stands_out(&self, ret: &Return, possible: &[usize]) -> Option<usize> {
        let own = |n: &&usize| ret.exchange() == Some(self.plants[**n].entry);
        if let Some(n) = possible.iter().find(own) {
            return (!self.plants[*n].refused).then_some(*n);
        }
        let at = ret.at?;
        // Without a server time only the fetch is dated, not the call.
        if ret.received.is_some_and(|got| got <= at) {
            return None;
        }
        // How long before the return each was sent; none may be undated or
        // later.
        let mut before = Vec::with_capacity(possible.len());
        for n in possible {
            before.push((at.duration_since(self.plants[*n].at?).ok()?, *n));
        }
        before.sort_unstable();
        let (first, n) = *before.first()?;
        let clear = before.get(1).is_none_or(|(d, _)| *d >= OTHERS_BEFORE);
        (first <= LIKELY_WITHIN && clear && !self.plants[n].refused).then_some(n)
    }

    /// The requests that can be behind return `i`, as places in `plants`,
    /// the likeliest first: the one it echoes, the last one before it seems
    /// to have happened, then those before that; at the end those sent since,
    /// which only a wrong clock or a slow answer makes possible.
    pub fn candidates(&self, i: usize) -> Vec<usize> {
        let Some(ret) = self.returns.get(i) else {
            return Vec::new();
        };
        let mut out: Vec<usize> = (0..self.plants.len())
            .filter(|n| self.can_be_behind(i, &self.plants[*n]))
            .collect();
        out.sort_by_key(|n| {
            let p = &self.plants[*n];
            let (group, apart) = match (ret.at, p.at) {
                _ if ret.exchange() == Some(p.entry) => (0, Duration::ZERO),
                (Some(at), Some(sent)) => match at.duration_since(sent) {
                    Ok(before) => (1, before),
                    Err(e) => (2, e.duration()),
                },
                _ => (3, Duration::ZERO),
            };
            (group, apart, Reverse(*n))
        });
        out
    }

    /// Whether a request that is not in `plants` can be behind return `i`.
    pub fn may_be_unlinked(&self, i: usize) -> bool {
        let Some(ret) = self.returns.get(i) else {
            return false;
        };
        let until = ret.until();
        let possible = |t: SystemTime| until.is_none_or(|until| t <= until);
        self.unlinked.iter().any(|sent| possible(*sent.start()))
    }

    /// The request [`Self::cause_of`] names, if it names one for certain.
    pub fn plant_of(&self, i: usize) -> Option<usize> {
        match self.cause_of(i) {
            Cause::Request(at) => Some(at),
            Cause::Probably(_) | Cause::Unsure | Cause::Unknown => None,
        }
    }

    /// The request to show for return `i`: the one named, else the likely
    /// one. [`Self::cause_of`] says which of the two it is.
    pub fn likely_of(&self, i: usize) -> Option<usize> {
        match self.cause_of(i) {
            Cause::Request(at) | Cause::Probably(at) => Some(at),
            Cause::Unsure | Cause::Unknown => None,
        }
    }

    /// Whether `plant` can be behind return `i`: false when it was certainly
    /// sent later.
    pub fn can_be_behind(&self, i: usize, plant: &Plant) -> bool {
        let Some(ret) = self.returns.get(i) else {
            return false;
        };
        match (ret.received.or(ret.at), plant.at) {
            (Some(back), Some(sent)) => sent <= back,
            _ => true,
        }
    }

    /// Every callback on the card was HEXE's own load (and nothing else came
    /// back).
    pub fn only_own(&self) -> bool {
        !self.returns.is_empty()
            && self
                .returns
                .iter()
                .all(|r| matches!(r.via, Via::Callback { own: true, .. }))
    }
}

/// The payloads of one Ritual attack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attack {
    /// `Ritual #2`.
    pub name: String,
    /// Payloads made for it.
    pub total: usize,
    /// Those that came back.
    pub hit: usize,
    /// When the newest was made.
    pub newest: SystemTime,
}

/// Everything the Signals view shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// Tokens that came back, newest first.
    pub hits: Vec<Card>,
    /// Tokens that have not, newest first.
    pub waiting: Vec<Card>,
    /// Ritual attacks with waiting payloads, newest first.
    pub attacks: Vec<Attack>,
    /// Cards, waiting tokens and callbacks left out by a cap.
    pub hidden: usize,
    /// How complete the links to requests are.
    pub links: PlantedTotals,
}

/// What [`build`] joins.
#[derive(Debug, Clone, Default)]
pub struct Sources {
    /// The user's canaries (not a scan's).
    pub canaries: Vec<Canary>,
    /// Their matches in the traffic.
    pub canary_hits: Vec<CanaryHit>,
    /// Those of the rows in `canary_hits` whose request was refused
    /// ([`Plant::refused`]).
    pub refused: HashSet<HistoryId>,
    /// Their sightings in HEXE's browser.
    pub sightings: Vec<Sighting>,
    /// The payload records.
    pub payloads: Vec<PayloadSummary>,
    /// Payloads recorded but not in `payloads`.
    pub payloads_hidden: usize,
    /// The interactions, in any order.
    pub interactions: Vec<InteractionSummary>,
    /// Interactions stored but not in `interactions`.
    pub interactions_hidden: usize,
    /// Per payload, how many of those are its own and after which of the
    /// read ones they stand.
    pub unread: HashMap<PayloadId, (OastSeq, usize)>,
    /// A payload the caller asked for: it has its own card even when a scan
    /// or a Ritual attack made it.
    pub asked: Option<PayloadId>,
    /// Which requests carried which payload, oldest first.
    pub plantings: HashMap<PayloadId, Vec<Planting>>,
    /// Requests that carried one and are not in `plantings` yet.
    pub unlinked: Unlinked,
    /// How complete `plantings` is.
    pub links: PlantedTotals,
}

/// Whether `note` is one the Scanner gives its own payloads.
pub fn is_scan_note(note: &str) -> bool {
    note.starts_with("Scan ") && note.contains(" · payload ")
}

/// The attack in a Ritual payload's note (`Ritual #2 · request 37`, the
/// format of [`crate::ritual::oracle::request_note`]).
fn attack_of(note: &str) -> Option<&str> {
    let (attack, request) = note.rsplit_once(" · request ")?;
    (attack.starts_with("Ritual") && request.bytes().all(|b| b.is_ascii_digit())).then_some(attack)
}

/// Joins `sources` into what the view shows.
pub fn build(mut sources: Sources) -> Snapshot {
    let mut out = Snapshot {
        links: sources.links,
        hidden: sources
            .payloads_hidden
            .saturating_add(sources.interactions_hidden),
        ..Snapshot::default()
    };
    let canaries = std::mem::take(&mut sources.canaries);
    let canary_hits = std::mem::take(&mut sources.canary_hits);
    let sightings = std::mem::take(&mut sources.sightings);
    let refused = std::mem::take(&mut sources.refused);
    let asked = sources.asked.clone().map(Token::Payload);
    payload_cards(sources, &mut out);
    canary_cards(canaries, (canary_hits, &refused), sightings, &mut out);
    // Newest first; a hit whose time is unknown (found by a sweep of an
    // older session's rows) sorts below the dated ones.
    out.hits.sort_by_key(|c| Reverse(c.latest()));
    out.waiting.sort_by_key(|c| Reverse(c.created));
    out.attacks.sort_by_key(|a| Reverse(a.newest));
    for (rows, max) in [(&mut out.hits, MAX_CARDS), (&mut out.waiting, MAX_WAITING)] {
        out.hidden = out.hidden.saturating_add(rows.len().saturating_sub(max));
        // The one that was asked for stays, whatever its age.
        let cut = rows.get(max..).unwrap_or_default();
        let saved = cut
            .iter()
            .position(|c| Some(&c.key.token) == asked.as_ref());
        let saved = saved.map(|i| rows.remove(max + i));
        rows.truncate(max - usize::from(saved.is_some()));
        rows.extend(saved);
    }
    out
}

fn payload_cards(sources: Sources, out: &mut Snapshot) {
    let Sources {
        payloads,
        interactions,
        plantings,
        unlinked,
        unread,
        asked,
        links: totals,
        ..
    } = sources;
    // A payload older than the links may have been sent before them.
    let before_links = |created: Option<SystemTime>| {
        let (made, since) = (created?, totals.since?);
        (made < since).then_some(made..=since)
    };
    let payloads = payloads.as_slice();
    let asked = |id: &PayloadId| asked.as_ref() == Some(id);
    let clocks = Clocks::of(&interactions);
    let known: HashMap<&PayloadId, &PayloadSummary> = payloads
        .iter()
        .map(|p| (p.record.payload.id(), p))
        .collect();
    let note = |id: &PayloadId| {
        known
            .get(id)
            .and_then(|p| p.record.note.as_deref())
            .unwrap_or_default()
    };
    let mut by_payload: BTreeMap<PayloadId, Vec<InteractionSummary>> = BTreeMap::new();
    for i in interactions {
        if asked(&i.payload_id) || !is_scan_note(note(&i.payload_id)) {
            by_payload.entry(i.payload_id.clone()).or_default().push(i);
        }
    }
    let mut hit: HashSet<PayloadId> = HashSet::new();
    for (id, mut rows) in by_payload {
        rows.sort_by_key(|i| i.seq);
        let record = known.get(&id).map(|p| &p.record);
        let server = record
            .and_then(|r| r.payload.server())
            .map(|s| s.address.as_str());
        let links = plantings.get(&id).map(Vec::as_slice).unwrap_or_default();
        let own: Vec<SystemTime> = links
            .iter()
            .filter(|p| to_oracle(p, server))
            .map(|p| p.at)
            .collect();
        // One that was refused may not have called anything.
        let loads: Vec<SystemTime> = links
            .iter()
            .filter(|p| to_oracle(p, server) && !p.refused)
            .map(|p| p.at)
            .collect();
        let plants: Vec<Plant> = links
            .iter()
            .filter(|p| !to_oracle(p, server))
            .map(plant)
            .collect();
        let custom = record
            .and_then(|r| r.payload.custom_data())
            .map(str::to_owned)
            .or_else(|| rows.iter().find_map(|i| i.custom_data.clone()));
        let name = payload_name(note(&id), custom.as_deref(), &id);
        let text = record.map_or_else(
            || payload_text(&id, custom.as_deref(), &rows),
            |r| r.payload.to_string(),
        );
        let user_note = user_note(note(&id));
        // The burst the unread rows follow on.
        let (after, missing) = unread.get(&id).map_or((0, 0), |(seq, n)| (seq.0, *n));
        let bursts = bursts(rows, (missing > 0).then_some(after));
        let gap = bursts
            .iter()
            .rposition(|b| b.first().is_some_and(|i| i.seq.0 <= after))
            .unwrap_or(0);
        for (n, burst) in bursts.into_iter().enumerate() {
            let first = burst.first().map_or(0, |i| i.seq.0);
            let returns = burst
                .into_iter()
                .map(|i| {
                    let at = clocks.when(&i);
                    Return {
                        at: Some(at),
                        received: Some(i.received_at),
                        via: Via::Callback {
                            own: self_triggered(at, &loads),
                            seq: i.seq,
                            kind: i.kind,
                            from: i.client_ip,
                            detail: i.detail,
                        },
                    }
                })
                .collect();
            let mut made = card(
                CardKey {
                    token: Token::Payload(id.clone()),
                    first,
                },
                Named {
                    name: name.clone(),
                    text: text.clone(),
                    note: user_note.clone(),
                },
                record.map(|r| r.created),
                plants.clone(),
                returns,
            );
            made.unlinked = unlinked.of(&id);
            // HEXE's own load may be behind a call it is not named for.
            made.unlinked.extend(own.iter().map(|t| *t..=*t));
            made.unlinked
                .extend(before_links(record.map(|r| r.created)));
            out.hidden = out.hidden.saturating_add(made.cut);
            if n == gap {
                // Counted as hidden by the reader already.
                made.cut = made.cut.saturating_add(missing);
            }
            out.hits.push(made);
        }
        hit.insert(id);
    }
    let mut attacks: BTreeMap<String, Attack> = BTreeMap::new();
    for p in payloads {
        let id = p.record.payload.id();
        let note = p.record.note.as_deref().unwrap_or_default();
        if is_scan_note(note) && !asked(id) {
            continue;
        }
        // Counted by the store too: its interactions may be past the page.
        let came_back = p.hits > 0 || hit.contains(id);
        let attack = attack_of(note);
        if let Some(attack) = attack {
            let a = attacks.entry(attack.to_owned()).or_insert_with(|| Attack {
                name: one_line(attack, MAX_NAME_CHARS),
                total: 0,
                hit: 0,
                newest: p.record.created,
            });
            a.total += 1;
            a.hit += usize::from(came_back);
            a.newest = a.newest.max(p.record.created);
        }
        if !came_back && (attack.is_none() || asked(id)) {
            let server = p.record.payload.server().map(|s| s.address.as_str());
            let plants = plantings
                .get(id)
                .into_iter()
                .flatten()
                .filter(|p| !to_oracle(p, server))
                .map(plant)
                .collect();
            let mut made = card(
                CardKey::of(Token::Payload(id.clone())),
                Named {
                    name: payload_name(note, p.record.payload.custom_data(), id),
                    text: p.record.payload.to_string(),
                    note: user_note(note),
                },
                Some(p.record.created),
                plants,
                Vec::new(),
            );
            made.unlinked = unlinked.of(id);
            out.waiting.push(made);
        }
    }
    out.attacks
        .extend(attacks.into_values().filter(|a| a.hit < a.total));
}

fn canary_cards(
    canaries: Vec<Canary>,
    (hits, refused): (Vec<CanaryHit>, &HashSet<HistoryId>),
    sightings: Vec<Sighting>,
    out: &mut Snapshot,
) {
    let mut hits_of: HashMap<CanaryId, Vec<CanaryHit>> = HashMap::new();
    for h in hits {
        hits_of.entry(h.canary.clone()).or_default().push(h);
    }
    let mut seen_of: HashMap<CanaryId, Vec<Sighting>> = HashMap::new();
    for s in sightings {
        seen_of.entry(s.canary.clone()).or_default().push(s);
    }
    for c in canaries {
        let mut rows = hits_of.remove(&c.id).unwrap_or_default();
        rows.sort_by_key(|h| (h.txn.0, h.byte_range.start));
        let mut plants: Vec<Plant> = Vec::new();
        let mut returns: Vec<Return> = Vec::new();
        for h in rows {
            let span = range(&h.byte_range);
            let exchange = Plant {
                entry: HistoryId(h.txn.0),
                source: h.source,
                method: one_line(&h.exchange.method, 16),
                host: one_line(&h.exchange.host, 260),
                path: redact_path(&h.exchange.path),
                at: h.exchange.started.or(h.exchange.seen),
                span: span.clone(),
                refused: refused.contains(&HistoryId(h.txn.0)),
            };
            match h.side {
                Side::Request => {
                    if plants.last().map(|p| p.entry) != Some(exchange.entry) {
                        plants.push(exchange);
                    }
                }
                Side::Response => returns.push(Return {
                    at: h.exchange.seen,
                    received: None,
                    via: Via::Traffic {
                        exchange,
                        form: one_line(&h.form_label, MAX_NAME_CHARS),
                        form_index: h.form_index,
                        span,
                    },
                }),
            }
        }
        for s in seen_of.remove(&c.id).unwrap_or_default() {
            returns.push(Return {
                at: from_ms(s.last_ms),
                received: None,
                via: Via::Dom {
                    n: s.n,
                    sink: s.sink.as_str(),
                    page: s.page.map(HistoryId),
                },
            });
        }
        let old = plants.len().saturating_sub(MAX_PLANTS);
        let dropped: Vec<Plant> = plants.drain(..old).collect();
        // They can be behind a return like the ones kept.
        let dropped = (!dropped.is_empty()).then(|| {
            let last = dropped.iter().filter_map(|p| p.at).max();
            UNIX_EPOCH..=last.unwrap_or(UNIX_EPOCH)
        });
        out.hidden = out.hidden.saturating_add(old);
        // Stable: undated rows keep the order of their exchanges.
        returns.sort_by_key(|r| r.at);
        let label = one_line(c.label.trim(), MAX_NAME_CHARS);
        let name = if label.is_empty() {
            c.id.as_str().to_owned()
        } else {
            label
        };
        let waiting = returns.is_empty();
        let mut made = card(
            CardKey::of(Token::Canary(c.id.clone())),
            Named {
                name,
                text: c.id.to_string(),
                note: String::new(),
            },
            None,
            plants,
            returns,
        );
        out.hidden = out.hidden.saturating_add(made.cut);
        made.active = c.active;
        made.canary = Some(Box::new(c));
        made.unlinked.extend(dropped);
        if waiting {
            made.created = made.plants.last().and_then(|p| p.at);
            out.waiting.push(made);
        } else {
            out.hits.push(made);
        }
    }
}

/// `rows` (one payload's, in arrival order) cut where more than
/// [`BURST_GAP`] passed between two. Not where rows are missing (those `after`
/// a number were not read): whether they bridge the gap is not known, and a
/// card that starts at the oldest row read would be another one at each call.
fn bursts(rows: Vec<InteractionSummary>, after: Option<i64>) -> Vec<Vec<InteractionSummary>> {
    let mut out: Vec<Vec<InteractionSummary>> = Vec::new();
    let mut last: Option<(i64, SystemTime)> = None;
    for i in rows {
        // By the server's clock: one fetch after a night brings many events.
        let near = last.is_some_and(|(seq, l)| {
            let apart = i.server_at.duration_since(l);
            Some(seq) == after || apart.unwrap_or_else(|e| e.duration()) <= BURST_GAP
        });
        last = Some((i.seq.0, i.server_at));
        match out.last_mut() {
            Some(burst) if near => burst.push(i),
            _ => out.push(vec![i]),
        }
    }
    out
}

/// How each Oracle server's clock stood to ours, as far as the interactions
/// show it: per server, `(received, received - server time)` in milliseconds,
/// in the order received.
///
/// No hit is received before it happens, so a negative lag is a server whose
/// clock is ahead by at least that; a positive one is a clock behind ours or
/// the wait for the next poll, and the data does not say which. A clock may be
/// set right, and one timestamp may simply be wrong. So a correction counts
/// only for hits received near it ([`CLOCK_NEAR`]) and only when a second
/// fetch shows it too; a hit that is contradicted by a single other one counts
/// from its receipt. The result orders and dates hits; it names no request.
struct Clocks(HashMap<Option<String>, Vec<(i64, i64)>>);

impl Clocks {
    fn of(rows: &[InteractionSummary]) -> Self {
        let mut out: HashMap<Option<String>, Vec<(i64, i64)>> = HashMap::new();
        for i in rows.iter().filter(|i| has_server_time(i)) {
            let shown = (ms_since(UNIX_EPOCH, i.received_at), lag_ms(i));
            out.entry(server_of(i)).or_default().push(shown);
        }
        for shown in out.values_mut() {
            shown.sort_unstable();
        }
        Self(out)
    }

    /// When `i` most likely happened on our clock.
    fn when(&self, i: &InteractionSummary) -> SystemTime {
        let to = i.received_at;
        if !has_server_time(i) {
            return to;
        }
        let ms = |d: Duration| i64::try_from(d.as_millis()).unwrap_or(i64::MAX);
        let (near, slack) = (ms(CLOCK_NEAR), ms(CLOCK_SLACK));
        let got = ms_since(UNIX_EPOCH, to);
        let all = self.0.get(&server_of(i)).map_or(&[][..], Vec::as_slice);
        let first = all.partition_point(|(at, _)| *at < got.saturating_sub(near));
        let shown = || {
            let rest = all.get(first..).unwrap_or_default().iter();
            rest.take_while(move |(at, _)| *at <= got.saturating_add(near))
        };
        // The clock that is furthest ahead.
        let Some((when, lag)) = shown().min_by_key(|(_, lag)| *lag).copied() else {
            return to;
        };
        if lag < -slack {
            let agrees = |(at, l): &(i64, i64)| {
                at.abs_diff(when) >= slack.unsigned_abs() && l.abs_diff(lag) <= slack.unsigned_abs()
            };
            if !shown().any(agrees) {
                return to;
            }
        }
        let ahead = Duration::from_millis(lag.min(0).unsigned_abs());
        i.server_at.checked_sub(ahead).unwrap_or(UNIX_EPOCH).min(to)
    }
}

fn later(t: SystemTime, by: Duration) -> SystemTime {
    t.checked_add(by).unwrap_or(t)
}

fn server_of(i: &InteractionSummary) -> Option<String> {
    i.server.as_ref().map(|s| s.address.clone())
}

/// Milliseconds from the server's time to our receipt.
fn lag_ms(i: &InteractionSummary) -> i64 {
    ms_since(i.server_at, i.received_at)
}

/// Milliseconds from `a` to `b`; negative when `b` is earlier.
fn ms_since(a: SystemTime, b: SystemTime) -> i64 {
    let ms = |d: Duration| i64::try_from(d.as_millis()).unwrap_or(i64::MAX);
    match b.duration_since(a) {
        Ok(d) => ms(d),
        Err(e) => -ms(e.duration()),
    }
}

fn has_server_time(i: &InteractionSummary) -> bool {
    !i.no_server_time && u128::from(lag_ms(i).unsigned_abs()) > NO_SERVER_TIME.as_millis()
}

/// What a token is called and copied as.
struct Named {
    name: String,
    text: String,
    note: String,
}

fn card(
    key: CardKey,
    named: Named,
    created: Option<SystemTime>,
    plants: Vec<Plant>,
    mut returns: Vec<Return>,
) -> Card {
    let mut counts = Counts::default();
    for r in &returns {
        counts.add(&r.via);
    }
    // The first return often tells most: it stays, the cut is after it.
    let cut = returns.len().saturating_sub(MAX_RETURNS);
    if cut > 0 {
        returns.drain(1..=cut);
    }
    Card {
        key,
        name: named.name,
        text: named.text,
        note: named.note,
        canary: None,
        created,
        active: true,
        plants,
        unlinked: Vec::new(),
        returns,
        counts,
        cut,
    }
}

/// `note` without what the copy actions write by themselves: that names
/// nothing.
fn user_note(note: &str) -> String {
    match note.trim() {
        "Copied" | "Copied as URL" => String::new(),
        n => one_line(n, 200),
    }
}

fn payload_name(note: &str, custom: Option<&str>, id: &PayloadId) -> String {
    let note = user_note(note);
    match custom.or(Some(note.as_str()).filter(|n| !n.is_empty())) {
        Some(name) => one_line(name, MAX_NAME_CHARS),
        None => short_id(id.as_str()),
    }
}

/// The text of a payload with no record (another client made it), from what
/// its interactions say.
fn payload_text(id: &PayloadId, custom: Option<&str>, rows: &[InteractionSummary]) -> String {
    let mut text = custom.map_or_else(String::new, |c| format!("{c}."));
    text.push_str(id.as_str());
    if let Some(server) = rows.iter().find_map(|i| i.server.as_ref()) {
        text.push('.');
        text.push_str(&server.address);
    }
    one_line(&text, 300)
}

/// Whether the request went to the Oracle server itself (a literal-IP server
/// carries the id in the path, not the host).
fn to_oracle(p: &Planting, server: Option<&str>) -> bool {
    p.is_own_load()
        || server.is_some_and(|s| {
            let host = p.host.trim_start_matches('[');
            host.strip_prefix(s)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with([':', ']']))
        })
}

fn plant(p: &Planting) -> Plant {
    Plant {
        entry: p.entry,
        source: p.source.clone(),
        method: p.method.clone(),
        host: p.host.clone(),
        path: p.path.clone(),
        at: Some(p.at),
        span: p.span.clone(),
        refused: p.refused,
    }
}

fn range(r: &Range<u32>) -> Range<usize> {
    let at = |n: u32| usize::try_from(n).unwrap_or(usize::MAX);
    at(r.start)..at(r.end)
}

fn from_ms(ms: i64) -> Option<SystemTime> {
    UNIX_EPOCH.checked_add(Duration::from_millis(u64::try_from(ms).ok()?))
}

pub mod finding;
#[cfg(test)]
mod tests;
