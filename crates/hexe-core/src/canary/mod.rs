//! Canary: cross-surface token reflection tracking (spec §10).
//!
//! A **Canary** is a user-created short, high-entropy token with an eyeballable
//! `cnry_` prefix, pasted into requests anywhere. The engine then finds **every**
//! request/response that carried or reflected it **across all surfaces** — proxy,
//! Recast, Ritual, Scanner, Apprentice — automatically. This is "free" because
//! every surface records into the one transaction store (F1): one log, one query.
//!
//! A canary is **not** "a string to find"; it is "a string + the forms it might
//! wear". Its [`MatchForm`]s are transmutation [`Chain`]s applied to the token
//! (identity = raw); the [`preset_forms`] default covers raw, URL-, double-URL-,
//! Base64-, hex-, HTML-entity- and Unicode-escaped shapes. Each hit records
//! **which form matched where**, so you read how input flows through the system.
//!
//! **Two-tier matching ([`CanaryEngine`]).**
//! - *Tier 1 — indexed, insert-time.* Every active canary variant compiles into
//!   **one** [`aho_corasick`] automaton, so each insert is a single
//!   `O(blob length)` pass regardless of how many canaries/forms are active. The
//!   automaton is rebuilt only when the active set changes, never per insert.
//! - *Tier 2 — ad-hoc, retroactive.* Adding a form later rebuilds the automaton
//!   (so new traffic is watched) and the caller re-feeds existing blobs through
//!   [`CanaryEngine::scan`]; deduplication makes the sweep idempotent, so only
//!   the genuinely new (canary × form × location) hits are recorded. No
//!   re-sending.
//!
//! The matcher never panics on hostile, huge or non-UTF-8 input: it runs over raw
//! bytes and clamps byte offsets into the [`EvidenceSpan`]'s `u32` range.
//!
//! Canary **definitions** are plaintext/git-friendly config ([`config`]); their
//! **hits** are a view derived over the traffic store, never copied out.

mod config;
mod index;
pub mod pairing;
pub mod sightings;

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::RwLock;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::findings::Side;
use crate::history::{HistoryId, InsertObserver, ToolSource};
use crate::matcher::hit::{EvidenceSpan, HitRecord, MatcherId, TransactionId};
use crate::oast::PayloadId;
use crate::scanner::ScanId;
use crate::transmuter::{
    Base64Variant, Chain, HtmlEncodeMode, Transform, UnicodeEscapeMode, UrlEncodeMode,
};

pub use config::{
    decode, encode, load, resolve_spec, save, CanaryConfig, CanaryFile, FileError, CANARY_FILE,
    DEFAULTS, MAX_FILE_BYTES, MAX_FILE_BYTES_READ,
};
pub use index::MAX_VARIANTS;

/// The eyeballable prefix every canary token carries.
pub const ID_PREFIX: &str = "cnry_";

/// Number of base62 characters in the random body (≈ 59 bits of entropy): short
/// enough to spot in a raw buffer, long enough that a reflection is unambiguous.
pub const BODY_LEN: usize = 10;

/// Most steps of one match form (`double-url` counts as two).
pub const MAX_FORM_STEPS: usize = 32;

/// Longest variant, in bytes: a token through four of the longest encodings
/// stays under it.
pub const MAX_VARIANT_BYTES: usize = 64 * 1024;

/// The `matcher_id` a canary [`HitRecord`] carries, so its evidence slots into
/// the shared store-backed spine like any matcher's.
pub const MATCHER_ID: &str = "builtin.canary";

/// The most scan-owned canaries the engine keeps at once (SC8.c): when the
/// cap is reached, the oldest scan-owned canary is evicted so a long
/// engagement's tracers never grow unbounded.
pub const MAX_SCAN_OWNED_CANARIES: usize = 512;

const BASE62: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/// A canary token: the eyeballable `cnry_<base62>` string a user pastes into
/// requests. The token *is* the canary's id.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct CanaryId(String);

impl CanaryId {
    /// Mints a fresh token from the system CSPRNG.
    pub fn generate() -> Result<Self, CanaryError> {
        use ring::rand::SecureRandom;
        let mut raw = [0u8; BODY_LEN];
        ring::rand::SystemRandom::new()
            .fill(&mut raw)
            .map_err(|_| CanaryError::NoRandomness)?;
        let mut s = String::with_capacity(ID_PREFIX.len() + BODY_LEN);
        s.push_str(ID_PREFIX);
        for b in raw {
            // Unbiased enough for a label: 256 mod 62 skew is negligible against
            // the entropy budget, and the token only needs to be unguessable.
            s.push(char::from(BASE62[usize::from(b) % 62]));
        }
        Ok(Self(s))
    }

    /// Wraps an existing token string, checking the prefix and that the body is
    /// non-empty and all base62.
    pub fn parse(s: &str) -> Result<Self, CanaryError> {
        let body = s.strip_prefix(ID_PREFIX).ok_or(CanaryError::BadToken)?;
        if body.is_empty() || !body.bytes().all(|b| BASE62.contains(&b)) {
            return Err(CanaryError::BadToken);
        }
        Ok(Self(s.to_owned()))
    }

    /// The token string (`cnry_…`).
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The token's raw bytes, as they appear on the wire.
    pub fn as_bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }
}

impl std::fmt::Display for CanaryId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// One shape a canary's token might wear in traffic: a transmutation [`Chain`]
/// applied to the token (an empty chain is the identity / raw form).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchForm {
    /// Human label shown on the forms strip and recorded on a hit (`raw`,
    /// `base64`, `base64 -> url-encode`).
    pub label: String,
    /// The transforms applied to the token to produce the variant bytes.
    pub chain: Chain,
}

impl MatchForm {
    /// A form with `label` and `chain`.
    pub fn new(label: impl Into<String>, chain: Chain) -> Self {
        Self {
            label: label.into(),
            chain,
        }
    }

    /// The raw / identity form.
    pub fn raw() -> Self {
        Self::new("raw", Chain::default())
    }

    /// The bytes the token wears in this form, or `None` when the chain fails,
    /// collapses to nothing, has over [`MAX_FORM_STEPS`] steps or grows past
    /// [`MAX_VARIANT_BYTES`] (such a form never enters the automaton).
    pub fn variant(&self, token: &CanaryId) -> Option<Vec<u8>> {
        if self.chain.steps.is_empty() {
            return Some(token.as_bytes().to_vec());
        }
        if self.chain.steps.len() > MAX_FORM_STEPS {
            return None;
        }
        // Step by step, so a chain that doubles its text every time (a
        // received `canary.toml`) stops at the cap (CRASHFILES-1).
        let mut out: Option<Vec<u8>> = None;
        for step in &self.chain.steps {
            let input = out.as_deref().unwrap_or(token.as_bytes());
            let next = step
                .decompress_within(input, MAX_VARIANT_BYTES as u64)
                .unwrap_or_else(|| step.apply(input));
            // Like `Chain::apply`: a failing step leaves the last output.
            let Ok(next) = next else { break };
            if next.len() > MAX_VARIANT_BYTES {
                return None;
            }
            out = Some(next);
        }
        out.filter(|b| !b.is_empty())
    }
}

/// The eight-form `defaults` preset (spec §10): raw, URL-encode, URL-encode-all,
/// double-URL, Base64, hex, HTML-entity, Unicode-escape.
///
/// For a pure-base62 token several of these collapse onto `raw` (percent- and
/// entity-encoding leave alphanumerics untouched); [`CanaryEngine`] deduplicates
/// identical variants per canary, keeping the first (so `raw` wins), so the
/// redundant forms add no noise.
pub fn preset_forms() -> Vec<MatchForm> {
    vec![
        MatchForm::raw(),
        MatchForm::new(
            "url-encode",
            Chain::new(vec![Transform::UrlEncode {
                mode: UrlEncodeMode::NonUnreserved,
            }]),
        ),
        MatchForm::new(
            "url-encode-all",
            Chain::new(vec![Transform::UrlEncode {
                mode: UrlEncodeMode::AllChars,
            }]),
        ),
        MatchForm::new(
            "double-url",
            Chain::new(vec![
                Transform::UrlEncode {
                    mode: UrlEncodeMode::AllChars,
                },
                Transform::UrlEncode {
                    mode: UrlEncodeMode::AllChars,
                },
            ]),
        ),
        MatchForm::new(
            "base64",
            Chain::new(vec![Transform::Base64Encode {
                variant: Base64Variant::Standard,
            }]),
        ),
        MatchForm::new("hex", Chain::new(vec![Transform::HexEncode])),
        MatchForm::new(
            "html-entity",
            Chain::new(vec![Transform::HtmlEncode {
                mode: HtmlEncodeMode::AllChars,
            }]),
        ),
        MatchForm::new(
            "unicode-escape",
            Chain::new(vec![Transform::UnicodeEscape {
                mode: UnicodeEscapeMode::AllChars,
            }]),
        ),
    ]
}

/// A canary token and the forms it is watched in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Canary {
    /// The token (and id).
    pub id: CanaryId,
    /// Human name for the probe.
    pub label: String,
    /// A toggled-off canary stops matching new traffic but keeps its hits.
    pub active: bool,
    /// The forms the token may wear (append-only once created, so a form's
    /// index stays stable for hit deduplication).
    pub forms: Vec<MatchForm>,
    /// When set, this canary is owned by a scan (the SC8.c stored-input
    /// tracer): it watches only the `raw` form, is hidden from the Canary tab
    /// ([`CanaryEngine::tab_canaries`]) and is never written to `canary.toml`.
    /// `None` for an ordinary, user-created canary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<ScanId>,
    /// The Oracle payload planted with this canary (BX7, G6:
    /// `canary.toml` `oast`): a sighting of the canary and a callback on
    /// the payload make one finding draft ([`pairing`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oast: Option<PayloadId>,
}

impl Canary {
    /// A new, active canary with `label` and the [`preset_forms`] default set.
    pub fn new(id: CanaryId, label: impl Into<String>) -> Self {
        Self {
            id,
            label: label.into(),
            active: true,
            forms: preset_forms(),
            owner: None,
            oast: None,
        }
    }

    /// Mints a fresh token and wraps it in a default canary.
    pub fn create(label: impl Into<String>) -> Result<Self, CanaryError> {
        Ok(Self::new(CanaryId::generate()?, label))
    }

    /// A scan-owned canary for the stored-input tracer (SC8.c): active, the
    /// `raw` form only (a `cnry_` token is byte-identical under the encoding
    /// forms, so extra forms add nothing), tagged with the owning scan. These
    /// are hidden from the Canary tab and never persisted to `canary.toml`.
    pub fn scan_owned(id: CanaryId, owner: ScanId) -> Self {
        Self {
            id,
            label: String::new(),
            active: true,
            forms: vec![MatchForm::raw()],
            owner: Some(owner),
            oast: None,
        }
    }

    /// Whether a scan owns this canary (the stored-input tracer planted it).
    pub fn is_scan_owned(&self) -> bool {
        self.owner.is_some()
    }
}

/// One recorded reflection of a canary in one transaction's request or response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanaryHit {
    /// Which canary was seen.
    pub canary: CanaryId,
    /// Which transaction (store row) carried it.
    pub txn: TransactionId,
    /// The surface that produced that transaction (proxy / recast / …).
    pub source: ToolSource,
    /// Request or response side.
    pub side: Side,
    /// Index of the matching form in the canary's `forms` (for the forms-strip
    /// filter; stable because forms are append-only).
    pub form_index: usize,
    /// The matching form's label, recorded so a hit reads on its own.
    pub form_label: String,
    /// Half-open byte range of the match in the raw message.
    pub byte_range: Range<u32>,
    /// Where the carrying exchange went (method, host, path, when), so a hit
    /// row reads on its own without loading the transaction (UA2, CANARY-04).
    pub exchange: HitExchange,
}

/// The longest method kept in a [`HitExchange`].
const MAX_METHOD: usize = 16;
/// The longest host kept in a [`HitExchange`].
const MAX_HOST: usize = 260;
/// The longest path kept in a [`HitExchange`] (a row shows far less).
const MAX_PATH: usize = 512;
/// How much of the request head is read for the start line and `Host`.
const MAX_HEAD: usize = 16 * 1024;

/// What a hit's exchange was: the request's method, host and path, read
/// from the raw request bytes when the hit is recorded, and when the
/// transaction was observed (insert time; unknown for a retroactive sweep,
/// which reads stored rows without their times). Lossy display text, capped;
/// the raw bytes stay in the store.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HitExchange {
    /// Request method (`GET`), empty when the start line is unreadable.
    pub method: String,
    /// `host[:port]` (the port only when not the scheme's default).
    pub host: String,
    /// The request target's path and query (`/search?q=…`).
    pub path: String,
    /// When the transaction was recorded, if known: its answer was there.
    pub seen: Option<SystemTime>,
    /// When its request was sent, if known.
    pub started: Option<SystemTime>,
}

impl HitExchange {
    /// Reads method, host and path from a raw request; `target` (the
    /// connection the row went to) names the host when known, else the
    /// request's own absolute target or `Host` header does.
    pub fn from_request(
        request: &[u8],
        target: Option<&crate::net::Target>,
        seen: Option<SystemTime>,
    ) -> Self {
        let head = request
            .get(..request.len().min(MAX_HEAD))
            .unwrap_or(request);
        let mut lines = head.split(|b| *b == b'\n');
        let start = lines.next().unwrap_or_default();
        let start = start.strip_suffix(b"\r").unwrap_or(start);
        let mut parts = start.split(|b| *b == b' ').filter(|p| !p.is_empty());
        let method = parts.next().unwrap_or_default();
        let mut uri = parts.next().unwrap_or_default();
        let mut authority: &[u8] = &[];
        for scheme in [&b"http://"[..], b"https://"] {
            if uri.len() >= scheme.len() && uri[..scheme.len()].eq_ignore_ascii_case(scheme) {
                let rest = &uri[scheme.len()..];
                let cut = rest.iter().position(|b| *b == b'/').unwrap_or(rest.len());
                authority = &rest[..cut];
                uri = &rest[cut..];
                break;
            }
        }
        let path: &[u8] = if uri.is_empty() && !authority.is_empty() {
            b"/"
        } else {
            uri
        };
        let host = match target {
            Some(t) => {
                let name = if t.host.contains(':') {
                    format!("[{}]", t.host)
                } else {
                    t.host.clone()
                };
                if t.port == t.scheme.default_port() {
                    name
                } else {
                    format!("{name}:{}", t.port)
                }
            }
            None if !authority.is_empty() => lossy(authority, MAX_HOST),
            None => lines
                .map(|l| l.strip_suffix(b"\r").unwrap_or(l))
                .take_while(|l| !l.is_empty())
                .find_map(|l| {
                    let colon = l.iter().position(|b| *b == b':')?;
                    l[..colon]
                        .eq_ignore_ascii_case(b"host")
                        .then(|| lossy(l[colon + 1..].trim_ascii(), MAX_HOST))
                })
                .unwrap_or_default(),
        };
        Self {
            method: lossy(method, MAX_METHOD),
            host: cap_chars(host, MAX_HOST),
            path: lossy(path, MAX_PATH),
            seen,
            started: None,
        }
    }
}

/// `bytes` as lossy UTF-8, at most `max` bytes read.
fn lossy(bytes: &[u8], max: usize) -> String {
    let bytes = bytes.get(..bytes.len().min(max)).unwrap_or(bytes);
    String::from_utf8_lossy(bytes).into_owned()
}

/// `s` cut to at most `max` characters.
fn cap_chars(s: String, max: usize) -> String {
    if s.chars().count() <= max {
        s
    } else {
        s.chars().take(max).collect()
    }
}

impl CanaryHit {
    /// The hit as an [`EvidenceSpan`] into the store-backed hit model.
    pub fn span(&self) -> EvidenceSpan {
        EvidenceSpan {
            txn: self.txn,
            which: self.side,
            byte_range: self.byte_range.clone(),
        }
    }

    /// The hit as a store-backed [`HitRecord`] (confidence 1.0 — a
    /// high-entropy token match is unambiguous), so Canary evidence slots into
    /// findings and Apprentice like any matcher's.
    pub fn to_hit_record(&self) -> HitRecord {
        let mut rec = HitRecord::empty(MatcherId::new(MATCHER_ID), 1.0);
        rec.add_span(self.span());
        rec
    }

    /// The dedup key: a form maps to a unique variant byte-string per canary,
    /// so (canary, txn, side, start, form) identifies a reflection once.
    fn key(&self) -> HitKey {
        HitKey {
            canary: self.canary.clone(),
            txn: self.txn,
            side: self.side,
            start: self.byte_range.start,
            form_index: self.form_index,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct HitKey {
    canary: CanaryId,
    txn: TransactionId,
    side: Side,
    start: u32,
    form_index: usize,
}

/// The two-tier canary matcher: the compiled automaton over all active variants,
/// the canary definitions, and the derived hits. Cheap to share behind an
/// `Arc`; every method takes `&self` and locks internally.
#[derive(Debug)]
pub struct CanaryEngine {
    state: RwLock<State>,
    /// Signalled when hits were recorded or the set of counted hits
    /// changed (the entity graph follows the hit list, EG4).
    changed: std::sync::Arc<tokio::sync::Notify>,
}

/// One hit as a follower needs it: no display text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HitBrief {
    /// Which canary was seen.
    pub canary: CanaryId,
    /// Which transaction carried it.
    pub txn: TransactionId,
    /// Request or response side.
    pub side: Side,
    /// Where in that message.
    pub byte_range: Range<u32>,
}

/// One read of the hit list ([`CanaryEngine::hits_since`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HitPage {
    /// True when the cursor was from before a change that is not an
    /// append (a canary removed, switched off or on): the follower must
    /// forget what it derived; `hits` starts from the first hit again.
    pub reset: bool,
    /// The next hits **of active canaries**, in the order recorded.
    pub hits: Vec<HitBrief>,
    /// Where to continue.
    pub cursor: HitCursor,
    /// True when hits remain after this page.
    pub more: bool,
}

#[derive(Debug)]
struct State {
    canaries: Vec<Canary>,
    index: index::CanaryIndex,
    hits: Vec<CanaryHit>,
    /// Bumped whenever the hits a follower counts stop being a
    /// continuation of what it read: hits were dropped (positions in `hits`
    /// move) or a canary's active flag changed. A [`HitCursor`] from before
    /// then knows to start over. One counter serves both followers
    /// ([`CanaryEngine::txns_hit_since`], [`CanaryEngine::hits_since`]).
    epoch: u64,
    seen: HashSet<HitKey>,
    /// Positions in `hits` per transaction, kept in step with `hits` (QC3:
    /// a results table asks "does this row have a hit?" per visible row).
    by_txn: HashMap<TransactionId, Vec<usize>>,
    /// How many times the automaton has been (re)built — a test asserts an
    /// insert-time [`CanaryEngine::scan`] never bumps this.
    builds: u64,
    /// Matches of the user's own canaries ever added; it only grows
    /// ([`CanaryEngine::user_hits_ever`]).
    user_hits: usize,
}

impl std::fmt::Debug for HitKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HitKey").finish_non_exhaustive()
    }
}

impl Default for CanaryEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl CanaryEngine {
    /// An empty engine (no canaries, no hits).
    pub fn new() -> Self {
        Self::with_canaries(Vec::new())
    }

    /// An engine seeded with `canaries`; the automaton is built once.
    pub fn with_canaries(canaries: Vec<Canary>) -> Self {
        let index = index::CanaryIndex::build(&canaries);
        Self {
            state: RwLock::new(State {
                canaries,
                index,
                hits: Vec::new(),
                epoch: 0,
                seen: HashSet::new(),
                by_txn: HashMap::new(),
                builds: 1,
                user_hits: 0,
            }),
            changed: std::sync::Arc::default(),
        }
    }

    /// Resolves (once per signal; one is stored) when hits were recorded
    /// or the set of counted hits changed. A follower waits on this and
    /// then reads [`Self::hits_since`].
    pub fn changed(&self) -> std::sync::Arc<tokio::sync::Notify> {
        std::sync::Arc::clone(&self.changed)
    }

    /// The hits of the user's **active** canaries recorded after `cursor`,
    /// looking at most at `limit` recorded hits, for a follower that derives
    /// data from the hit list (the entity graph). A scan-owned canary's hits
    /// are the stored-input tracer's (SC8.c), never the follower's. See
    /// [`HitPage`].
    pub fn hits_since(&self, cursor: HitCursor, limit: usize) -> HitPage {
        let st = self.read();
        let reset = cursor.epoch != st.epoch;
        let from = if reset {
            0
        } else {
            cursor.next.min(st.hits.len())
        };
        let end = from.saturating_add(limit.max(1)).min(st.hits.len());
        let active: HashSet<&CanaryId> = st
            .canaries
            .iter()
            .filter(|c| c.active && !c.is_scan_owned())
            .map(|c| &c.id)
            .collect();
        let hits = st
            .hits
            .get(from..end)
            .unwrap_or_default()
            .iter()
            .filter(|h| active.contains(&h.canary))
            .map(|h| HitBrief {
                canary: h.canary.clone(),
                txn: h.txn,
                side: h.side,
                byte_range: h.byte_range.clone(),
            })
            .collect();
        HitPage {
            reset,
            hits,
            cursor: HitCursor {
                epoch: st.epoch,
                next: end,
            },
            more: end < st.hits.len(),
        }
    }

    fn lock(&self) -> std::sync::RwLockWriteGuard<'_, State> {
        self.state
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, State> {
        self.state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Snapshot of the canary definitions, in insertion order.
    pub fn canaries(&self) -> Vec<Canary> {
        self.read().canaries.clone()
    }

    /// The canary with this token, if any.
    pub fn canary(&self, id: &CanaryId) -> Option<Canary> {
        self.read().canaries.iter().find(|c| &c.id == id).cloned()
    }

    /// How many times the automaton has been rebuilt (tests / diagnostics).
    pub fn builds(&self) -> u64 {
        self.read().builds
    }

    /// Replaces the whole canary set and rebuilds the automaton, dropping every
    /// derived hit (the caller re-runs a retroactive sweep to repopulate them).
    pub fn set_canaries(&self, canaries: Vec<Canary>) {
        let mut st = self.lock();
        st.index = index::CanaryIndex::build(&canaries);
        st.canaries = canaries;
        st.hits.clear();
        st.seen.clear();
        st.by_txn.clear();
        st.epoch += 1;
        st.builds += 1;
        drop(st);
        self.changed.notify_one();
    }

    /// Adds a canary and rebuilds the automaton. Existing hits are kept; the
    /// caller runs a retroactive sweep to backfill the new canary's.
    pub fn add_canary(&self, canary: Canary) {
        self.add_canaries(vec![canary]);
    }

    /// Adds several canaries at once, rebuilding the automaton a single time
    /// (SC8.c plants a scan-owned canary per probe). Existing hits are kept.
    /// At most [`MAX_SCAN_OWNED_CANARIES`] scan-owned canaries are kept: past
    /// the cap the oldest ones (and their hits) are evicted. User canaries
    /// are never evicted and never count towards the cap.
    pub fn add_canaries(&self, canaries: Vec<Canary>) {
        let mut st = self.lock();
        st.canaries.extend(canaries);
        let owned = st.canaries.iter().filter(|c| c.is_scan_owned()).count();
        let mut excess = owned.saturating_sub(MAX_SCAN_OWNED_CANARIES);
        let mut evicted: HashSet<CanaryId> = HashSet::new();
        if excess > 0 {
            // Insertion order is age order: the first scan-owned ones go.
            st.canaries.retain(|c| {
                if excess > 0 && c.is_scan_owned() {
                    excess -= 1;
                    evicted.insert(c.id.clone());
                    false
                } else {
                    true
                }
            });
        }
        let dropped_hits =
            !evicted.is_empty() && st.hits.iter().any(|h| evicted.contains(&h.canary));
        if dropped_hits {
            st.hits.retain(|h| !evicted.contains(&h.canary));
            st.seen.retain(|k| !evicted.contains(&k.canary));
            st.reindex();
        }
        st.index = index::CanaryIndex::build(&st.canaries);
        st.builds += 1;
        drop(st);
        if dropped_hits {
            self.changed.notify_one();
        }
    }

    /// The canaries shown in the Canary tab (and written to `canary.toml`):
    /// the user's own, never the scan-owned ones the stored-input tracer
    /// plants (SC8.c).
    pub fn tab_canaries(&self) -> Vec<Canary> {
        self.read()
            .canaries
            .iter()
            .filter(|c| !c.is_scan_owned())
            .cloned()
            .collect()
    }

    /// How many scan-owned canaries are watched (counted apart from the
    /// tab's, at most [`MAX_SCAN_OWNED_CANARIES`]).
    pub fn scan_owned_count(&self) -> usize {
        self.read()
            .canaries
            .iter()
            .filter(|c| c.is_scan_owned())
            .count()
    }

    /// The recorded hits of the user's canaries, in the order discovered:
    /// what the Canary tab lists (a scan-owned canary's hits belong to the
    /// stored-input tracer, not to the tab).
    pub fn tab_hits(&self) -> Vec<CanaryHit> {
        let st = self.read();
        let owned: HashSet<&CanaryId> = st
            .canaries
            .iter()
            .filter(|c| c.is_scan_owned())
            .map(|c| &c.id)
            .collect();
        st.hits
            .iter()
            .filter(|h| !owned.contains(&h.canary))
            .cloned()
            .collect()
    }

    /// Whether `id` is a scan-owned canary, and the scan that owns it.
    pub fn owner_of(&self, id: &CanaryId) -> Option<ScanId> {
        self.read()
            .canaries
            .iter()
            .find(|c| &c.id == id)
            .and_then(|c| c.owner.clone())
    }

    /// Removes the canary with `id` (and its hits). Returns false if absent.
    pub fn remove_canary(&self, id: &CanaryId) -> bool {
        let mut st = self.lock();
        let before = st.canaries.len();
        st.canaries.retain(|c| &c.id != id);
        if st.canaries.len() == before {
            return false;
        }
        st.hits.retain(|h| &h.canary != id);
        st.seen.retain(|k| &k.canary != id);
        st.reindex();
        st.index = index::CanaryIndex::build(&st.canaries);
        st.builds += 1;
        st.epoch += 1;
        drop(st);
        self.changed.notify_one();
        true
    }

    /// Removes several canaries (and their hits) at once, rebuilding the
    /// automaton a single time: a finished tracer watch drops up to 64
    /// scan-owned canaries on the insert path (SC8.c). Returns how many were
    /// present; nothing is rebuilt when none was.
    pub fn remove_canaries(&self, ids: &[CanaryId]) -> usize {
        if ids.is_empty() {
            return 0;
        }
        let gone: HashSet<&CanaryId> = ids.iter().collect();
        let mut st = self.lock();
        let before = st.canaries.len();
        st.canaries.retain(|c| !gone.contains(&c.id));
        let removed = before - st.canaries.len();
        if removed == 0 {
            return 0;
        }
        st.hits.retain(|h| !gone.contains(&h.canary));
        st.seen.retain(|k| !gone.contains(&k.canary));
        st.reindex();
        st.index = index::CanaryIndex::build(&st.canaries);
        st.builds += 1;
        drop(st);
        self.changed.notify_one();
        removed
    }

    /// Toggles a canary active/inactive and rebuilds. An inactive canary leaves
    /// the automaton (no new matches) but keeps its history of hits. Returns the
    /// new `active` value, or `None` if the canary is absent.
    pub fn set_active(&self, id: &CanaryId, active: bool) -> Option<bool> {
        let mut st = self.lock();
        let found = st.canaries.iter_mut().find(|c| &c.id == id)?;
        found.active = active;
        st.index = index::CanaryIndex::build(&st.canaries);
        st.builds += 1;
        st.epoch += 1;
        drop(st);
        self.changed.notify_one();
        Some(active)
    }

    /// Renames a canary. Returns false if absent.
    pub fn rename(&self, id: &CanaryId, label: impl Into<String>) -> bool {
        let mut st = self.lock();
        match st.canaries.iter_mut().find(|c| &c.id == id) {
            Some(c) => {
                c.label = label.into();
                true
            }
            None => false,
        }
    }

    /// Pairs a canary with an Oracle payload, or unpairs it with `None`
    /// (BX7, G6). Returns false if absent.
    pub fn set_oast(&self, id: &CanaryId, oast: Option<PayloadId>) -> bool {
        let mut st = self.lock();
        match st.canaries.iter_mut().find(|c| &c.id == id) {
            Some(c) => {
                c.oast = oast;
                true
            }
            None => false,
        }
    }

    /// The ids a browser watches for (BX7, `canary.watchlist`): the
    /// user's **active** canaries, in insertion order (a scan's own tracer
    /// tokens are not listed), at most `max`.
    pub fn watchlist(&self, max: usize) -> Vec<CanaryId> {
        self.read()
            .canaries
            .iter()
            .filter(|c| c.active && !c.is_scan_owned())
            .map(|c| c.id.clone())
            .take(max)
            .collect()
    }

    /// Appends a form to a canary and rebuilds (promoting the chain into the
    /// indexed automaton — tier-2 part a). The caller then re-feeds existing
    /// blobs through [`Self::scan`] to record the retroactive hits
    /// (tier-2 part b); deduplication keeps the sweep idempotent. Returns false
    /// if the canary is absent or the form produces no variant.
    pub fn add_form(&self, id: &CanaryId, form: MatchForm) -> bool {
        let mut st = self.lock();
        let Some(pos) = st.canaries.iter().position(|c| &c.id == id) else {
            return false;
        };
        if form.variant(id).is_none() {
            return false;
        }
        st.canaries[pos].forms.push(form);
        st.index = index::CanaryIndex::build(&st.canaries);
        st.builds += 1;
        true
    }

    /// Matches one transaction's bytes against every active canary variant in a
    /// single pass and records the hits (deduplicated). The automaton is **not**
    /// rebuilt here — this is the hot insert-time path (tier 1) and the
    /// per-blob worker of a retroactive sweep (tier 2). Returns how many new
    /// hits were recorded.
    ///
    /// Safe on hostile/huge/non-UTF-8 input: it runs over raw bytes and clamps
    /// offsets into the span's `u32` range.
    pub fn scan(
        &self,
        txn: impl Into<TransactionId>,
        source: &ToolSource,
        request: &[u8],
        response: Option<&[u8]>,
    ) -> usize {
        self.scan_at(txn, source, None, (None, None), request, response)
    }

    /// [`Self::scan`] knowing the row's connection target and when it was
    /// sent and recorded (the insert-time path), so the hits' [`HitExchange`]
    /// names the host the row went to and its times.
    pub fn scan_at(
        &self,
        txn: impl Into<TransactionId>,
        source: &ToolSource,
        target: Option<&crate::net::Target>,
        (started, seen): (Option<SystemTime>, Option<SystemTime>),
        request: &[u8],
        response: Option<&[u8]>,
    ) -> usize {
        let txn = txn.into();
        let mut st = self.lock();
        let mut exchange: Option<HitExchange> = None;
        let mut summary = || {
            exchange
                .get_or_insert_with(|| HitExchange {
                    started,
                    ..HitExchange::from_request(request, target, seen)
                })
                .clone()
        };
        let mut added = 0;
        added += scan_side(&mut st, txn, source, Side::Request, request, &mut summary);
        if let Some(resp) = response {
            added += scan_side(&mut st, txn, source, Side::Response, resp, &mut summary);
        }
        if added > 0 {
            // Only a row that hit pays for this (an atomic store when
            // nobody waits).
            drop(st);
            self.changed.notify_one();
        }
        added
    }

    /// Convenience wrapper taking a [`HistoryId`].
    pub fn scan_entry(
        &self,
        id: HistoryId,
        source: &ToolSource,
        request: &[u8],
        response: Option<&[u8]>,
    ) -> usize {
        self.scan(TransactionId::from(id), source, request, response)
    }

    /// Every recorded hit, in the order discovered.
    pub fn hits(&self) -> Vec<CanaryHit> {
        self.read().hits.clone()
    }

    /// Hits filtered by `query` (canary, surface, form index), newest first.
    pub fn hits_matching(&self, query: &HitQuery) -> Vec<CanaryHit> {
        let st = self.read();
        let mut out: Vec<CanaryHit> = st
            .hits
            .iter()
            .filter(|h| query.matches(h))
            .cloned()
            .collect();
        out.reverse();
        out
    }

    /// Per-form hit counts for `canary` (index → count), for the forms strip.
    pub fn form_counts(&self, canary: &CanaryId) -> Vec<usize> {
        let st = self.read();
        let forms = st
            .canaries
            .iter()
            .find(|c| &c.id == canary)
            .map_or(0, |c| c.forms.len());
        let mut counts = vec![0usize; forms];
        for h in &st.hits {
            if &h.canary == canary {
                if let Some(slot) = counts.get_mut(h.form_index) {
                    *slot += 1;
                }
            }
        }
        counts
    }

    /// How many matches of the user's canaries (no scan's) were added so far.
    /// Removing a canary does not lower it, so a badge counts from it.
    pub fn user_hits_ever(&self) -> usize {
        self.read().user_hits
    }

    /// Total number of recorded hits.
    pub fn hit_count(&self) -> usize {
        self.read().hits.len()
    }

    /// The hits of the user's canaries recorded on transaction `txn`, in the
    /// order discovered: an index lookup, not a scan of every hit. A
    /// scan-owned canary's hits are the stored-input tracer's (SC8.c) and
    /// are left out, as in [`Self::hits_since`] (QA-2878).
    pub fn hits_for(&self, txn: impl Into<TransactionId>) -> Vec<CanaryHit> {
        let st = self.read();
        let Some(at) = st.by_txn.get(&txn.into()) else {
            return Vec::new();
        };
        let owned = st.scan_owned_ids();
        at.iter()
            .filter_map(|&i| st.hits.get(i))
            .filter(|h| !owned.contains(&h.canary))
            .cloned()
            .collect()
    }

    /// Whether transaction `txn` has at least one hit of a user's canary (an
    /// index lookup; scan-owned hits do not count, QA-2878).
    pub fn has_hits(&self, txn: impl Into<TransactionId>) -> bool {
        let st = self.read();
        let Some(at) = st.by_txn.get(&txn.into()) else {
            return false;
        };
        let owned = st.scan_owned_ids();
        at.iter()
            .filter_map(|&i| st.hits.get(i))
            .any(|h| !owned.contains(&h.canary))
    }

    /// Whether a scan-owned canary surfaced in the **response** of `txn`:
    /// the stored-input tracer's insert-time question (SC8.c), one index
    /// lookup for a row without hits.
    pub fn scan_owned_response_hit(&self, txn: impl Into<TransactionId>) -> bool {
        let st = self.read();
        let Some(at) = st.by_txn.get(&txn.into()) else {
            return false;
        };
        let owned = st.scan_owned_ids();
        at.iter()
            .filter_map(|&i| st.hits.get(i))
            .any(|h| h.side == Side::Response && owned.contains(&h.canary))
    }

    /// The transactions that gained a hit since `cursor` (deduplicated, in
    /// discovery order) and the cursor to pass next time. A consumer keeping
    /// per-row flags polls this (O(new hits)); `reset` is true when hits
    /// were dropped since (a canary removed or the set replaced), and the
    /// consumer should then clear its flags first: the list is then every
    /// transaction with a hit now. Hits of scan-owned canaries are left out
    /// (QA-2878).
    pub fn txns_hit_since(&self, cursor: HitCursor) -> HitsSince {
        let st = self.read();
        let reset = cursor.epoch != st.epoch;
        let from = if reset {
            0
        } else {
            cursor.next.min(st.hits.len())
        };
        let owned = st.scan_owned_ids();
        let mut seen = HashSet::new();
        let txns = st
            .hits
            .get(from..)
            .unwrap_or_default()
            .iter()
            .filter(|h| !owned.contains(&h.canary))
            .map(|h| h.txn)
            .filter(|t| seen.insert(*t))
            .collect();
        HitsSince {
            txns,
            reset,
            next: HitCursor {
                epoch: st.epoch,
                next: st.hits.len(),
            },
        }
    }
}

/// Where a follower of the hit list stands: a [`CanaryEngine::txns_hit_since`]
/// poll or a [`CanaryEngine::hits_since`] page (the entity graph, EG4).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct HitCursor {
    epoch: u64,
    next: usize,
}

/// What [`CanaryEngine::txns_hit_since`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HitsSince {
    /// Transactions with a new hit (all of them after a reset).
    pub txns: Vec<TransactionId>,
    /// Hits were dropped since the cursor: start over from `txns`.
    pub reset: bool,
    /// The cursor for the next poll.
    pub next: HitCursor,
}

impl State {
    /// Rebuilds `by_txn` after `hits` lost entries, and moves the epoch.
    /// The ids of the scan-owned canaries (the stored-input tracer's).
    fn scan_owned_ids(&self) -> HashSet<&CanaryId> {
        self.canaries
            .iter()
            .filter(|c| c.is_scan_owned())
            .map(|c| &c.id)
            .collect()
    }

    fn reindex(&mut self) {
        self.by_txn.clear();
        for (i, h) in self.hits.iter().enumerate() {
            self.by_txn.entry(h.txn).or_default().push(i);
        }
        self.epoch += 1;
    }
}

/// Tier 1: the engine is the store's per-insert observer, running its single
/// pass over each new row's raw request/response bytes.
impl InsertObserver for CanaryEngine {
    fn observe_insert(
        &self,
        id: HistoryId,
        source: &ToolSource,
        target: &crate::net::Target,
        request: &[u8],
        response: Option<&[u8]>,
    ) {
        let times = (None, Some(SystemTime::now()));
        self.scan_at(id, source, Some(target), times, request, response);
    }

    fn observe_insert_at(
        &self,
        id: HistoryId,
        source: &ToolSource,
        target: &crate::net::Target,
        started_ms: i64,
        request: &[u8],
        response: Option<&[u8]>,
    ) {
        let started = u64::try_from(started_ms)
            .ok()
            .and_then(|ms| SystemTime::UNIX_EPOCH.checked_add(Duration::from_millis(ms)));
        let times = (started, Some(SystemTime::now()));
        self.scan_at(id, source, Some(target), times, request, response);
    }
}

fn scan_side(
    st: &mut State,
    txn: TransactionId,
    source: &ToolSource,
    side: Side,
    bytes: &[u8],
    exchange: &mut dyn FnMut() -> HitExchange,
) -> usize {
    let matches = st.index.scan(bytes);
    if matches.is_empty() {
        return 0;
    }
    let mut added = 0;
    let scans: HashSet<CanaryId> = st
        .canaries
        .iter()
        .filter(|c| c.is_scan_owned())
        .map(|c| c.id.clone())
        .collect();
    for m in matches {
        // The index guarantees `canary`/`form` indices are in range and that a
        // label is carried alongside.
        let start = u32::try_from(m.start).unwrap_or(u32::MAX);
        let end = u32::try_from(m.end).unwrap_or(u32::MAX);
        let mut hit = CanaryHit {
            canary: m.canary,
            txn,
            source: source.clone(),
            side,
            form_index: m.form_index,
            form_label: m.form_label,
            byte_range: start..end,
            exchange: HitExchange::default(),
        };
        if st.seen.insert(hit.key()) {
            let at = st.hits.len();
            st.by_txn.entry(txn).or_default().push(at);
            // Read once per transaction, only when it hit at all.
            hit.exchange = exchange();
            st.user_hits += usize::from(!scans.contains(&hit.canary));
            st.hits.push(hit);
            added += 1;
        }
    }
    added
}

/// Filters for [`CanaryEngine::hits_matching`] — the Canary tab's live view.
#[derive(Debug, Clone, Default)]
pub struct HitQuery {
    /// Only this canary (`None` = all).
    pub canary: Option<CanaryId>,
    /// Only this surface (`None` = all).
    pub source: Option<ToolSource>,
    /// Only these form indices (empty = all forms shown).
    pub forms: Option<HashSet<usize>>,
}

impl HitQuery {
    fn matches(&self, hit: &CanaryHit) -> bool {
        if let Some(c) = &self.canary {
            if &hit.canary != c {
                return false;
            }
        }
        if let Some(s) = &self.source {
            if &hit.source != s {
                return false;
            }
        }
        if let Some(forms) = &self.forms {
            if !forms.contains(&hit.form_index) {
                return false;
            }
        }
        true
    }
}

/// Errors from the canary engine.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CanaryError {
    /// The system CSPRNG was unavailable when minting a token.
    #[error("no system randomness for a canary token")]
    NoRandomness,
    /// A token string was not a `cnry_<base62>` value.
    #[error("not a canary token")]
    BadToken,
}
