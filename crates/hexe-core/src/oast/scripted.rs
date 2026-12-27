//! The scripted Oracle backend (PC7, `docs/arch/plugin-contributions.md`
//! §6.9): an [`OastBackend`] for a provider written as a plugin script.
//!
//! The script supplies four pure functions ([`ScriptedProvider`]); this
//! adapter owns everything else, so the script never sees a secret key,
//! holds a socket or decides what counts as an interaction:
//!
//! - the **secret key** and the correlation id derived from it (the script
//!   sees only the correlation id, `session.public_id`, which every
//!   payload carries in the clear anyway);
//! - **payloads**: `payload(session, id)` is asked **once** per client, for
//!   the correlation id, and must answer `<id>.<domain>`; HEXE then mints
//!   `<payload label>.<domain>` locally, so inserting a payload never runs
//!   script code or touches the network;
//! - **I/O**: `register` and `poll` return requests that HEXE sends through
//!   the plugin's [`Fetcher`] (granted hosts only, out of scope, bounded);
//! - **validation** of what `parse` returns: at most
//!   [`MAX_INTERACTIONS_PER_POLL`] entries a poll (the rest counted),
//!   entries whose payload is not one of this client's dropped and counted
//!   (`foreign`), unreadable ones dropped and counted (`malformed`), raw
//!   content cut to [`MAX_RAW_BYTES`], timestamps clamped to the present.
//!
//! Script calls run on the blocking pool under the plugin's Rhai budget;
//! a script error or panic stops Oracle with the reason, never the engine.

use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use super::{
    BackendState, BackendStatus, BoxFuture, ClientState, CorrelationId, CustomDataPlacement,
    DnsDetails, DnsQueryType, HttpDetails, HttpProtocol, IdGenerator, Interaction,
    InteractionBuffer, InteractionFilter, InteractionId, InteractionKind, OastBackend, OastClient,
    OastError, Payload, PayloadOptions, SecretKey, ServerLocation, SmtpDetails, SmtpProtocol,
};
use crate::http::HttpMessage;
use crate::plugin::fetch::{FetchError, FetchRequest, FetchResponse, Fetcher};

/// Most interactions taken from one `parse` answer.
pub const MAX_INTERACTIONS_PER_POLL: usize = 1000;
/// Most bytes of one interaction's raw content.
pub const MAX_RAW_BYTES: usize = 64 << 10;
/// How far in the future a timestamp may lie before it is clamped.
const FUTURE_SKEW: Duration = Duration::from_secs(60);

/// What the script knows about the client: only public things.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptSession {
    /// The correlation id (every payload starts with it).
    pub public_id: String,
}

/// One entry of a `parse` answer, before validation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScriptInteraction {
    /// Text holding the payload (its label or the whole host name).
    pub id: String,
    /// `dns`, `http`, `https`, `smtp` or `smtps`.
    pub protocol: String,
    /// The source address (`ip` or `ip:port`).
    pub remote: String,
    /// When the server saw it, Unix seconds.
    pub at: i64,
    /// The raw query, request or transcript.
    pub raw: Vec<u8>,
}

/// What a `parse` answer held: the entries read (at most
/// [`MAX_INTERACTIONS_PER_POLL`]) and how many the script returned.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedPoll {
    /// The entries read.
    pub entries: Vec<ScriptInteraction>,
    /// How many entries the answer had.
    pub total: usize,
    /// The script read only this many bytes of the answer's body (its
    /// string budget): interactions past the cut may be missing.
    pub cut_at: Option<usize>,
}

/// The script side of a provider: pure functions, no I/O. Each call may
/// take up to the plugin's script budget; `Err` is one line of text.
pub trait ScriptedProvider: Send + Sync {
    /// `oracle_register`: the request that registers the client, if any.
    fn register(&self, session: &ScriptSession) -> Result<Option<FetchRequest>, String>;
    /// `oracle_payload`: the host name for correlation id `id`.
    fn payload(&self, session: &ScriptSession, id: &str) -> Result<String, String>;
    /// `oracle_poll`: the request that fetches new interactions.
    fn poll(&self, session: &ScriptSession) -> Result<FetchRequest, String>;
    /// `oracle_parse`: the interactions in a poll's answer.
    fn parse(
        &self,
        session: &ScriptSession,
        response: &FetchResponse,
    ) -> Result<ParsedPoll, String>;
}

/// Says whether the provider may still run (`Err`: why not, e.g. its
/// plugin was unloaded or its grant revoked).
pub type LiveCheck = Arc<dyn Fn() -> Result<(), String> + Send + Sync>;

/// Tells the user something about a running provider (one line of plain
/// text, e.g. that an answer was cut and interactions may be missing).
pub type ProviderNotice = Arc<dyn Fn(&str) + Send + Sync>;

/// Counters of what the adapter dropped.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ScriptedStats {
    /// Entries whose payload is not this client's.
    pub foreign: u64,
    /// Entries that could not be read.
    pub malformed: u64,
    /// Entries past [`MAX_INTERACTIONS_PER_POLL`].
    pub over_cap: u64,
}

#[derive(Default)]
struct Stats {
    foreign: AtomicU64,
    malformed: AtomicU64,
    over_cap: AtomicU64,
}

struct Inner {
    plugin_id: String,
    name: String,
    provider: Arc<dyn ScriptedProvider>,
    fetcher: Fetcher,
    live: LiveCheck,
    notice: Option<ProviderNotice>,
    stats: Stats,
}

/// The backend of one scripted provider.
#[derive(Clone)]
pub struct ScriptedBackend {
    inner: Arc<Inner>,
}

impl fmt::Debug for ScriptedBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScriptedBackend")
            .field("plugin", &self.inner.plugin_id)
            .field("name", &self.inner.name)
            .finish_non_exhaustive()
    }
}

/// Runs a script call on the blocking pool, contained.
async fn run_script<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, OastError> {
    let joined = tokio::task::spawn_blocking(move || crate::contain::contained(f)).await;
    match joined {
        Ok(Ok(Ok(v))) => Ok(v),
        Ok(Ok(Err(e))) | Ok(Err(e)) => Err(OastError::Protocol(format!("provider script: {e}"))),
        Err(_) => Err(OastError::Protocol("provider script did not finish".into())),
    }
}

impl ScriptedBackend {
    /// The backend of provider `name` of plugin `plugin_id`.
    pub fn new(
        plugin_id: impl Into<String>,
        name: impl Into<String>,
        provider: Arc<dyn ScriptedProvider>,
        fetcher: Fetcher,
        live: LiveCheck,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                plugin_id: plugin_id.into(),
                name: name.into(),
                provider,
                fetcher,
                live,
                notice: None,
                stats: Stats::default(),
            }),
        }
    }

    /// Tells the user through `notice` (a cut answer); built before the
    /// first client, so every client shares it.
    #[must_use]
    pub fn with_notice(mut self, notice: Option<ProviderNotice>) -> Self {
        if let Some(inner) = Arc::get_mut(&mut self.inner) {
            inner.notice = notice;
        }
        self
    }

    /// What was dropped so far, over every client of this backend.
    pub fn stats(&self) -> ScriptedStats {
        let s = &self.inner.stats;
        ScriptedStats {
            foreign: s.foreign.load(Ordering::Relaxed),
            malformed: s.malformed.load(Ordering::Relaxed),
            over_cap: s.over_cap.load(Ordering::Relaxed),
        }
    }

    fn live(&self) -> Result<(), OastError> {
        (self.inner.live)().map_err(OastError::Config)
    }

    /// Asks the script for the payload domain of `key`'s client.
    async fn domain(&self, session: &ScriptSession) -> Result<ServerLocation, OastError> {
        let provider = Arc::clone(&self.inner.provider);
        let s = session.clone();
        let host = run_script(move || provider.payload(&s, &s.public_id)).await?;
        payload_domain(&host, &session.public_id).map(|d| ServerLocation::new(&d))
    }

    /// A client of `key`; `register` asks the server first.
    async fn client(
        &self,
        key: SecretKey,
        register: bool,
        saved_domain: Option<&str>,
    ) -> Result<ScriptedClient, OastError> {
        self.live()?;
        let correlation = key.correlation_id();
        let session = ScriptSession {
            public_id: correlation.as_str().to_owned(),
        };
        let domain = self.domain(&session).await?;
        if let Some(saved) = saved_domain {
            if saved != domain.address {
                return Err(OastError::StateMismatch(format!(
                    "the provider now names {}, the saved client {saved}",
                    domain.address
                )));
            }
        }
        if register {
            let provider = Arc::clone(&self.inner.provider);
            let s = session.clone();
            if let Some(request) = run_script(move || provider.register(&s)).await? {
                let reply = self
                    .inner
                    .fetcher
                    .fetch(&request)
                    .await
                    .map_err(fetch_error)?;
                if !(200..300).contains(&reply.status) {
                    return Err(match reply.status {
                        401 | 403 => OastError::Unauthorized(format!(
                            "registration answered {}",
                            reply.status
                        )),
                        _ => OastError::Unreachable(format!(
                            "registration answered {}",
                            reply.status
                        )),
                    });
                }
            }
        }
        Ok(ScriptedClient {
            ids: IdGenerator::new(correlation.clone())?,
            correlation,
            key,
            session,
            domain,
            backend: self.clone(),
            buffer: InteractionBuffer::new(),
            status: Mutex::new(BackendStatus::Ok),
            fetch_lock: tokio::sync::Mutex::new(()),
            cut_told: AtomicBool::new(false),
        })
    }
}

/// What the user is told when a provider's answer was cut at `max` bytes.
pub fn cut_text(plugin_id: &str, max: usize) -> String {
    format!(
        "◇ {plugin_id}: provider answer over {} KiB, interactions may be missing",
        max.div_ceil(1024)
    )
}

/// A fetch failure as an Oracle error: refusals are permanent
/// (configuration), the rest transport.
fn fetch_error(e: FetchError) -> OastError {
    if e.is_refusal() && e != FetchError::RateLimited {
        OastError::Config(e.to_string())
    } else {
        OastError::Unreachable(e.to_string())
    }
}

/// The domain in `host`, which must be `<id>.<domain>` (case and a
/// trailing dot ignored) with a plain DNS name for `<domain>`.
fn payload_domain(host: &str, id: &str) -> Result<String, OastError> {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    let bad = || {
        OastError::Protocol(
            "oracle_payload must answer \"<id>.<domain>\" with a plain host name".into(),
        )
    };
    let domain = host
        .strip_prefix(id)
        .and_then(|d| d.strip_prefix('.'))
        .ok_or_else(bad)?;
    let plain = !domain.is_empty()
        && domain.len() <= 200
        && domain.split('.').all(|l| {
            (1..=63).contains(&l.len())
                && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                && !l.starts_with('-')
                && !l.ends_with('-')
        });
    if plain {
        Ok(domain.to_owned())
    } else {
        Err(bad())
    }
}

impl OastBackend for ScriptedBackend {
    fn create_client(&self) -> BoxFuture<'_, Result<Box<dyn OastClient>, OastError>> {
        Box::pin(async move {
            let key = SecretKey::generate()?;
            Ok(Box::new(self.client(key, true, None).await?) as Box<dyn OastClient>)
        })
    }

    fn restore_client(
        &self,
        state: ClientState,
    ) -> BoxFuture<'_, Result<Box<dyn OastClient>, OastError>> {
        Box::pin(async move {
            let ClientState { key, backend } = state;
            let BackendState::Plugin {
                plugin,
                name,
                domain,
            } = backend
            else {
                return Err(OastError::StateMismatch(format!(
                    "state is for the {} backend, not a plugin provider",
                    backend.name()
                )));
            };
            if plugin != self.inner.plugin_id || name != self.inner.name {
                return Err(OastError::StateMismatch(format!(
                    "client was made by provider {plugin}/{name}, not {}/{}",
                    self.inner.plugin_id, self.inner.name
                )));
            }
            Ok(Box::new(self.client(key, false, Some(&domain)).await?) as Box<dyn OastClient>)
        })
    }
}

/// A client of a scripted provider.
pub struct ScriptedClient {
    ids: IdGenerator,
    correlation: CorrelationId,
    key: SecretKey,
    session: ScriptSession,
    domain: ServerLocation,
    backend: ScriptedBackend,
    buffer: InteractionBuffer,
    status: Mutex<BackendStatus>,
    fetch_lock: tokio::sync::Mutex<()>,
    /// Whether the user was told the answers are cut (once until an answer
    /// fits again, not every poll).
    cut_told: AtomicBool,
}

impl fmt::Debug for ScriptedClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScriptedClient")
            .field("backend", &self.backend)
            .field("domain", &self.domain)
            .finish_non_exhaustive()
    }
}

impl ScriptedClient {
    fn set_status(&self, new: BackendStatus) {
        let mut status = self.status.lock().unwrap_or_else(PoisonError::into_inner);
        if let (
            BackendStatus::Unreachable { since, .. },
            BackendStatus::Unreachable { error, .. },
        ) = (&*status, &new)
        {
            *status = BackendStatus::Unreachable {
                since: *since,
                error: error.clone(),
            };
            return;
        }
        *status = new;
    }

    /// Tells the user once when the script saw only `cut_at` bytes of an
    /// answer (interactions past the cut may be missing), and again after
    /// an answer that fitted.
    fn note_cut(&self, cut_at: Option<usize>) {
        let inner = &self.backend.inner;
        let Some(max) = cut_at else {
            self.cut_told.store(false, Ordering::Relaxed);
            return;
        };
        tracing::warn!(
            target: "hexe::oast",
            plugin = %inner.plugin_id,
            max,
            "oracle provider answer cut to the script's string budget"
        );
        if self.cut_told.swap(true, Ordering::Relaxed) {
            return;
        }
        if let Some(notice) = &inner.notice {
            notice(&cut_text(&inner.plugin_id, max));
        }
    }

    async fn fetch(&self) -> Result<(), OastError> {
        let _guard = self.fetch_lock.lock().await;
        let result = self.fetch_locked().await;
        if let Err(e) = &result {
            self.set_status(BackendStatus::Unreachable {
                since: SystemTime::now(),
                error: e.to_string(),
            });
        }
        result
    }

    async fn fetch_locked(&self) -> Result<(), OastError> {
        let inner = &self.backend.inner;
        self.backend.live()?;
        let provider = Arc::clone(&inner.provider);
        let s = self.session.clone();
        let request = run_script(move || provider.poll(&s)).await?;
        let reply = match inner.fetcher.fetch(&request).await {
            Ok(r) => r,
            Err(e) => {
                return match fetch_error(e) {
                    OastError::Unreachable(m) => {
                        self.set_status(BackendStatus::Unreachable {
                            since: SystemTime::now(),
                            error: m,
                        });
                        Ok(())
                    }
                    other => Err(other),
                }
            }
        };
        if reply.status == 429 || reply.status >= 500 {
            self.set_status(BackendStatus::Unreachable {
                since: SystemTime::now(),
                error: format!("the provider's server answered {}", reply.status),
            });
            return Ok(());
        }
        let provider = Arc::clone(&inner.provider);
        let s = self.session.clone();
        let parsed = run_script(move || provider.parse(&s, &reply)).await?;
        self.note_cut(parsed.cut_at);
        let checked = validate(
            parsed,
            &self.correlation,
            &self.domain,
            &inner.plugin_id,
            SystemTime::now(),
        );
        let stats = &inner.stats;
        stats.foreign.fetch_add(checked.foreign, Ordering::Relaxed);
        stats
            .malformed
            .fetch_add(checked.malformed, Ordering::Relaxed);
        stats
            .over_cap
            .fetch_add(checked.over_cap, Ordering::Relaxed);
        if checked.foreign + checked.malformed + checked.over_cap > 0 {
            tracing::warn!(
                target: "hexe::oast",
                plugin = %inner.plugin_id,
                foreign = checked.foreign,
                malformed = checked.malformed,
                over_cap = checked.over_cap,
                "oracle provider answer: entries dropped"
            );
        }
        self.buffer.extend(checked.interactions);
        self.set_status(BackendStatus::Ok);
        Ok(())
    }
}

impl OastClient for ScriptedClient {
    fn generate_payload(
        &self,
        custom_data: Option<&str>,
        opts: PayloadOptions,
    ) -> Result<Payload, OastError> {
        let server = (!opts.without_server_location).then(|| self.domain.clone());
        let custom = super::validate_custom_data(custom_data)?;
        Ok(
            Payload::new(self.ids.next_id()?, custom.as_deref(), server)?
                .with_placement(CustomDataPlacement::Suffix),
        )
    }

    fn poll(&self) -> BoxFuture<'_, Result<Vec<Interaction>, OastError>> {
        Box::pin(async move {
            self.fetch().await?;
            Ok(self.buffer.drain_all())
        })
    }

    fn interactions<'a>(
        &'a self,
        filter: &'a InteractionFilter,
    ) -> BoxFuture<'a, Result<Vec<Interaction>, OastError>> {
        Box::pin(async move {
            self.fetch().await?;
            Ok(self.buffer.drain_matching(filter))
        })
    }

    fn server(&self) -> Option<ServerLocation> {
        Some(self.domain.clone())
    }

    fn secret_key(&self) -> &SecretKey {
        &self.key
    }

    fn state(&self) -> ClientState {
        ClientState {
            key: self.key.clone(),
            backend: BackendState::Plugin {
                plugin: self.backend.inner.plugin_id.clone(),
                name: self.backend.inner.name.clone(),
                domain: self.domain.address.clone(),
            },
        }
    }

    fn status(&self) -> BackendStatus {
        self.status
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// What [`validate`] kept and dropped.
#[derive(Debug, Default)]
pub struct Checked {
    /// The interactions kept.
    pub interactions: Vec<Interaction>,
    /// Dropped: not this client's payload.
    pub foreign: u64,
    /// Dropped: unreadable.
    pub malformed: u64,
    /// Dropped: past the per-poll cap.
    pub over_cap: u64,
}

/// Validates a `parse` answer against this client (see the module docs).
pub fn validate(
    parsed: ParsedPoll,
    correlation: &CorrelationId,
    domain: &ServerLocation,
    plugin_id: &str,
    now: SystemTime,
) -> Checked {
    let mut out = Checked {
        over_cap: parsed
            .total
            .max(parsed.entries.len())
            .saturating_sub(MAX_INTERACTIONS_PER_POLL) as u64,
        ..Checked::default()
    };
    for entry in parsed.entries.into_iter().take(MAX_INTERACTIONS_PER_POLL) {
        match one(entry, correlation, domain, plugin_id, now) {
            Ok(i) => out.interactions.push(i),
            Err(Drop::Foreign) => out.foreign += 1,
            Err(Drop::Malformed) => out.malformed += 1,
        }
    }
    out
}

enum Drop {
    Foreign,
    Malformed,
}

fn one(
    mut e: ScriptInteraction,
    correlation: &CorrelationId,
    domain: &ServerLocation,
    plugin_id: &str,
    now: SystemTime,
) -> Result<Interaction, Drop> {
    if e.id.len() > 512 {
        return Err(Drop::Malformed);
    }
    let (payload_id, custom_data) = Payload::parse_from_host(&e.id, &domain.address)
        .filter(|(id, _)| id.belongs_to(correlation))
        .or_else(|| {
            e.id.split(|c: char| !c.is_ascii_alphanumeric())
                .filter_map(Payload::parse_label)
                .find(|(id, _)| id.belongs_to(correlation))
        })
        .ok_or(Drop::Foreign)?;
    let (client_ip, client_port) = match e.remote.trim().parse::<SocketAddr>() {
        Ok(sa) => (sa.ip(), sa.port()),
        Err(_) => (
            e.remote
                .trim()
                .parse::<IpAddr>()
                .map_err(|_| Drop::Malformed)?,
            0,
        ),
    };
    let stamp = u64::try_from(e.at)
        .ok()
        .filter(|s| *s > 0)
        .and_then(|s| UNIX_EPOCH.checked_add(Duration::from_secs(s)));
    let at = stamp.unwrap_or(UNIX_EPOCH).min(now + FUTURE_SKEW);
    e.raw.truncate(MAX_RAW_BYTES);
    let protocol = e.protocol.to_ascii_lowercase();
    // A stable id: the same entry polled twice is one interaction.
    let mut h = Sha256::new();
    for part in [
        plugin_id.as_bytes(),
        payload_id.as_str().as_bytes(),
        protocol.as_bytes(),
        e.remote.as_bytes(),
        &e.at.to_be_bytes(),
        &e.raw,
    ] {
        h.update((part.len() as u64).to_be_bytes());
        h.update(part);
    }
    let digest = h.finalize();
    let id = digest
        .iter()
        .take(12)
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let (mut dns, mut http, mut smtp) = (None, None, None);
    let kind = match protocol.as_str() {
        "dns" => {
            dns = Some(DnsDetails {
                qtype: DnsQueryType::from_code(0),
                raw_query: e.raw,
            });
            InteractionKind::Dns
        }
        "http" | "https" => {
            http = Some(HttpDetails {
                protocol: if protocol == "https" {
                    HttpProtocol::Https
                } else {
                    HttpProtocol::Http
                },
                request: HttpMessage::request(e.raw),
                response: None,
            });
            InteractionKind::Http
        }
        "smtp" | "smtps" => {
            smtp = Some(SmtpDetails {
                protocol: if protocol == "smtps" {
                    SmtpProtocol::Smtps
                } else {
                    SmtpProtocol::Smtp
                },
                conversation: String::from_utf8_lossy(&e.raw).into_owned(),
            });
            InteractionKind::Smtp
        }
        _ => return Err(Drop::Malformed),
    };
    Ok(Interaction {
        no_server_time: stamp != Some(at),
        id: InteractionId::new(format!("p-{id}")),
        kind,
        at,
        client_ip,
        client_port,
        dns,
        http,
        smtp,
        payload_id,
        custom_data,
        server: Some(domain.clone()),
        provider: Some(plugin_id.to_owned()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (CorrelationId, ServerLocation, String) {
        let key = SecretKey::generate().unwrap();
        let corr = key.correlation_id();
        let label = IdGenerator::new(corr.clone())
            .unwrap()
            .next_id()
            .unwrap()
            .as_str()
            .to_owned();
        (corr, ServerLocation::new("oast.acme.example"), label)
    }

    fn entry(id: &str) -> ScriptInteraction {
        ScriptInteraction {
            id: id.into(),
            protocol: "http".into(),
            remote: "203.0.113.9:4444".into(),
            at: 1_700_000_000,
            raw: b"GET / HTTP/1.1\r\n\r\n".to_vec(),
        }
    }

    #[test]
    fn forged_oversized_and_unreadable_entries_are_dropped_and_counted() {
        let (corr, domain, label) = setup();
        let (other, _, foreign_label) = setup();
        assert_ne!(other, corr);
        let mut far_future = entry(&format!("{label}.oast.acme.example"));
        far_future.at = i64::MAX;
        let mut big = entry(&label);
        big.raw = vec![b'a'; MAX_RAW_BYTES * 2];
        let mut bad_ip = entry(&label);
        bad_ip.remote = "not an ip".into();
        let mut bad_proto = entry(&label);
        bad_proto.protocol = "gopher".into();
        let parsed = ParsedPoll {
            entries: vec![
                far_future,
                big,
                entry(&foreign_label),
                entry("nothing here"),
                bad_ip,
                bad_proto,
            ],
            total: 6,
            cut_at: None,
        };
        let now = SystemTime::now();
        let c = validate(parsed, &corr, &domain, "acme.oast", now);
        assert_eq!(c.interactions.len(), 2);
        assert_eq!((c.foreign, c.malformed, c.over_cap), (2, 2, 0));
        assert!(c.interactions[0].at <= now + FUTURE_SKEW);
        assert_eq!(c.interactions[0].client_port, 4444);
        assert_eq!(c.interactions[0].provider.as_deref(), Some("acme.oast"));
        let raw = c.interactions[1].http.as_ref().unwrap().request.as_bytes();
        assert_eq!(raw.len(), MAX_RAW_BYTES);
    }

    #[test]
    fn the_cap_per_poll_holds_and_ids_are_stable() {
        let (corr, domain, label) = setup();
        let parsed = ParsedPoll {
            entries: (0..MAX_INTERACTIONS_PER_POLL + 5)
                .map(|_| entry(&label))
                .collect(),
            total: MAX_INTERACTIONS_PER_POLL + 500,
            cut_at: None,
        };
        let c = validate(parsed, &corr, &domain, "p", SystemTime::now());
        assert_eq!(c.interactions.len(), MAX_INTERACTIONS_PER_POLL);
        assert_eq!(c.over_cap, 500);
        assert_eq!(c.interactions[0].id, c.interactions[1].id);
    }

    #[test]
    fn the_payload_answer_must_name_the_id_and_a_plain_domain() {
        assert_eq!(
            payload_domain("ABC.Oast.Acme.Example.", "abc").unwrap(),
            "oast.acme.example"
        );
        for bad in [
            "abc",
            "xyz.oast.example",
            "abc.",
            "abc.a b",
            "abc.-x.example",
            "abc..x",
        ] {
            assert!(payload_domain(bad, "abc").is_err(), "{bad}");
        }
    }

    proptest::proptest! {
        #[test]
        fn any_parse_answer_never_panics(
            id in ".{0,80}",
            protocol in "(dns|http|https|smtp|smtps|.{0,6})",
            remote in ".{0,40}",
            at in proptest::num::i64::ANY,
            raw in proptest::collection::vec(proptest::num::u8::ANY, 0..256),
            total in 0usize..5000,
        ) {
            let (corr, domain, _) = setup();
            let parsed = ParsedPoll {
                entries: vec![ScriptInteraction { id, protocol, remote, at, raw }],
                total,
                cut_at: None,
            };
            let c = validate(parsed, &corr, &domain, "p", SystemTime::now());
            proptest::prop_assert!(c.interactions.len() <= 1);
        }
    }
}
