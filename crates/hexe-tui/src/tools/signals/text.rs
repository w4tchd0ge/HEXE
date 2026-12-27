//! The words of the Signals view: what a token's row says, the panes'
//! titles and what stands in a pane without a message. Everything that can
//! hold the target's text is cleaned here.

use std::time::{Duration, SystemTime};

use hexe_core::oast::InteractionKind;
use hexe_core::signals::{Card, Cause, Plant, Return, Snapshot, Via};

use super::shown::Load;
use super::{Row, Signals, BACK, PLANTED};
use crate::engine::notice::OastAsk;
use crate::engine::OastHealth;
use crate::tools::oracle::text::{fit, server_host};
use crate::tools::peek;
use crate::tools::proxy::columns::clean;

/// The row of a token HEXE has seen in no request.
pub const NOT_SEEN: &str = "copied · in no request seen";
/// A token made before the project recorded which requests carry one.
pub const NOT_RECORDED: &str = "no request recorded";
/// More than one request can be behind a hit.
pub const NOT_SURE: &str = "not sure which request";
/// Beside a request that was answered with a 407 without a tunnel.
pub const REFUSED: &str = "the proxy or the target refused it";
/// One request can be behind it, as far as HEXE knows: never more than that.
pub const ONLY_RECORDED: &str = "only recorded request";
/// HEXE loaded the payload itself just before.
pub const OWN: &str = "probably HEXE's own request";
/// What no list of requests can hold, under the tokens that came back.
pub const OUTSIDE: &str = "Sends outside HEXE are not seen";
/// One that is on its way, has no row, or was a tool's.
pub const NO_ROW: &str = "or one without a row: on its way, or sent by a tool";
/// The same for a canary, whose oldest requests are not kept.
pub const OLDER: &str = "or an older one that is not listed";
/// Before the request that is likely but not certain.
const PROBABLY: &str = "probably";
/// How to get a certain answer: in the pane that names no request.
pub const FRESH_PAYLOAD: &str = "A fresh payload per request makes the answer certain";
/// The same for a canary.
pub const FRESH_CANARY: &str = "A fresh canary per request makes the answer certain";
/// The same under the list (33 cells at most), beside a request that is shown.
pub const FRESH_PAYLOAD_SHORT: &str = "1 payload per request = certain";
/// The same for a canary.
pub const FRESH_CANARY_SHORT: &str = "1 canary per request = certain";
/// Most requests listed as possible.
const MAX_CANDIDATES: usize = 4;
/// The token was sent, but only after the hit.
pub const NONE_EARLIER: &str = "no earlier request recorded";
/// The empty view.
pub const EMPTY: [&str; 3] = [
    "Nothing planted yet",
    "{oast.copy_payload} copies an Oracle payload · it calls back from outside",
    "{canary.new} makes a canary · it shows where a value comes back in traffic",
];
/// The empty view's line while Oracle is off.
pub const ORACLE_OFF: &str = "Oracle is off · turn it on in Settings › Oracle";
/// The list's line while Oracle is off after a no.
pub const KEPT_OFF: &str = "Oracle kept off · hits are not fetched";
/// What a no to Oracle's question means, under [`kept_off`]'s line.
pub const KEPT_OFF_MEANS: &str = "Nothing was sent or changed. Hits on payloads you already \
     placed are not fetched while it is off.";
/// The one token asked for has no record.
pub const NOTHING_OF_IT: &str = "Nothing recorded for this token";
/// Nothing passes the filter.
pub const NO_MATCH: &str = "No token matches the filter";

/// `HTTP`, `DNS`, `SMTP`.
fn kind_word(kind: InteractionKind) -> &'static str {
    match kind {
        InteractionKind::Dns => "DNS",
        InteractionKind::Http => "HTTP",
        InteractionKind::Smtp => "SMTP",
    }
}

/// What came back: `HTTP DNS`, `14 in traffic · 2 DOM`.
pub fn kinds(card: &Card) -> String {
    let c = &card.counts;
    if c.traffic + c.dom > 0 {
        let mut parts = Vec::new();
        if c.traffic > 0 {
            parts.push(format!("{} in traffic", c.traffic));
        }
        if c.dom > 0 {
            parts.push(format!("{} DOM", c.dom));
        }
        return parts.join(" · ");
    }
    [
        (c.http, InteractionKind::Http),
        (c.smtp, InteractionKind::Smtp),
        (c.dns, InteractionKind::Dns),
    ]
    .into_iter()
    .filter(|(n, _)| *n > 0)
    .map(|(_, k)| kind_word(k))
    .collect::<Vec<_>>()
    .join(" ")
}

/// Who called: the HTTP client's address, else the latest caller's; the
/// user's own test says so.
pub fn who(card: &Card) -> String {
    if card.only_own() {
        return "your own request".to_owned();
    }
    let ip = |r: &Return, http: bool| match &r.via {
        Via::Callback { kind, from, .. } if !http || *kind == InteractionKind::Http => {
            Some(from.to_string())
        }
        _ => None,
    };
    card.returns
        .iter()
        .rev()
        .find_map(|r| ip(r, true))
        .or_else(|| card.returns.iter().rev().find_map(|r| ip(r, false)))
        .unwrap_or_default()
}

/// `POST /api/import` of a request, cleaned; its host when it has no path.
pub fn plant(p: &Plant) -> String {
    let path = if p.path.is_empty() { &p.host } else { &p.path };
    clean(&format!("{} {path}", p.method))
}

/// The request a row names, and whether that is certain (or nothing came
/// back that could have another one).
fn named(card: &Card) -> Option<(&Plant, bool)> {
    let (at, certain) = match card.returns.len().checked_sub(1) {
        Some(last) => match card.cause_of(last) {
            Cause::Request(at) => (at, true),
            Cause::Probably(at) => (at, false),
            Cause::Unsure | Cause::Unknown => return None,
        },
        None => (card.plants.len().checked_sub(1)?, true),
    };
    Some((card.plants.get(at)?, certain))
}

/// The request a row names: the one its latest return leads to, or why
/// there is none.
pub fn request(card: &Card, snap: &Snapshot) -> String {
    match named(card) {
        Some((p, true)) => plant(p),
        Some((p, false)) => format!("{PROBABLY} {}", plant(p)),
        None => no_cause(card, card.returns.len().checked_sub(1), snap).to_owned(),
    }
}

/// Why no request is named for return `i` (`None`: nothing came back).
fn no_cause(card: &Card, i: Option<usize>, snap: &Snapshot) -> &'static str {
    let own = |i: usize| {
        let via = card.returns.get(i).map(|r| &r.via);
        matches!(via, Some(Via::Callback { own: true, .. }))
    };
    match i.map(|i| card.cause_of(i)) {
        _ if i.is_some_and(own) => OWN,
        Some(Cause::Unsure) if !card.plants.is_empty() => NOT_SURE,
        Some(Cause::Unknown) if !card.plants.is_empty() => NONE_EARLIER,
        _ => no_request(card, snap),
    }
}

/// Why a token has no request. One made before recording began, or in a
/// project that dropped links, may well have been sent.
fn no_request(card: &Card, snap: &Snapshot) -> &'static str {
    let older = match (card.created, snap.links.since) {
        (Some(made), Some(since)) => made < since,
        _ => false,
    };
    // One on its way, or one that left no history row.
    let sent = !card.unlinked.is_empty();
    if older || sent || snap.links.dropped > 0 || !card.returns.is_empty() {
        NOT_RECORDED
    } else {
        NOT_SEEN
    }
}

/// `45s`, `9m`, `3h`, `2d`.
pub fn age(from: Option<SystemTime>, now: SystemTime) -> String {
    let Some(from) = from else {
        return String::new();
    };
    let s = now.duration_since(from).unwrap_or_default().as_secs();
    match s {
        0..=59 => format!("{s}s"),
        60..=3_599 => format!("{}m", s / 60),
        3_600..=86_399 => format!("{}h", s / 3_600),
        _ => format!("{}d", s / 86_400),
    }
}

/// `+2m 25s` after the request; empty when the clocks disagree.
fn after(sent: Option<SystemTime>, back: Option<SystemTime>) -> String {
    let d: Duration = match (sent, back) {
        (Some(a), Some(b)) => match b.duration_since(a) {
            Ok(d) => d,
            Err(_) => return String::new(),
        },
        _ => return String::new(),
    };
    let s = d.as_secs();
    match s {
        0 => format!("+{} ms", d.as_millis()),
        1..=59 => format!("+{s}s"),
        60..=3_599 => format!("+{}m {}s", s / 60, s % 60),
        3_600..=86_399 => format!("+{}h {}m", s / 3_600, s % 3_600 / 60),
        _ => format!("+{}d {}h", s / 86_400, s % 86_400 / 3_600),
    }
}

/// What every time of day ends in: HEXE's records are in UTC, as in
/// Traffic, and the top bar's clock is not.
pub const UTC: &str = " UTC";

/// The time of day as Traffic writes it: `22:23:32 UTC`, on another day
/// `10-30 22:23 UTC`.
pub fn when(t: Option<SystemTime>, now: SystemTime) -> String {
    t.map(|t| peek::when(t, now)).unwrap_or_default()
}

/// True when some text of the token holds `needle` (lower case).
pub fn matches(card: &Card, needle: &str) -> bool {
    let has = |s: &str| s.to_lowercase().contains(needle);
    has(&card.name)
        || has(&card.text)
        || has(&card.note)
        || has(&kinds(card))
        || card
            .plants
            .iter()
            .any(|p| has(&p.host) || has(&p.path) || has(&p.method) || has(&p.entry.to_string()))
        || card.returns.iter().any(|r| match &r.via {
            Via::Callback { from, detail, .. } => has(&from.to_string()) || has(detail),
            Via::Traffic { exchange, form, .. } => {
                has(&exchange.host) || has(&exchange.path) || has(form)
            }
            Via::Dom { sink, .. } => has(sink),
        })
}

/// `5 hit · 2 waiting`, `2 of 7`, `nothing planted`.
pub fn count(t: &Signals) -> String {
    let (hits, waits) = (t.snap.hits.len(), t.snap.waiting.len());
    if t.filtering() {
        return format!("{} of {}", t.rows.len(), hits + waits);
    }
    match (hits, waits) {
        (0, 0) if !t.loaded => "reading…".to_owned(),
        (0, 0) if t.is_empty() => "nothing planted".to_owned(),
        (0, w) => format!("{w} waiting"),
        (h, 0) => format!("{h} hit"),
        (h, w) => format!("{h} hit · {w} waiting"),
    }
}

/// Why no callback can arrive now, on one line; `None` while Oracle runs.
pub fn oracle_down(t: &Signals) -> Option<String> {
    match &t.oracle.health {
        OastHealth::Off if t.oracle.declined => Some(KEPT_OFF.to_owned()),
        OastHealth::Off => Some(ORACLE_OFF.to_owned()),
        OastHealth::Stopped { reason, .. } => Some(format!("Oracle stopped · {}", clean(reason))),
        OastHealth::Unreachable { error, .. } => {
            Some(format!("Oracle unreachable · {}", clean(error)))
        }
        OastHealth::Starting | OastHealth::Ok => None,
    }
}

/// Which question was answered with a no, while Oracle is off for it.
pub fn kept_off(t: &Signals) -> Option<String> {
    if !t.oracle.kept_off() {
        return None;
    }
    Some(match &t.oracle.last_ask {
        Some(OastAsk::Identity) => {
            "You kept it off: this project's Oracle identity was not made on this \
             computer, as far as HEXE knows, and you have not chosen one yet."
                .to_owned()
        }
        Some(OastAsk::Server { server }) => format!(
            "You kept it off: {} is not agreed to for this project.",
            fit(&server_host(server), 40)
        ),
        Some(OastAsk::Provider { plugin, .. }) => format!(
            "You kept it off: the hosts of ◇ {} are not agreed to.",
            fit(&clean(plugin), 40)
        ),
        None => "You kept it off.".to_owned(),
    })
}

/// What the list does not hold, and why it may not grow, one line each.
pub fn notes(t: &Signals) -> Vec<String> {
    let mut out = Vec::new();
    // The empty view says it itself while Oracle is off.
    if !(t.is_empty() && t.oracle.is_off()) {
        out.extend(oracle_down(t));
    }
    if let Some(e) = &t.error {
        out.push(format!("Not up to date · {}", clean(e)));
    }
    if t.filtering() && t.rows.is_empty() {
        out.push(
            if t.filter.only.is_some() {
                NOTHING_OF_IT
            } else {
                NO_MATCH
            }
            .to_owned(),
        );
    }
    // Beside a request that is shown and not certain; the pane that shows
    // none says it itself.
    if t.selected_plant().is_some() && unsure(t) {
        let canary = t.card().is_some_and(|c| c.canary.is_some());
        out.push(
            if canary {
                FRESH_CANARY_SHORT
            } else {
                FRESH_PAYLOAD_SHORT
            }
            .to_owned(),
        );
    }
    let hit = t
        .rows
        .iter()
        .any(|r| matches!(r, Row::Hit(_)) && t.card_of(*r).is_some_and(|c| c.canary.is_none()));
    if hit {
        out.push(OUTSIDE.to_owned());
    }
    if t.snap.hidden > 0 {
        out.push(format!("{} older not listed", t.snap.hidden));
    }
    if t.snap.links.dropped > 0 {
        out.push(format!(
            "{} older request links dropped",
            t.snap.links.dropped
        ));
    }
    out
}

/// Another request than the one shown can be behind the return shown, and a
/// token for each would tell.
fn unsure(t: &Signals) -> bool {
    let (Some(card), Some((_, i))) = (t.card(), t.selected_return()) else {
        return false;
    };
    matches!(card.cause_of(i), Cause::Probably(_) | Cause::Unsure) && fresh_helps(card, i)
}

/// A pane's title: what it shows, after its name.
pub fn title(t: &Signals, pane: usize) -> String {
    let now = t.now();
    let mut parts = Vec::new();
    let card = t.card();
    if pane == PLANTED {
        parts.push("Planted".to_owned());
        if let Some(p) = card.and_then(|c| c.plants.get(t.selected_plant()?)) {
            let ret = t.selected_return();
            let likely = card.zip(ret).and_then(|(c, (_, i))| match c.cause_of(i) {
                Cause::Probably(n) => c.plants.get(n),
                _ => None,
            });
            parts.push(if likely.is_some_and(|l| l.entry == p.entry) {
                format!("{PROBABLY} {}", p.entry)
            } else {
                p.entry.to_string()
            });
            parts.push(clean(&p.source.to_string()));
            parts.push(when(p.at, now));
            if p.refused {
                parts.push(REFUSED.to_owned());
            }
            // Stepped to by hand: what it is not.
            if let (Some(c), Some((_, i))) = (card, ret) {
                match c.cause_of(i) {
                    _ if !c.can_be_behind(i, p) => parts.push("sent after the hit".to_owned()),
                    Cause::Unsure => parts.push(NOT_SURE.to_owned()),
                    Cause::Request(n) => match c.plants.get(n) {
                        Some(now) if now.entry == p.entry => {
                            parts.push(ONLY_RECORDED.to_owned());
                        }
                        // Kept because it is being read, though the hit now
                        // leads elsewhere.
                        Some(now) if now.entry != p.entry && t.plant_held => {
                            parts.push(format!("the hit leads to {}", now.entry));
                        }
                        _ => {}
                    },
                    Cause::Probably(n) => match c.plants.get(n) {
                        Some(now) if now.entry != p.entry => {
                            parts.push(format!("the hit {PROBABLY} leads to {}", now.entry));
                        }
                        _ => {}
                    },
                    Cause::Unknown => {}
                }
            }
        }
    } else {
        parts.push("Came back".to_owned());
        match t.shown_return().map(|r| (&r.via, r.at)) {
            Some((Via::Callback { from, own, .. }, at)) => {
                parts.push(if *own {
                    "your own request".to_owned()
                } else {
                    from.to_string()
                });
                let sent = card
                    .and_then(|c| c.plants.get(t.selected_plant()?))
                    .and_then(|p| p.at);
                let after = after(sent, at);
                parts.push(if after.is_empty() {
                    when(at, now)
                } else {
                    after
                });
            }
            Some((Via::Traffic { exchange, form, .. }, _)) => {
                parts.push(exchange.entry.to_string());
                parts.push(clean(form));
            }
            Some((Via::Dom { sink, .. }, at)) => {
                parts.push(format!("DOM {sink}"));
                parts.push(when(at, now));
            }
            None => {}
        }
        match t.newer_returns() {
            0 => {}
            n => parts.push(format!("{n} newer")),
        }
    }
    // The other side of the exchange than the pane is about.
    let shown = t.shown(pane);
    if shown.two_sided() {
        let traffic = matches!(t.shown_return().map(|r| &r.via), Some(Via::Traffic { .. }));
        let usual = pane == BACK && traffic;
        if shown.response != usual {
            parts.push(
                if shown.response {
                    "response"
                } else {
                    "request"
                }
                .to_owned(),
            );
        }
    }
    parts.retain(|p| !p.is_empty());
    parts.join(" · ")
}

/// The short name of a return, for its tab: `DNS +2m 24s` after the request
/// shown, `DNS 22:23:31` when none is; `#231`.
pub fn return_word(t: &Signals, r: &Return) -> String {
    match &r.via {
        Via::Callback { kind, .. } => {
            let sent = t
                .card()
                .and_then(|c| c.plants.get(t.selected_plant()?))
                .and_then(|p| p.at);
            let mut time = after(sent, r.at);
            if time.is_empty() {
                time = when(r.at, t.now());
            }
            format!("{} {time}", kind_word(*kind))
        }
        Via::Traffic { exchange, .. } => exchange.entry.to_string(),
        Via::Dom { .. } => "DOM".to_owned(),
    }
}

/// What a pane without a message says, by line.
pub fn missing(t: &Signals, pane: usize) -> Vec<String> {
    let Some(card) = t.card() else {
        return vec!["Select a token in the list".to_owned()];
    };
    let shown = t.shown(pane);
    match &shown.load {
        Load::Loading => return vec!["Loading…".to_owned()],
        Load::Failed(e) => return vec!["Could not be read".to_owned(), clean(e)],
        Load::Gone if pane == PLANTED => {
            let mut out = vec!["That request is no longer in Traffic".to_owned()];
            if let Some(p) = card.plants.get(t.selected_plant().unwrap_or(usize::MAX)) {
                out.push(clean(&format!("{} {}{}", p.method, p.host, p.path)));
                out.push(when(p.at, t.now()));
            }
            return out;
        }
        Load::Gone => return vec!["That record is no longer in the project".to_owned()],
        Load::Ready if shown.response => return vec!["No response recorded".to_owned()],
        Load::Ready => return vec!["No details recorded for this interaction".to_owned()],
        Load::Idle => {}
    }
    if pane == PLANTED {
        let mut out = vec![clean(&card.text)];
        if !card.note.is_empty() {
            out.push(clean(&card.note));
        }
        let ret = t.selected_return().map(|(_, i)| i);
        out.push(no_cause(card, ret, &t.snap).to_owned());
        if !card.plants.is_empty() {
            out.push(match card.plants.len() {
                1 => "‹ › shows the one that carried it".to_owned(),
                n => format!("‹ › steps through the {n} that carried it"),
            });
        }
        return out;
    }
    if t.filter_hides_returns() {
        return vec!["No return passes the filter".to_owned()];
    }
    if !card.active {
        return vec!["Paused · HEXE does not look for this canary".to_owned()];
    }
    let down = match card.canary {
        Some(_) => None,
        None => oracle_down(t),
    };
    vec![
        "Nothing came back yet".to_owned(),
        down.unwrap_or_else(|| "HEXE keeps listening while the project is open".to_owned()),
    ]
}

/// The requests that can be behind the return shown when none is named, the
/// likeliest first; `path`: with their paths (not for the tree).
pub fn candidates(t: &Signals, path: bool) -> Vec<String> {
    let (Some(card), Some((_, i))) = (t.card(), t.selected_return()) else {
        return Vec::new();
    };
    if t.selected_plant().is_some() || card.cause_of(i) != Cause::Unsure {
        return Vec::new();
    }
    let all = card.candidates(i);
    let mut out = Vec::new();
    if !all.is_empty() {
        out.push("Possible, the likeliest first:".to_owned());
    }
    for p in all
        .iter()
        .take(MAX_CANDIDATES)
        .filter_map(|n| card.plants.get(*n))
    {
        let path = if path { p.path.as_str() } else { "" };
        let sent = when(p.at, t.now());
        let line = format!("{} {} {}{path} · {sent}", p.entry, p.method, p.host);
        out.push(clean(&line));
        if p.refused {
            out.push(format!("{}: {REFUSED}", p.entry));
        }
    }
    if all.len() > MAX_CANDIDATES {
        out.push(format!("and {} more", all.len() - MAX_CANDIDATES));
    }
    if card.may_be_unlinked(i) {
        let more = if card.canary.is_some() { OLDER } else { NO_ROW };
        out.push(more.to_owned());
    }
    if fresh_helps(card, i) {
        let fresh = match card.canary {
            Some(_) => FRESH_CANARY,
            None => FRESH_PAYLOAD,
        };
        out.push(fresh.to_owned());
    }
    out
}

/// Whether a token of its own for every request would have settled what is
/// behind return `i`: not when the doubt is about the only one, refused.
fn fresh_helps(card: &Card, i: usize) -> bool {
    let all = card.candidates(i);
    let refused = |n: &usize| card.plants.get(*n).is_some_and(|p| p.refused);
    card.may_be_unlinked(i) || all.len() != 1 || !all.iter().any(refused)
}

/// The request a row names, without its path (that may hold a secret and
/// stays out of the tree).
pub fn request_host(card: &Card) -> String {
    let Some((p, certain)) = named(card) else {
        return String::new();
    };
    let request = clean(&format!("{} {}", p.method, p.host));
    if certain {
        request
    } else {
        format!("{PROBABLY} {request}")
    }
}

/// A row's texts: what stands first, the caller, the token's name, its
/// request and its time or age.
pub struct RowText {
    /// `HTTP DNS`; empty while waiting.
    pub kinds: String,
    /// `203.0.113.7`.
    pub who: String,
    /// The token's name.
    pub name: String,
    /// `POST /api/import`.
    pub request: String,
    /// `22:23:32 UTC`, or the age of a waiting one.
    pub time: String,
}

/// The texts of `row`.
pub fn row(t: &Signals, row: Row) -> Option<RowText> {
    let card = t.card_of(row)?;
    let waiting = matches!(row, Row::Wait(_));
    let mut name = clean(&card.name);
    if card.canary.as_ref().is_some_and(|c| c.oast.is_some()) {
        name.push_str(" ⇄");
    }
    if !card.active {
        name.push_str(" (paused)");
    }
    // A payload whose link answers something of its own is marked (K10).
    if let Some(id) = super::payload_of(&card.key.token) {
        if let Some(mark) = t
            .responses
            .links
            .get(id)
            .and_then(super::response::list_mark)
        {
            name.push(' ');
            name.push_str(&mark);
        }
    }
    Some(RowText {
        kinds: kinds(card),
        who: who(card),
        name,
        request: request(card, &t.snap),
        time: if waiting {
            age(
                card.plants.last().and_then(|p| p.at).or(card.created),
                t.now(),
            )
        } else {
            when(card.latest(), t.now())
        },
    })
}
