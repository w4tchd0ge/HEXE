//! A fully in-process OAST backend for tests, demos, and K4/K5 development.
//!
//! [`MemoryBackend`] plays the server: [`record`](MemoryBackend::record)
//! files an interaction under the correlation prefix of its payload id, as a
//! real server would after a DNS/HTTP/SMTP hit. A [`MemoryClient`] fetches
//! only its own key's partition on each poll, so key isolation and
//! restore-after-restart behave like the network backends.

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::SystemTime;

use serde_json::Value;

use super::responses::{LinkResponse, LinkRules, RuleList, RulesError, Support};
use super::{
    BackendStatus, BoxFuture, ClientState, DnsDetails, DnsQueryType, HttpDetails, HttpProtocol,
    IdGenerator, Interaction, InteractionBuffer, InteractionFilter, InteractionId, InteractionKind,
    OastBackend, OastClient, OastError, Payload, PayloadId, PayloadOptions, SecretKey,
    ServerLocation, SmtpDetails, SmtpProtocol,
};
use crate::http::HttpMessage;

/// Default domain of the in-memory server (`.test` is reserved, RFC 2606).
pub const MEMORY_SERVER_DOMAIN: &str = "oast.hexe.test";

#[derive(Debug, Default)]
struct ServerState {
    /// Not-yet-polled interactions per correlation id.
    pending: HashMap<String, Vec<Interaction>>,
    /// `Some(error)` while simulating an outage.
    outage: Option<String>,
    /// Source of interaction ids.
    next_interaction: u64,
    /// Correlation ids whose client deregistered; hits on them are dropped,
    /// as a real server would.
    deregistered: HashSet<String>,
    /// What links answer (K10), per correlation id.
    rules: HashMap<String, RuleList>,
}

#[derive(Debug)]
struct Shared {
    server: Option<ServerLocation>,
    /// Links can have a response of their own.
    responses: bool,
    state: Mutex<ServerState>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, ServerState> {
        // The state stays structurally valid if a holder panicked.
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// In-process oracle "server" plus client factory. Cheap to clone;
/// clones share the same store.
#[derive(Debug, Clone)]
pub struct MemoryBackend {
    shared: Arc<Shared>,
}

impl Default for MemoryBackend {
    fn default() -> Self {
        Self::new(Some(ServerLocation::new(MEMORY_SERVER_DOMAIN)))
    }
}

impl MemoryBackend {
    /// A backend whose clients report `server` as their location.
    pub fn new(server: Option<ServerLocation>) -> Self {
        Self::build(server, false)
    }

    /// As [`new`](Self::new), and what a link answers can be edited (K10).
    pub fn with_responses(server: Option<ServerLocation>) -> Self {
        Self::build(server, true)
    }

    fn build(server: Option<ServerLocation>, responses: bool) -> Self {
        Self {
            shared: Arc::new(Shared {
                server,
                responses,
                state: Mutex::new(ServerState::default()),
            }),
        }
    }

    /// What payload `id`'s link answers instead of the default response.
    pub fn response(&self, id: &PayloadId) -> Option<LinkResponse> {
        let state = self.shared.lock();
        let list = state.rules.get(id.correlation())?;
        list.get(id.nonce()).ok().flatten()
    }

    /// The configured server location.
    pub fn server(&self) -> Option<ServerLocation> {
        self.shared.server.clone()
    }

    /// Records an interaction as the server would: filed under the payload's
    /// correlation prefix, visible to the owning key's next poll. A missing
    /// `server` is filled in with this backend's location.
    pub fn record(&self, mut interaction: Interaction) {
        if interaction.server.is_none() {
            interaction.server = self.shared.server.clone();
        }
        let correlation = interaction.payload_id.correlation().to_owned();
        let mut state = self.shared.lock();
        if state.deregistered.contains(&correlation) {
            return;
        }
        state
            .pending
            .entry(correlation)
            .or_default()
            .push(interaction);
    }

    /// Whether the client of `key` deregistered (and was not restored since).
    pub fn is_deregistered(&self, key: &SecretKey) -> bool {
        self.shared
            .lock()
            .deregistered
            .contains(key.correlation_id().as_str())
    }

    /// Simulates a hit of `kind` on `payload` with plausible details and
    /// records it. Returns the new interaction's id.
    pub fn simulate(&self, payload: &Payload, kind: InteractionKind) -> InteractionId {
        let n = {
            let mut state = self.shared.lock();
            state.next_interaction += 1;
            state.next_interaction
        };
        let id = InteractionId::new(format!("mem{n:012}"));
        let host = match &self.shared.server {
            Some(s) if !s.is_literal_ip => format!("{}.{}", payload.label(), s.address),
            _ => payload.label(),
        };
        let mut interaction = Interaction {
            no_server_time: false,
            id: id.clone(),
            kind,
            at: SystemTime::now(),
            client_ip: IpAddr::V4(Ipv4Addr::new(192, 0, 2, 10)),
            client_port: 40_000u16.wrapping_add((n % 20_000) as u16),
            dns: None,
            http: None,
            smtp: None,
            payload_id: payload.id().clone(),
            custom_data: payload.custom_data().map(str::to_owned),
            server: payload.server().cloned(),
            provider: None,
        };
        match kind {
            InteractionKind::Dns => {
                interaction.dns = Some(DnsDetails {
                    qtype: DnsQueryType::A,
                    raw_query: dns_query(n as u16, &host, DnsQueryType::A),
                });
            }
            InteractionKind::Http => {
                interaction.http = Some(HttpDetails {
                    protocol: HttpProtocol::Http,
                    request: HttpMessage::request(format!(
                        "GET / HTTP/1.1\r\nHost: {host}\r\nUser-Agent: hexe-memory\r\n\r\n"
                    )),
                    response: Some(HttpMessage::response(
                        "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n",
                    )),
                });
            }
            InteractionKind::Smtp => {
                interaction.smtp = Some(SmtpDetails {
                    protocol: SmtpProtocol::Smtp,
                    conversation: format!(
                        "220 {host} ESMTP\r\nEHLO client\r\n250 OK\r\nQUIT\r\n221 Bye\r\n"
                    ),
                });
            }
        }
        self.record(interaction);
        id
    }

    /// Simulates an outage (`Some(error)`) or ends one (`None`). While down,
    /// polls return only what clients already buffered and report
    /// [`BackendStatus::Unreachable`]; recorded interactions wait.
    pub fn set_outage(&self, error: Option<String>) {
        self.shared.lock().outage = error;
    }

    /// Interactions recorded but not yet fetched by any client.
    pub fn pending_len(&self) -> usize {
        self.shared.lock().pending.values().map(Vec::len).sum()
    }

    fn client_for(&self, key: SecretKey) -> Result<MemoryClient, OastError> {
        let ids = IdGenerator::new(key.correlation_id())?;
        // Creating or restoring a client (re-)registers it.
        self.shared
            .lock()
            .deregistered
            .remove(ids.correlation().as_str());
        Ok(MemoryClient {
            key,
            ids,
            backend: self.clone(),
            buffer: InteractionBuffer::new(),
            status: Mutex::new(BackendStatus::Ok),
        })
    }
}

impl OastBackend for MemoryBackend {
    fn create_client(&self) -> BoxFuture<'_, Result<Box<dyn OastClient>, OastError>> {
        Box::pin(async move {
            let client = self.client_for(SecretKey::generate()?)?;
            Ok(Box::new(client) as Box<dyn OastClient>)
        })
    }

    fn restore_client(
        &self,
        state: ClientState,
    ) -> BoxFuture<'_, Result<Box<dyn OastClient>, OastError>> {
        // Backend material is ignored: this backend derives everything from the key.
        let key = state.key;
        Box::pin(async move {
            let client = self.client_for(key)?;
            Ok(Box::new(client) as Box<dyn OastClient>)
        })
    }
}

/// A client of [`MemoryBackend`].
#[derive(Debug)]
pub struct MemoryClient {
    key: SecretKey,
    ids: IdGenerator,
    backend: MemoryBackend,
    buffer: InteractionBuffer,
    status: Mutex<BackendStatus>,
}

impl MemoryClient {
    fn set_status(&self, new: BackendStatus) {
        let mut status = self.status.lock().unwrap_or_else(|p| p.into_inner());
        // Keep the start of an ongoing outage.
        if let (
            BackendStatus::Unreachable { since: old, .. },
            BackendStatus::Unreachable { error, .. },
        ) = (&*status, &new)
        {
            *status = BackendStatus::Unreachable {
                since: *old,
                error: error.clone(),
            };
            return;
        }
        *status = new;
    }

    /// Moves this key's partition from the server into the local buffer.
    fn fetch(&self) {
        {
            let mut state = self.backend.shared.lock();
            if let Some(error) = state.outage.clone() {
                drop(state);
                self.set_status(BackendStatus::Unreachable {
                    since: SystemTime::now(),
                    error,
                });
                return;
            }
            let fetched = state
                .pending
                .remove(self.ids.correlation().as_str())
                .unwrap_or_default();
            // Buffer while still holding the server lock: two concurrent
            // fetches otherwise race and can buffer the later batch first
            // (seen as a flake of `concurrent_drains_deliver_exactly_once_in_order`).
            // Lock order is always server, then buffer.
            self.buffer.extend(fetched);
        }
        self.set_status(BackendStatus::Ok);
    }
}

impl OastClient for MemoryClient {
    fn generate_payload(
        &self,
        custom_data: Option<&str>,
        opts: PayloadOptions,
    ) -> Result<Payload, OastError> {
        let server = if opts.without_server_location {
            None
        } else {
            self.backend.shared.server.clone()
        };
        // Validate before consuming an id.
        let custom = super::validate_custom_data(custom_data)?;
        Payload::new(self.ids.next_id()?, custom.as_deref(), server)
    }

    fn poll(&self) -> BoxFuture<'_, Result<Vec<Interaction>, OastError>> {
        Box::pin(async move {
            self.fetch();
            Ok(self.buffer.drain_all())
        })
    }

    fn interactions<'a>(
        &'a self,
        filter: &'a InteractionFilter,
    ) -> BoxFuture<'a, Result<Vec<Interaction>, OastError>> {
        Box::pin(async move {
            self.fetch();
            Ok(self.buffer.drain_matching(filter))
        })
    }

    fn server(&self) -> Option<ServerLocation> {
        self.backend.shared.server.clone()
    }

    fn secret_key(&self) -> &SecretKey {
        &self.key
    }

    fn state(&self) -> ClientState {
        ClientState::new(self.key.clone())
    }

    fn status(&self) -> BackendStatus {
        self.status
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    fn deregister(&self) -> BoxFuture<'_, Result<(), OastError>> {
        Box::pin(async move {
            let mut state = self.backend.shared.lock();
            if let Some(error) = state.outage.clone() {
                return Err(OastError::Unreachable(error));
            }
            let correlation = self.ids.correlation().as_str().to_owned();
            state.pending.remove(&correlation);
            state.rules.remove(&correlation);
            state.deregistered.insert(correlation);
            Ok(())
        })
    }

    fn link_rules(&self) -> Option<&dyn LinkRules> {
        self.backend.shared.responses.then_some(self)
    }
}

impl MemoryClient {
    fn with_rules<T>(
        &self,
        f: impl FnOnce(&mut RuleList) -> Result<T, RulesError>,
    ) -> Result<T, RulesError> {
        let mut state = self.backend.shared.lock();
        if let Some(error) = &state.outage {
            return Err(RulesError::Passing(error.clone()));
        }
        let correlation = self.ids.correlation().as_str().to_owned();
        f(state.rules.entry(correlation).or_default())
    }
}

impl LinkRules for MemoryClient {
    fn run(&self) -> String {
        String::new()
    }

    fn support(&self) -> BoxFuture<'_, Result<Support, RulesError>> {
        Box::pin(async { Ok(Support::Yes) })
    }

    fn read(&self) -> BoxFuture<'_, Result<RuleList, RulesError>> {
        Box::pin(async move { self.with_rules(|list| Ok(list.clone())) })
    }

    fn replace<'a>(
        &'a self,
        version: u64,
        rules: &'a [Value],
    ) -> BoxFuture<'a, Result<RuleList, RulesError>> {
        Box::pin(async move {
            self.with_rules(|list| {
                if list.version != version {
                    return Err(RulesError::Changed);
                }
                *list = RuleList {
                    version: version + 1,
                    rules: rules.to_vec(),
                };
                Ok(list.clone())
            })
        })
    }
}

/// Builds a minimal DNS query packet (RFC 1035 §4.1) for `name`. Labels
/// longer than 63 bytes are truncated; this is simulation data only.
fn dns_query(id: u16, name: &str, qtype: DnsQueryType) -> Vec<u8> {
    let mut out = Vec::with_capacity(name.len() + 18);
    out.extend_from_slice(&id.to_be_bytes());
    out.extend_from_slice(&[0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0]); // RD; QDCOUNT=1
    for label in name.split('.').filter(|l| !l.is_empty()) {
        let bytes = label.as_bytes();
        let len = bytes.len().min(63);
        out.push(len as u8);
        out.extend_from_slice(bytes.get(..len).unwrap_or_default());
    }
    out.push(0);
    out.extend_from_slice(&qtype.code().to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes()); // IN
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts() -> PayloadOptions {
        PayloadOptions::default()
    }

    #[tokio::test]
    async fn generates_payloads_for_its_server() {
        let backend = MemoryBackend::default();
        let client = backend.create_client().await.unwrap();
        let p = client.generate_payload(Some("Tag"), opts()).unwrap();
        assert_eq!(p.custom_data(), Some("tag"));
        assert!(p.to_string().ends_with(".oast.hexe.test"));
        assert!(p.id().belongs_to(&client.secret_key().correlation_id()));
        assert_eq!(
            Payload::parse_from_host(&p.to_string(), MEMORY_SERVER_DOMAIN),
            Some((p.id().clone(), Some("tag".into())))
        );
        let bare = client
            .generate_payload(
                None,
                PayloadOptions {
                    without_server_location: true,
                },
            )
            .unwrap();
        assert_eq!(bare.server(), None);
        assert_eq!(bare.to_string(), bare.id().as_str());
        assert_eq!(client.server(), backend.server());
        assert!(matches!(
            client.generate_payload(Some("bad-data"), opts()),
            Err(OastError::InvalidCustomData(_))
        ));
        assert!(matches!(
            client.generate_payload(Some(&"a".repeat(17)), opts()),
            Err(OastError::InvalidCustomData(_))
        ));
    }

    #[tokio::test]
    async fn a_links_response_is_kept_per_client() {
        let backend = MemoryBackend::with_responses(None);
        let clients = [
            backend.create_client().await.unwrap(),
            backend.create_client().await.unwrap(),
        ];
        let [a, b] = clients
            .each_ref()
            .map(|c| c.generate_payload(None, opts()).unwrap().id().clone());
        let rule = serde_json::json!({
            "id": a.nonce(),
            "match": { "payload_id": a.nonce() },
            "response": LinkResponse::default(),
        });
        let rules = clients[0].link_rules().unwrap();
        let list = rules.replace(0, &[rule]).await.unwrap();
        assert_eq!(list.version, 1);
        assert_eq!(rules.replace(0, &[]).await, Err(RulesError::Changed));
        assert_eq!(backend.response(&a), Some(LinkResponse::default()));
        assert_eq!(backend.response(&b), None);
        let other = clients[1].link_rules().unwrap();
        assert_eq!(other.read().await, Ok(RuleList::default()));
        clients[0].deregister().await.unwrap();
        assert_eq!(backend.response(&a), None);

        let without = MemoryBackend::default().create_client().await.unwrap();
        assert!(without.link_rules().is_none());
    }

    #[tokio::test]
    async fn poll_drains_each_interaction_once() {
        let backend = MemoryBackend::default();
        let client = backend.create_client().await.unwrap();
        let p = client.generate_payload(Some("x"), opts()).unwrap();
        let a = backend.simulate(&p, InteractionKind::Dns);
        let b = backend.simulate(&p, InteractionKind::Http);
        let got = client.poll().await.unwrap();
        assert_eq!(got.iter().map(|i| &i.id).collect::<Vec<_>>(), [&a, &b]);
        assert_eq!(got[0].custom_data.as_deref(), Some("x"));
        assert!(got[0].dns.is_some() && got[1].http.is_some());
        assert!(client.poll().await.unwrap().is_empty());
        assert!(client
            .interactions(&InteractionFilter::All)
            .await
            .unwrap()
            .is_empty());
        let c = backend.simulate(&p, InteractionKind::Smtp);
        let got = client.poll().await.unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].id, c);
        assert_eq!(got[0].smtp.as_ref().unwrap().protocol, SmtpProtocol::Smtp);
        assert_eq!(backend.pending_len(), 0);
    }

    #[tokio::test]
    async fn filtered_interactions_keep_the_rest_buffered() {
        let backend = MemoryBackend::default();
        let client = backend.create_client().await.unwrap();
        let p1 = client.generate_payload(None, opts()).unwrap();
        let p2 = client.generate_payload(None, opts()).unwrap();
        let a = backend.simulate(&p1, InteractionKind::Dns);
        let b = backend.simulate(&p2, InteractionKind::Dns);
        let c = backend.simulate(&p1, InteractionKind::Http);

        let f1 = InteractionFilter::by_payload(&p1.to_string());
        let got = client.interactions(&f1).await.unwrap();
        assert_eq!(got.iter().map(|i| &i.id).collect::<Vec<_>>(), [&a, &c]);
        // Fetched-but-unmatched `b` is buffered, not lost, and not on the server.
        assert_eq!(backend.pending_len(), 0);
        assert!(client.interactions(&f1).await.unwrap().is_empty());

        let d = backend.simulate(&p2, InteractionKind::Http);
        let got = client
            .interactions(&InteractionFilter::by_kind(InteractionKind::Dns))
            .await
            .unwrap();
        assert_eq!(got.iter().map(|i| &i.id).collect::<Vec<_>>(), [&b]);
        let rest = client.poll().await.unwrap();
        assert_eq!(rest.iter().map(|i| &i.id).collect::<Vec<_>>(), [&d]);
    }

    #[tokio::test]
    async fn keys_are_isolated() {
        let backend = MemoryBackend::default();
        let c1 = backend.create_client().await.unwrap();
        let c2 = backend.create_client().await.unwrap();
        let p1 = c1.generate_payload(None, opts()).unwrap();
        let p2 = c2.generate_payload(None, opts()).unwrap();
        let i1 = backend.simulate(&p1, InteractionKind::Dns);
        let i2 = backend.simulate(&p2, InteractionKind::Dns);

        // Even an explicit filter for the other client's payload finds nothing.
        assert!(c1
            .interactions(&InteractionFilter::by_payload_id(p2.id().clone()))
            .await
            .unwrap()
            .is_empty());
        let got1 = c1.poll().await.unwrap();
        assert_eq!(got1.iter().map(|i| &i.id).collect::<Vec<_>>(), [&i1]);
        let got2 = c2.poll().await.unwrap();
        assert_eq!(got2.iter().map(|i| &i.id).collect::<Vec<_>>(), [&i2]);
    }

    #[tokio::test]
    async fn restore_sees_offline_interactions() {
        let backend = MemoryBackend::default();
        let key;
        let payload;
        {
            let client = backend.create_client().await.unwrap();
            // Persist and reload the state as K4 would.
            let state = client.state();
            assert_eq!(state.backend, crate::oast::BackendState::None);
            key = serde_json::from_str::<ClientState>(&serde_json::to_string(&state).unwrap())
                .unwrap()
                .key;
            payload = client.generate_payload(Some("old"), opts()).unwrap();
            let early = backend.simulate(&payload, InteractionKind::Dns);
            assert_eq!(client.poll().await.unwrap()[0].id, early);
        } // client dropped: "offline"
        let offline = backend.simulate(&payload, InteractionKind::Http);
        let stranger = backend.create_client().await.unwrap();
        assert!(stranger.poll().await.unwrap().is_empty());

        let restored = backend
            .restore_client(ClientState::new(key.clone()))
            .await
            .unwrap();
        assert_eq!(restored.secret_key(), &key);
        assert_eq!(restored.state(), ClientState::new(key.clone()));
        let got = restored.poll().await.unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].id, offline);
        assert_eq!(got[0].custom_data.as_deref(), Some("old"));
        // New payloads from the restored client are in the same partition.
        let fresh = restored.generate_payload(None, opts()).unwrap();
        assert_eq!(fresh.id().correlation(), payload.id().correlation());
        assert_ne!(fresh.id(), payload.id());
    }

    #[tokio::test]
    async fn outage_reports_status_and_keeps_interactions() {
        let backend = MemoryBackend::default();
        let client = backend.create_client().await.unwrap();
        let p = client.generate_payload(None, opts()).unwrap();
        assert_eq!(client.status(), BackendStatus::Ok);
        backend.set_outage(Some("connection refused".into()));
        let id = backend.simulate(&p, InteractionKind::Dns);
        assert!(client.poll().await.unwrap().is_empty());
        let since = match client.status() {
            BackendStatus::Unreachable { since, error } => {
                assert_eq!(error, "connection refused");
                since
            }
            other => panic!("unexpected status {other:?}"),
        };
        backend.set_outage(Some("timeout".into()));
        assert!(client.poll().await.unwrap().is_empty());
        assert_eq!(
            client.status(),
            BackendStatus::Unreachable {
                since,
                error: "timeout".into()
            }
        );
        backend.set_outage(None);
        let got = client.poll().await.unwrap();
        assert_eq!(got[0].id, id);
        assert_eq!(client.status(), BackendStatus::Ok);
    }

    #[tokio::test]
    async fn record_routes_foreign_interactions() {
        let backend = MemoryBackend::new(None);
        let client = backend.create_client().await.unwrap();
        let p = client.generate_payload(None, opts()).unwrap();
        assert_eq!(p.server(), None);
        let id = backend.simulate(&p, InteractionKind::Dns);
        let got = client.poll().await.unwrap();
        assert_eq!(got[0].id, id);
        assert_eq!(got[0].server, None);
    }

    /// Backend material from another backend is ignored, not an error: the
    /// memory partition depends only on the key.
    #[tokio::test]
    async fn restore_ignores_foreign_backend_state() {
        let backend = MemoryBackend::default();
        let key = SecretKey::generate().unwrap();
        let state = ClientState {
            key: key.clone(),
            backend: crate::oast::BackendState::Interactsh {
                server_url: "https://oast.example".into(),
                secret_uuid: "u".into(),
                rsa_private_key_pkcs8: crate::oast::SecretBytes::new(vec![1]),
            },
        };
        let client = backend.restore_client(state).await.unwrap();
        assert_eq!(client.secret_key(), &key);
        assert_eq!(client.state().backend, crate::oast::BackendState::None);
    }

    #[test]
    fn dns_query_packet_shape() {
        let q = dns_query(0x1234, "ab.c", DnsQueryType::Aaaa);
        assert_eq!(
            q,
            [
                0x12, 0x34, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0, 2, b'a', b'b', 1, b'c', 0, 0, 28,
                0, 1
            ]
        );
    }

    /// Two tasks drain one client (mixing `poll` and filtered
    /// `interactions`) while hits keep arriving: every interaction is
    /// delivered exactly once, and each call returns its batch in arrival
    /// order.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_drains_deliver_exactly_once_in_order() {
        use std::sync::atomic::{AtomicBool, Ordering};
        const N: usize = 3_000;
        let backend = MemoryBackend::default();
        let client: Arc<dyn OastClient> = Arc::from(backend.create_client().await.unwrap());
        let payloads: Vec<Payload> = (0..4)
            .map(|_| client.generate_payload(None, opts()).unwrap())
            .collect();
        let done = Arc::new(AtomicBool::new(false));

        let producer = {
            let (backend, done) = (backend.clone(), Arc::clone(&done));
            std::thread::spawn(move || {
                for n in 0..N {
                    let kind = [
                        InteractionKind::Dns,
                        InteractionKind::Http,
                        InteractionKind::Smtp,
                    ][n % 3];
                    backend.simulate(&payloads[n % payloads.len()], kind);
                }
                done.store(true, Ordering::SeqCst);
            })
        };
        let consumer = |use_filter: bool| {
            let (client, done) = (Arc::clone(&client), Arc::clone(&done));
            tokio::spawn(async move {
                let filter = InteractionFilter::by_kind(InteractionKind::Http);
                let mut got = Vec::new();
                loop {
                    let finished = done.load(Ordering::SeqCst);
                    let batch = if use_filter {
                        client.interactions(&filter).await.unwrap()
                    } else {
                        client.poll().await.unwrap()
                    };
                    let ids: Vec<String> = batch.iter().map(|i| i.id.as_str().to_owned()).collect();
                    let mut sorted = ids.clone();
                    sorted.sort();
                    assert_eq!(ids, sorted, "batch out of arrival order");
                    got.extend(ids);
                    if finished {
                        break;
                    }
                    tokio::task::yield_now().await;
                }
                got
            })
        };
        let (a, b) = (consumer(false), consumer(true));
        let (a, b) = (a.await.unwrap(), b.await.unwrap());
        producer.join().unwrap();
        // Filtered leftovers (non-HTTP fetched by `b`) are still buffered.
        let rest: Vec<String> = client
            .poll()
            .await
            .unwrap()
            .iter()
            .map(|i| i.id.as_str().to_owned())
            .collect();

        let mut all: Vec<String> = a.into_iter().chain(b).chain(rest).collect();
        assert_eq!(all.len(), N, "lost or duplicated interactions");
        all.sort();
        all.dedup();
        assert_eq!(all.len(), N, "duplicated interactions");
        assert_eq!(backend.pending_len(), 0);
    }

    #[tokio::test]
    async fn clients_are_object_safe_and_shareable() {
        let backend: Arc<dyn OastBackend> = Arc::new(MemoryBackend::default());
        let client: Arc<dyn OastClient> = Arc::from(backend.create_client().await.unwrap());
        let c2 = Arc::clone(&client);
        let handle = tokio::spawn(async move { c2.poll().await });
        assert!(handle.await.unwrap().unwrap().is_empty());
    }

    #[tokio::test]
    async fn deregistered_clients_stop_collecting_until_restored() {
        let backend = MemoryBackend::default();
        let client = backend.create_client().await.unwrap();
        let p = client.generate_payload(None, opts()).unwrap();
        backend.simulate(&p, InteractionKind::Dns);
        backend.set_outage(Some("down".into()));
        assert!(client.deregister().await.is_err());
        backend.set_outage(None);
        client.deregister().await.unwrap();
        assert!(backend.is_deregistered(client.secret_key()));
        assert_eq!(backend.pending_len(), 0, "pending hits are discarded");
        backend.simulate(&p, InteractionKind::Http);
        assert_eq!(backend.pending_len(), 0, "later hits are dropped");
        let again = backend.restore_client(client.state()).await.unwrap();
        assert!(!backend.is_deregistered(again.secret_key()));
        backend.simulate(&p, InteractionKind::Http);
        assert_eq!(again.poll().await.unwrap().len(), 1);
    }
}
