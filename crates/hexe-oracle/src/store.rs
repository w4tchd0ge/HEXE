//! Registrations and recorded interactions, bounded in every direction.
//!
//! - A **registration** maps a correlation id to a verifier of the client's
//!   key (never the key). Only hits whose payload belongs to a registered
//!   correlation id are kept, so a stranger spraying random labels at the
//!   server fills nothing. Registrations persist to `registrations.json`
//!   (0600) in the state directory, so a restart keeps them; a client that
//!   is not polled for `registration_ttl` is forgotten.
//! - **Interactions** live in memory, per client, in arrival order, each with
//!   a server-wide sequence number. A poll returns those after the client's
//!   cursor; the next poll's cursor acknowledges (deletes) what it saw, so an
//!   answer lost on the way back is delivered again. Interactions expire
//!   after `retention`; per-client, global-count and global-byte caps drop
//!   the oldest first. A restart loses undelivered interactions (documented).

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::correlate;

/// Store limits (from the config).
#[derive(Debug, Clone)]
pub struct Limits {
    /// How long an interaction is kept.
    pub retention: Duration,
    /// Most interactions kept per client.
    pub per_client: usize,
    /// Most interactions kept in all.
    pub total: usize,
    /// Most bytes of interaction data kept in all.
    pub total_bytes: usize,
    /// Most registrations.
    pub registrations: usize,
    /// A registration not polled for this long is forgotten.
    pub registration_ttl: Duration,
    /// Most interactions one poll returns.
    pub per_poll: usize,
    /// Most bytes one poll answer may take (estimated JSON size; the first
    /// interaction is always sent). Kept well under the hexe client's
    /// 16 MiB response cap, so a few large hits can never wedge a client
    /// whose every poll would otherwise be refused as too large.
    pub per_poll_bytes: usize,
}

/// Default of [`Limits::per_poll_bytes`].
pub const POLL_BYTES: usize = 8 << 20;

impl Default for Limits {
    fn default() -> Self {
        Self {
            retention: Duration::from_secs(24 * 3600),
            per_client: 1000,
            total: 100_000,
            total_bytes: 256 << 20,
            registrations: 10_000,
            registration_ttl: Duration::from_secs(30 * 24 * 3600),
            per_poll: 500,
            per_poll_bytes: POLL_BYTES,
        }
    }
}

/// Protocol-specific data of a recorded interaction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Details {
    /// A DNS query.
    Dns {
        /// The query type code.
        qtype: u16,
        /// The raw query packet (base64 on the wire).
        #[serde(with = "b64")]
        raw: Vec<u8>,
    },
    /// An HTTP(S) request.
    Http {
        /// Arrived over TLS.
        tls: bool,
        /// The raw request as received (capped).
        #[serde(with = "b64")]
        request: Vec<u8>,
        /// The raw response the server sent.
        #[serde(with = "b64")]
        response: Vec<u8>,
    },
    /// An SMTP session.
    Smtp {
        /// `none`, `starttls` or `implicit`.
        tls: String,
        /// The transcript (`C: …` / `S: …` lines, escaped).
        transcript: String,
    },
}

/// An upper bound of a stored interaction's size in a poll answer: base64
/// grows bytes by 4/3, JSON escaping a transcript by at most 2.
fn wire_estimate(size: usize) -> usize {
    size.saturating_mul(2).saturating_add(256)
}

impl Details {
    fn size(&self) -> usize {
        match self {
            Self::Dns { raw, .. } => raw.len() + 16,
            Self::Http {
                request, response, ..
            } => request.len() + response.len() + 16,
            Self::Smtp { transcript, .. } => transcript.len() + 16,
        }
    }
}

/// One recorded interaction as served to polls.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// `<boot>-<seq>`: unique per server run and stable across re-deliveries.
    pub id: String,
    /// The server-wide sequence number (the poll cursor).
    pub seq: u64,
    /// When the server saw it, ms since the Unix epoch.
    pub at_ms: u64,
    /// Source address.
    pub remote_ip: String,
    /// Source port.
    pub remote_port: u16,
    /// The name the hit was addressed to: the DNS question, the HTTP `Host`
    /// (else the TLS SNI), or the SMTP recipient domain. Presentation form.
    pub host: String,
    /// Protocol details.
    #[serde(flatten)]
    pub details: Details,
}

/// A hit before it is stored.
#[derive(Debug, Clone)]
pub struct Hit {
    /// When.
    pub at: SystemTime,
    /// Source.
    pub remote: std::net::SocketAddr,
    /// See [`Record::host`].
    pub host: String,
    /// Protocol details.
    pub details: Details,
}

/// What a registration attempt did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegisterOutcome {
    /// A new registration.
    Created,
    /// Already registered with the same key.
    Existing,
    /// The registration table is full.
    Full,
}

/// Why a poll was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PollError {
    /// No registration for the key's correlation id.
    Unknown,
}

/// One poll's answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PollAnswer {
    /// The server run id (a cursor from another run means "start over").
    pub boot: String,
    /// The interactions after the cursor, oldest first.
    pub interactions: Vec<Record>,
    /// The cursor to send next time.
    pub next: u64,
    /// More interactions are waiting (poll again).
    pub more: bool,
    /// Interactions dropped for this client by caps or expiry since the last
    /// poll.
    pub dropped: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Registration {
    /// SHA-256 verifier of the key (hex in the file).
    #[serde(with = "hex32")]
    verifier: [u8; 32],
    /// Last registration or poll, seconds since the epoch.
    last_seen: u64,
}

#[derive(Debug, Default)]
struct Client {
    items: VecDeque<(Record, usize)>,
    dropped: u64,
}

#[derive(Debug, Default)]
struct Inner {
    regs: HashMap<String, Registration>,
    clients: HashMap<String, Client>,
    next_seq: u64,
    count: usize,
    bytes: usize,
    /// Hits dropped because no client owned them (counted for the log).
    unowned: u64,
}

/// The store.
#[derive(Debug)]
pub struct Store {
    boot: String,
    limits: Limits,
    file: Option<PathBuf>,
    inner: Mutex<Inner>,
    /// Held while the registrations file is written: two writers shared one
    /// temporary file and could interleave into a corrupt file.
    save_lock: Mutex<()>,
}

fn now_secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn now_ms(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

impl Store {
    /// A store; registrations are loaded from (and saved to)
    /// `<state_dir>/registrations.json` when `state_dir` is set.
    pub fn new(boot: String, limits: Limits, state_dir: Option<PathBuf>) -> std::io::Result<Self> {
        let file = state_dir.map(|d| d.join("registrations.json"));
        let mut inner = Inner {
            next_seq: 1,
            ..Inner::default()
        };
        if let Some(path) = &file {
            match std::fs::read(path) {
                Ok(bytes) if bytes.len() <= 16 << 20 => {
                    match serde_json::from_slice::<HashMap<String, Registration>>(&bytes) {
                        Ok(regs) => {
                            inner.regs = regs
                                .into_iter()
                                .filter(|(k, _)| correlate::is_correlation_shape(k))
                                .take(limits.registrations)
                                .collect();
                        }
                        Err(e) => {
                            tracing::warn!(error = %e, "registrations file unreadable; starting empty");
                        }
                    }
                }
                Ok(_) => tracing::warn!("registrations file too large; starting empty"),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        Ok(Self {
            boot,
            limits,
            file,
            inner: Mutex::new(inner),
            save_lock: Mutex::new(()),
        })
    }

    /// The server run id.
    pub fn boot(&self) -> &str {
        &self.boot
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Registers `key` (idempotent).
    pub fn register(&self, key: &[u8; 32], now: SystemTime) -> RegisterOutcome {
        let corr = correlate::correlation_id(key);
        let verifier = correlate::verifier(key);
        let outcome = {
            let mut inner = self.lock();
            let full = inner.regs.len() >= self.limits.registrations;
            match inner.regs.get_mut(&corr) {
                Some(reg) if correlate::ct_eq(&reg.verifier, &verifier) => {
                    reg.last_seen = now_secs(now);
                    RegisterOutcome::Existing
                }
                // A different key with the same 96-bit correlation hash:
                // practically impossible; keep the first owner.
                Some(_) => RegisterOutcome::Full,
                None if full => RegisterOutcome::Full,
                None => {
                    inner.regs.insert(
                        corr,
                        Registration {
                            verifier,
                            last_seen: now_secs(now),
                        },
                    );
                    RegisterOutcome::Created
                }
            }
        };
        if outcome == RegisterOutcome::Created {
            self.save();
        }
        outcome
    }

    /// Forgets `key`'s registration and its interactions. `false` when the
    /// key was not registered.
    pub fn deregister(&self, key: &[u8; 32]) -> bool {
        let corr = correlate::correlation_id(key);
        let verifier = correlate::verifier(key);
        let removed = {
            let mut inner = self.lock();
            let owned = inner
                .regs
                .get(&corr)
                .is_some_and(|r| correlate::ct_eq(&r.verifier, &verifier));
            if owned {
                inner.regs.remove(&corr);
                if let Some(c) = inner.clients.remove(&corr) {
                    let bytes: usize = c.items.iter().map(|(_, s)| *s).sum();
                    inner.count = inner.count.saturating_sub(c.items.len());
                    inner.bytes = inner.bytes.saturating_sub(bytes);
                }
            }
            owned
        };
        if removed {
            self.save();
        }
        removed
    }

    /// The correlation id of `key` when it is registered; counts as contact,
    /// like a poll.
    pub fn client(&self, key: &[u8; 32], now: SystemTime) -> Option<String> {
        let corr = correlate::correlation_id(key);
        let verifier = correlate::verifier(key);
        let mut inner = self.lock();
        let reg = inner.regs.get_mut(&corr)?;
        if !correlate::ct_eq(&reg.verifier, &verifier) {
            return None;
        }
        reg.last_seen = now_secs(now);
        Some(corr)
    }

    /// Whether `corr` is a registered correlation id.
    pub fn is_registered(&self, corr: &str) -> bool {
        self.lock().regs.contains_key(corr)
    }

    /// The first of `candidates` that is registered.
    pub fn owner<'a>(&self, candidates: &'a [String]) -> Option<&'a str> {
        let inner = self.lock();
        candidates
            .iter()
            .find(|c| inner.regs.contains_key(c.as_str()))
            .map(String::as_str)
    }

    /// Records `hit` for the first registered correlation id among
    /// `candidates`. Returns the stored record's id, or `None` when no
    /// registered client owns it.
    pub fn record(&self, candidates: &[String], hit: Hit) -> Option<String> {
        let mut inner = self.lock();
        let Some(corr) = candidates
            .iter()
            .find(|c| inner.regs.contains_key(c.as_str()))
            .cloned()
        else {
            inner.unowned = inner.unowned.saturating_add(1);
            return None;
        };
        let seq = inner.next_seq;
        inner.next_seq = seq.saturating_add(1);
        let size = hit.details.size() + hit.host.len() + 64;
        let record = Record {
            id: format!("{}-{seq}", self.boot),
            seq,
            at_ms: now_ms(hit.at),
            remote_ip: hit.remote.ip().to_string(),
            remote_port: hit.remote.port(),
            host: hit.host,
            details: hit.details,
        };
        let id = record.id.clone();
        inner.count += 1;
        inner.bytes = inner.bytes.saturating_add(size);
        let per_client = self.limits.per_client.max(1);
        let client = inner.clients.entry(corr).or_default();
        client.items.push_back((record, size));
        let mut freed = (0usize, 0usize);
        while client.items.len() > per_client {
            if let Some((_, s)) = client.items.pop_front() {
                client.dropped += 1;
                freed.0 += 1;
                freed.1 += s;
            }
        }
        inner.count = inner.count.saturating_sub(freed.0);
        inner.bytes = inner.bytes.saturating_sub(freed.1);
        self.enforce_global(&mut inner);
        Some(id)
    }

    /// Drops the oldest interactions server-wide until the global caps hold.
    fn enforce_global(&self, inner: &mut Inner) {
        while inner.count > self.limits.total || inner.bytes > self.limits.total_bytes {
            // The client whose oldest item is the oldest overall.
            let victim = inner
                .clients
                .iter()
                .filter_map(|(k, c)| c.items.front().map(|(r, _)| (r.seq, k.clone())))
                .min();
            let Some((_, key)) = victim else {
                inner.count = 0;
                inner.bytes = 0;
                break;
            };
            if let Some(c) = inner.clients.get_mut(&key) {
                if let Some((_, s)) = c.items.pop_front() {
                    c.dropped += 1;
                    inner.count = inner.count.saturating_sub(1);
                    inner.bytes = inner.bytes.saturating_sub(s);
                }
            }
        }
    }

    /// Serves a poll for `key`: acknowledges everything up to `after` (when
    /// `boot` is this run's), then returns what follows.
    pub fn poll(
        &self,
        key: &[u8; 32],
        after: u64,
        boot: Option<&str>,
        now: SystemTime,
    ) -> Result<PollAnswer, PollError> {
        let corr = correlate::correlation_id(key);
        let verifier = correlate::verifier(key);
        let mut inner = self.lock();
        match inner.regs.get_mut(&corr) {
            Some(reg) if correlate::ct_eq(&reg.verifier, &verifier) => {
                reg.last_seen = now_secs(now);
            }
            _ => return Err(PollError::Unknown),
        }
        let same_run = boot.is_some_and(|b| b == self.boot);
        let after = if same_run { after } else { 0 };
        let per_poll = self.limits.per_poll.max(1);
        let client = inner.clients.entry(corr).or_default();
        let mut freed = (0usize, 0usize);
        while client.items.front().is_some_and(|(r, _)| r.seq <= after) {
            if let Some((_, s)) = client.items.pop_front() {
                freed.0 += 1;
                freed.1 += s;
            }
        }
        let mut budget = self.limits.per_poll_bytes;
        let mut interactions: Vec<Record> = Vec::new();
        for (r, size) in client.items.iter().take(per_poll) {
            let cost = wire_estimate(*size);
            if !interactions.is_empty() && cost > budget {
                break;
            }
            budget = budget.saturating_sub(cost);
            interactions.push(r.clone());
        }
        let more = client.items.len() > interactions.len();
        let next = interactions.last().map_or(after, |r| r.seq);
        let dropped = std::mem::take(&mut client.dropped);
        inner.count = inner.count.saturating_sub(freed.0);
        inner.bytes = inner.bytes.saturating_sub(freed.1);
        Ok(PollAnswer {
            boot: self.boot.clone(),
            interactions,
            next,
            more,
            dropped,
        })
    }

    /// Drops expired interactions and stale registrations. Returns how many
    /// interactions went.
    pub fn sweep(&self, now: SystemTime) -> usize {
        let cutoff_ms = now_ms(now)
            .saturating_sub(u64::try_from(self.limits.retention.as_millis()).unwrap_or(u64::MAX));
        let reg_cutoff = now_secs(now).saturating_sub(self.limits.registration_ttl.as_secs());
        let (expired, regs_changed) = {
            let mut inner = self.lock();
            let mut freed = (0usize, 0usize);
            for c in inner.clients.values_mut() {
                while c.items.front().is_some_and(|(r, _)| r.at_ms < cutoff_ms) {
                    if let Some((_, s)) = c.items.pop_front() {
                        c.dropped += 1;
                        freed.0 += 1;
                        freed.1 += s;
                    }
                }
            }
            inner.count = inner.count.saturating_sub(freed.0);
            inner.bytes = inner.bytes.saturating_sub(freed.1);
            let before = inner.regs.len();
            inner.regs.retain(|_, r| r.last_seen >= reg_cutoff);
            let changed = inner.regs.len() != before;
            let Inner { regs, clients, .. } = &mut *inner;
            clients.retain(|k, c| regs.contains_key(k) && !(c.items.is_empty() && c.dropped == 0));
            (freed.0, changed)
        };
        if regs_changed {
            self.save();
        }
        expired
    }

    /// Counters for the log: (registrations, interactions, bytes, unowned).
    pub fn stats(&self) -> (usize, usize, usize, u64) {
        let inner = self.lock();
        (inner.regs.len(), inner.count, inner.bytes, inner.unowned)
    }

    /// Writes the registrations file atomically, owner-only.
    fn save(&self) {
        let Some(path) = &self.file else {
            return;
        };
        // Taken before the snapshot, so the last writer also wrote the
        // newest state.
        let _saving = self.save_lock.lock().unwrap_or_else(|p| p.into_inner());
        let json = {
            let inner = self.lock();
            match serde_json::to_vec(&inner.regs) {
                Ok(j) => j,
                Err(e) => {
                    tracing::error!(error = %e, "registrations not serialisable");
                    return;
                }
            }
        };
        if let Err(e) = write_private(path, &json) {
            tracing::error!(error = %e, path = %path.display(), "registrations not saved");
        }
    }
}

/// Writes `bytes` to `path` via a 0600 temporary file and a rename.
pub fn write_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(0o600);
    }
    let mut f = opts.open(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, path)
}

/// Bytes as standard base64 in JSON.
pub(crate) mod b64 {
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine as _;
    use serde::de::Error as _;
    use serde::{Deserialize, Deserializer, Serializer};

    pub(crate) fn serialize<S: Serializer>(b: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&STANDARD.encode(b))
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let s = String::deserialize(d)?;
        STANDARD
            .decode(s.as_bytes())
            .map_err(|_| D::Error::custom("invalid base64"))
    }
}

mod hex32 {
    use serde::de::Error as _;
    use serde::{Deserialize, Deserializer, Serializer};
    use std::fmt::Write as _;

    pub(super) fn serialize<S: Serializer>(b: &[u8; 32], s: S) -> Result<S::Ok, S::Error> {
        let mut out = String::with_capacity(64);
        for x in b {
            let _ = write!(out, "{x:02x}");
        }
        s.serialize_str(&out)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 32], D::Error> {
        let s = String::deserialize(d)?;
        if s.len() != 64 || !s.is_ascii() {
            return Err(D::Error::custom("verifier must be 64 hex chars"));
        }
        let mut out = [0u8; 32];
        for (i, o) in out.iter_mut().enumerate() {
            let pair = s.get(i * 2..i * 2 + 2).unwrap_or("zz");
            *o = u8::from_str_radix(pair, 16).map_err(|_| D::Error::custom("bad hex"))?;
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn hit(n: u8) -> Hit {
        Hit {
            at: SystemTime::now(),
            remote: "192.0.2.1:5353".parse().unwrap(),
            host: format!("h{n}"),
            details: Details::Dns {
                qtype: 1,
                raw: vec![n; 10],
            },
        }
    }

    fn store(limits: Limits) -> Store {
        Store::new("b00t".into(), limits, None).unwrap()
    }

    #[test]
    fn only_registered_clients_collect_and_polls_ack() {
        let s = store(Limits::default());
        let key = [1u8; 32];
        let corr = correlate::correlation_id(&key);
        assert!(s.record(std::slice::from_ref(&corr), hit(1)).is_none());
        assert_eq!(
            s.register(&key, SystemTime::now()),
            RegisterOutcome::Created
        );
        assert_eq!(
            s.register(&key, SystemTime::now()),
            RegisterOutcome::Existing
        );
        let other = vec!["0".repeat(20), corr.clone()];
        assert!(s.record(&other, hit(2)).is_some());
        assert!(s.record(std::slice::from_ref(&corr), hit(3)).is_some());

        let a = s.poll(&key, 0, None, SystemTime::now()).unwrap();
        assert_eq!(a.interactions.len(), 2);
        assert_eq!(a.boot, "b00t");
        // Not acknowledged yet: a repeat poll sees them again.
        let again = s.poll(&key, 0, Some("b00t"), SystemTime::now()).unwrap();
        assert_eq!(again.interactions, a.interactions);
        let done = s
            .poll(&key, a.next, Some("b00t"), SystemTime::now())
            .unwrap();
        assert!(done.interactions.is_empty());
        assert_eq!(s.stats().1, 0);
        // A wrong key polls nothing.
        assert_eq!(
            s.poll(&[2u8; 32], 0, None, SystemTime::now()),
            Err(PollError::Unknown)
        );
    }

    #[test]
    fn a_cursor_from_another_run_starts_over() {
        let s = store(Limits::default());
        let key = [1u8; 32];
        s.register(&key, SystemTime::now());
        let corr = vec![correlate::correlation_id(&key)];
        s.record(&corr, hit(1));
        let a = s.poll(&key, 99, Some("old"), SystemTime::now()).unwrap();
        assert_eq!(a.interactions.len(), 1);
    }

    #[test]
    fn caps_drop_oldest_and_count() {
        let s = store(Limits {
            per_client: 3,
            total: 4,
            per_poll: 2,
            ..Limits::default()
        });
        let (k1, k2) = ([1u8; 32], [2u8; 32]);
        s.register(&k1, SystemTime::now());
        s.register(&k2, SystemTime::now());
        let c1 = vec![correlate::correlation_id(&k1)];
        let c2 = vec![correlate::correlation_id(&k2)];
        for n in 0..5 {
            s.record(&c1, hit(n));
        }
        let a = s.poll(&k1, 0, None, SystemTime::now()).unwrap();
        assert_eq!(a.dropped, 2);
        assert!(a.more);
        assert_eq!(a.interactions.len(), 2);
        assert_eq!(a.interactions[0].host, "h2");
        for n in 0..3 {
            s.record(&c2, hit(n));
        }
        assert!(s.stats().1 <= 4);
    }

    // Regression (K3 review): a poll answer had no byte bound, so a few
    // 1 MiB hits on a (public) payload host made every answer larger than
    // the client's 16 MiB cap; nothing was ever acknowledged again.
    #[test]
    fn a_poll_answer_stays_within_its_byte_budget() {
        let s = store(Limits {
            per_poll_bytes: 3 << 20,
            ..Limits::default()
        });
        let k = [6u8; 32];
        s.register(&k, SystemTime::now());
        let c = vec![correlate::correlation_id(&k)];
        let big = |n: u8| Hit {
            details: Details::Http {
                tls: false,
                request: vec![n; 1 << 20],
                response: Vec::new(),
            },
            ..hit(n)
        };
        for n in 0..5 {
            s.record(&c, big(n));
        }
        let mut seen = 0;
        let mut after = 0;
        for _ in 0..10 {
            let a = s.poll(&k, after, Some("b00t"), SystemTime::now()).unwrap();
            let json = serde_json::to_vec(&a).unwrap();
            assert!(json.len() <= 3 << 20, "{} bytes", json.len());
            seen += a.interactions.len();
            after = a.next;
            if !a.more {
                break;
            }
        }
        assert_eq!(seen, 5, "every hit is still delivered, a page at a time");

        // A single hit over the budget is still sent on its own.
        let s = store(Limits {
            per_poll_bytes: 1024,
            ..Limits::default()
        });
        s.register(&k, SystemTime::now());
        s.record(&c, big(1));
        s.record(&c, big(2));
        let a = s.poll(&k, 0, None, SystemTime::now()).unwrap();
        assert_eq!(a.interactions.len(), 1);
        assert!(a.more);
    }

    #[test]
    fn byte_cap_holds() {
        let s = store(Limits {
            total_bytes: 400,
            ..Limits::default()
        });
        let k = [3u8; 32];
        s.register(&k, SystemTime::now());
        let c = vec![correlate::correlation_id(&k)];
        for n in 0..50 {
            s.record(&c, hit(n));
        }
        assert!(s.stats().2 <= 400);
    }

    #[test]
    fn sweep_expires_old_hits_and_stale_registrations() {
        let s = store(Limits {
            retention: Duration::from_secs(60),
            registration_ttl: Duration::from_secs(3600),
            ..Limits::default()
        });
        let k = [4u8; 32];
        s.register(&k, SystemTime::now());
        let c = vec![correlate::correlation_id(&k)];
        let mut old = hit(1);
        old.at = SystemTime::now() - Duration::from_secs(120);
        s.record(&c, old);
        s.record(&c, hit(2));
        assert_eq!(s.sweep(SystemTime::now()), 1);
        assert_eq!(s.stats().1, 1);
        s.sweep(SystemTime::now() + Duration::from_secs(7200));
        assert!(!s.is_registered(&c[0]));
    }

    // Regression (K3 review): concurrent saves shared one temporary file
    // and could leave a corrupt registrations file (lost on restart).
    #[test]
    fn concurrent_registrations_all_reach_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let s = std::sync::Arc::new(
            Store::new("a".into(), Limits::default(), Some(dir.path().into())).unwrap(),
        );
        let threads: Vec<_> = (0..8u8)
            .map(|t| {
                let s = s.clone();
                std::thread::spawn(move || {
                    for i in 0..25u8 {
                        let mut k = [t; 32];
                        k[1] = i;
                        s.register(&k, SystemTime::now());
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        let reloaded = Store::new("b".into(), Limits::default(), Some(dir.path().into())).unwrap();
        assert_eq!(reloaded.stats().0, 200);
    }

    #[test]
    fn registrations_persist_owner_only() {
        let dir = tempfile::tempdir().unwrap();
        let k = [5u8; 32];
        {
            let s = Store::new("a".into(), Limits::default(), Some(dir.path().into())).unwrap();
            s.register(&k, SystemTime::now());
        }
        let path = dir.path().join("registrations.json");
        let text = std::fs::read_to_string(&path).unwrap();
        // The key never reaches the disk; only its verifier does.
        let b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, k);
        assert!(!text.contains(&b64));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let s = Store::new("b".into(), Limits::default(), Some(dir.path().into())).unwrap();
        assert!(s.is_registered(&correlate::correlation_id(&k)));
        assert!(s.deregister(&k));
        assert!(!s.deregister(&k));
        // A corrupt file starts empty rather than failing.
        std::fs::write(&path, b"{not json").unwrap();
        let s = Store::new("c".into(), Limits::default(), Some(dir.path().into())).unwrap();
        assert_eq!(s.stats().0, 0);
    }
}
