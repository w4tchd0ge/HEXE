//! Canary ↔ Oracle pairing (BX7, G6; `docs/ux/hexglass.md` §10.7).
//!
//! A canary paired with an Oracle payload (`canary.toml` `oast`) tells HEXE
//! that the two were planted together (`<img src=//<payload>.oast…>cnry_…`).
//! A **sighting** of the canary (its token reached a DOM sink in HEXE's
//! browser) and a **callback** on the payload make one finding draft, which
//! the user files explicitly; nothing here files anything.
//!
//! **The self-trigger guard.** HEXE's own browser renders the same page and
//! fires the same payload. A callback is *self-triggered* when HEXE's proxy
//! recorded a request to the payload's host in the [`SELF_WINDOW`] before
//! the callback arrived ([`self_triggered`]): the tester's own load called
//! back, not the target. Only a callback from elsewhere makes a draft.
//!
//! Pure functions over data the engine gathered (the Oracle store's
//! callbacks, the proxy rows to the payload's host, the sighting); the
//! engine adds the page's exchange as the first evidence.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use serde_json::json;

use super::sightings::Sighting;
use super::Canary;
use crate::findings::{
    Asset, FindingDraft, NewEvidence, NewEvidenceKind, Origin, OriginKind, MAX_LINE_BYTES,
};
use crate::oast::{InteractionSummary, PayloadId};

/// How long before a callback a request of HEXE's own to the payload's host
/// makes it self-triggered.
pub const SELF_WINDOW: Duration = Duration::from_secs(5 * 60);
/// How far after the callback's arrival such a request still counts (the
/// proxy row's start and the server's clock are not the same clock).
pub const SELF_SLACK: Duration = Duration::from_secs(5);
/// Most callbacks a report keeps (the rest are counted).
pub const MAX_CALLBACKS: usize = 64;
/// Longest title, in characters.
const MAX_TITLE_CHARS: usize = 120;
/// The attachment's name.
pub const ATTACHMENT: &str = "canary-pairing.json";

/// One callback on the paired payload, judged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Callback {
    /// The interaction (server-controlled text: sanitised, still untrusted).
    pub summary: InteractionSummary,
    /// HEXE's own load fired it.
    pub self_triggered: bool,
}

/// What HEXE knows about a canary's pairing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairReport {
    /// The paired payload (`None`: not paired).
    pub payload: Option<PayloadId>,
    /// The callbacks read (newest first, ≤ [`MAX_CALLBACKS`]).
    pub callbacks: Vec<Callback>,
    /// All callbacks on the payload, kept or not.
    pub total: usize,
}

/// The pairing's state, as the detail's `Oracle` line says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairState {
    /// No payload paired.
    NotPaired,
    /// Paired; the payload has no callback yet.
    NoCallback,
    /// Every callback read was the tester's own load.
    SelfTriggered {
        /// How many.
        callbacks: usize,
    },
    /// At least one callback came from elsewhere: a draft can be made.
    Ready {
        /// All callbacks.
        callbacks: usize,
        /// Those not self-triggered.
        elsewhere: usize,
    },
}

/// Why no draft can be made (the toast's words).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// No payload paired.
    #[error("not paired · pair it with an Oracle payload")]
    NotPaired,
    /// No callback yet.
    #[error("no Oracle callback yet")]
    NoCallback,
    /// Only the tester's own loads called back.
    #[error("self-triggered · HEXE's own browser called it")]
    SelfTriggered,
}

impl Refusal {
    /// The refusal's words, for a caller that takes a `&'static str`.
    pub fn reason(self) -> &'static str {
        match self {
            Self::NotPaired => "not paired · pair it with an Oracle payload",
            Self::NoCallback => "no Oracle callback yet",
            Self::SelfTriggered => "self-triggered · HEXE's own browser called it",
        }
    }
}

impl PairReport {
    /// A canary with no payload.
    pub fn not_paired() -> Self {
        Self {
            payload: None,
            callbacks: Vec::new(),
            total: 0,
        }
    }

    /// The state.
    pub fn state(&self) -> PairState {
        if self.payload.is_none() {
            return PairState::NotPaired;
        }
        let callbacks = self.total.max(self.callbacks.len());
        if callbacks == 0 {
            return PairState::NoCallback;
        }
        let elsewhere = self.callbacks.iter().filter(|c| !c.self_triggered).count();
        if elsewhere == 0 {
            PairState::SelfTriggered { callbacks }
        } else {
            PairState::Ready {
                callbacks,
                elsewhere,
            }
        }
    }

    /// The detail's `Oracle` line (HEXE's words; `{findings.create_from}`
    /// and `{canary.pair}` are placeholders the UI fills with live keys).
    pub fn line(&self) -> String {
        let p = self.payload.as_ref().map_or("", PayloadId::as_str);
        let short = short_id(p);
        let n =
            |k: usize, one: &str, many: &str| format!("{k} {}", if k == 1 { one } else { many });
        match self.state() {
            PairState::NotPaired => "not paired · {canary.pair}".to_owned(),
            PairState::NoCallback => format!("paired with {short} · no callback yet"),
            PairState::SelfTriggered { callbacks } => format!(
                "paired with {short} · {} · self-triggered (HEXE's own browser loaded it)",
                n(callbacks, "callback", "callbacks")
            ),
            PairState::Ready { elsewhere, .. } => format!(
                "paired with {short} · {} from elsewhere · {{findings.create_from}} drafts a finding",
                n(elsewhere, "callback", "callbacks")
            ),
        }
    }
}

/// A payload id cut for a line: its first 4 and last 3 characters.
pub fn short_id(id: &str) -> String {
    let c: Vec<char> = id.chars().collect();
    if c.len() <= 9 {
        return id.to_owned();
    }
    let head: String = c[..4].iter().collect();
    let tail: String = c[c.len() - 3..].iter().collect();
    format!("{head}…{tail}")
}

/// The history-host pattern (`LIKE`) of rows to the payload's host: a
/// payload host starts with its id (`<id>[custom].<domain>`); the id is
/// `a-z0-9` only, so nothing needs escaping.
pub fn host_pattern(payload: &PayloadId) -> String {
    format!("{}%", payload.as_str())
}

/// Whether a callback that arrived at `received` was HEXE's own: one of
/// `own_loads` (when HEXE's proxy recorded a request to the payload's host)
/// falls in `[received - SELF_WINDOW, received + SELF_SLACK]`.
pub fn self_triggered(received: SystemTime, own_loads: &[SystemTime]) -> bool {
    let from = received.checked_sub(SELF_WINDOW).unwrap_or(UNIX_EPOCH);
    let to = received.checked_add(SELF_SLACK).unwrap_or(received);
    own_loads.iter().any(|t| *t >= from && *t <= to)
}

/// Judges `callbacks` (newest first) against `own_loads` into a report.
pub fn report(
    payload: PayloadId,
    callbacks: Vec<InteractionSummary>,
    total: usize,
    own_loads: &[SystemTime],
) -> PairReport {
    let callbacks: Vec<Callback> = callbacks
        .into_iter()
        .take(MAX_CALLBACKS)
        .map(|s| Callback {
            self_triggered: self_triggered(s.received_at, own_loads),
            summary: s,
        })
        .collect();
    PairReport {
        total: total.max(callbacks.len()),
        payload: Some(payload),
        callbacks,
    }
}

/// `s` without control characters (a title and an asset are one line).
fn one_line(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// A Markdown code fence that `text` cannot close (one backtick more than
/// its longest run, at least three).
fn fence(text: &str) -> String {
    let mut longest = 0;
    let mut run = 0;
    for c in text.chars() {
        if c == '`' {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    "`".repeat((longest + 1).max(3))
}

/// `text` as a Markdown code block it cannot leave.
pub(crate) fn code(text: &str) -> String {
    let f = fence(text);
    format!("{f}text\n{text}\n{f}")
}

/// `ms` since the epoch as `YYYY-MM-DD HH:MM:SS UTC` (a sighting's times).
pub fn ms_text(ms: i64) -> String {
    let t = UNIX_EPOCH + Duration::from_millis(u64::try_from(ms).unwrap_or(0));
    rfc3339(t)
}

/// `t` as `YYYY-MM-DD HH:MM:SS UTC`.
pub(crate) fn rfc3339(t: SystemTime) -> String {
    let secs = t
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil(days);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02} UTC",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = u32::try_from(doy - (153 * mp + 2) / 5 + 1).unwrap_or(1);
    let m = u32::try_from(if mp < 10 { mp + 3 } else { mp - 9 }).unwrap_or(1);
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// The finding draft for a paired `canary`'s `sighting` (§10.7): a Draft,
/// severity Info, one asset (the page), origin Oracle, and two pieces of
/// evidence, a Note and the [`ATTACHMENT`]; the engine puts the page's
/// exchange first. Refused unless a callback came from elsewhere.
pub fn finding(
    canary: &Canary,
    sighting: &Sighting,
    report: &PairReport,
) -> Result<(FindingDraft, Vec<NewEvidence>), Refusal> {
    let payload = match report.state() {
        PairState::NotPaired => return Err(Refusal::NotPaired),
        PairState::NoCallback => return Err(Refusal::NoCallback),
        PairState::SelfTriggered { .. } => return Err(Refusal::SelfTriggered),
        PairState::Ready { .. } => report.payload.as_ref().ok_or(Refusal::NotPaired)?,
    };
    let name = if canary.label.trim().is_empty() {
        canary.id.as_str().to_owned()
    } else {
        one_line(canary.label.trim())
    };
    let title: String = format!(
        "Canary {name} reached {} and called back",
        sighting.sink.as_str()
    )
    .chars()
    .take(MAX_TITLE_CHARS)
    .collect();
    let mut draft = FindingDraft::titled(title);
    if let Some(u) = sighting.page_url() {
        let url = u.to_string();
        draft.assets.push(Asset {
            host: u.host.clone(),
            port: Some(u.port),
            scheme: Some(u.scheme.as_str().to_owned()),
            url: (url.len() <= MAX_LINE_BYTES).then_some(url),
            ..Asset::default()
        });
    }
    draft.origin = Some(Origin {
        kind: OriginKind::Oracle,
        reference: format!("Oracle · {}", payload.as_str()),
    });
    let elsewhere: Vec<&Callback> = report
        .callbacks
        .iter()
        .filter(|c| !c.self_triggered)
        .collect();
    let own = report.callbacks.len() - elsewhere.len();

    let mut note = String::new();
    note.push_str("Canary sighting paired with an Oracle callback (HEXE's browser, BX7).\n\n");
    note.push_str(&format!(
        "- **Canary** `{}` ({})\n",
        canary.id,
        one_line(&canary.label)
    ));
    note.push_str(&format!("- **Oracle payload** `{}`\n", payload.as_str()));
    note.push_str(&format!(
        "- **Sink** `{}` (page-reported)\n",
        sighting.sink.as_str()
    ));
    note.push_str(&format!("- **Page** {}\n", one_line(&sighting.url)));
    note.push_str(&format!("- **Frame** {}\n", one_line(&sighting.frame_url)));
    note.push_str(&format!(
        "- **Seen** {} · {} time(s)\n",
        ms_text(sighting.seen_ms),
        sighting.count
    ));
    if let Some(p) = sighting.page {
        note.push_str(&format!("- **Page row** #{p}\n"));
    }
    note.push_str("\n**Snippet** (page-reported)\n\n");
    note.push_str(&code(&sighting.snippet));
    note.push_str("\n\n**Stack** (page-reported)\n\n");
    note.push_str(&code(if sighting.stack.is_empty() {
        "(none)"
    } else {
        &sighting.stack
    }));
    note.push_str(&format!(
        "\n\n**Callbacks from elsewhere** ({} of {}; {own} self-triggered by HEXE's own loads)\n\n",
        elsewhere.len(),
        report.total
    ));
    for c in &elsewhere {
        let s = &c.summary;
        note.push_str(&format!(
            "- {} from {}:{} at {} · {}\n",
            s.kind,
            s.client_ip,
            s.client_port,
            rfc3339(s.received_at),
            one_line(&s.detail)
        ));
    }

    let data = json!({
        "canary": { "id": canary.id.as_str(), "label": canary.label },
        "payload": payload.as_str(),
        "sighting": {
            "n": sighting.n,
            "where": sighting.sink.as_str(),
            "url": sighting.url,
            "frame_url": sighting.frame_url,
            "snippet": sighting.snippet,
            "stack": sighting.stack,
            "when_ms": sighting.when_ms,
            "seen_ms": sighting.seen_ms,
            "count": sighting.count,
            "page": sighting.page,
            "page_reported": true,
        },
        "callbacks": report.callbacks.iter().map(|c| json!({
            "seq": c.summary.seq.0,
            "kind": c.summary.kind.to_string(),
            "from": format!("{}:{}", c.summary.client_ip, c.summary.client_port),
            "received": rfc3339(c.summary.received_at),
            "detail": c.summary.detail,
            "self_triggered": c.self_triggered,
        })).collect::<Vec<_>>(),
        "callbacks_total": report.total,
    });
    let bytes = serde_json::to_vec_pretty(&data).unwrap_or_default();
    let evidence = vec![
        NewEvidence {
            kind: NewEvidenceKind::Note { text: note },
            caption: Some("Canary sighting and Oracle callbacks".to_owned()),
        },
        NewEvidence {
            kind: NewEvidenceKind::Attachment {
                name: ATTACHMENT.to_owned(),
                bytes: Bytes::from(bytes),
            },
            caption: Some("The pairing, as data".to_owned()),
        },
    ];
    Ok((draft, evidence))
}

#[cfg(test)]
#[path = "pairing_tests.rs"]
mod tests;
