//! What the user agreed to for Oracle, kept on this machine (QA-3105).
//!
//! A project folder can come from somebody else, and its `oast/` folder
//! with it. So nothing in the folder answers for the user: the servers and
//! the providers' hosts they agreed to, and which saved client HEXE made
//! here, are in the machine-local
//! [`ConsentStore`](hexe_core::project::consent::ConsentStore). A saved
//! client without a matching record is neither used nor deleted; the user
//! is asked, because whoever holds its keys can read the hits. The same goes
//! for what the links answer (K10): only a response saved here is sent to
//! the server by itself.

use std::sync::{Arc, Mutex as StdMutex, OnceLock, PoisonError};

use hexe_core::actions::ProjectKey;
use hexe_core::oast::responses::ResponsesSaved;
use hexe_core::oast::store::{ClientSaved, OastStoreError};
use hexe_core::oast::{ClientState, OastStore, PayloadId};
use hexe_core::project::consent::{fingerprint, Consent, ConsentStore};
use hexe_core::project::ProjectDir;

use super::notice::OastAsk;
use super::{Inner, OastBackendChoice, OastOptions};

/// The record of the client made (or accepted) on this machine; its
/// fingerprint is the client's.
const CLIENT_ITEM: &str = "oracle-client";

/// The answer to an Oracle question ([`OastAsk`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OastAnswer {
    /// Keep Oracle off for this session.
    No,
    /// Go on: with the server or the hosts named, or with a new identity.
    Yes,
    /// Use the identity the project folder holds. Answers
    /// [`OastAsk::Identity`] only; to any other question it is a no.
    KeepIdentity,
}

/// An open question: what a yes to it covers.
#[derive(Debug, Clone)]
pub(super) struct Asked {
    /// Its number; an answer to another one is ignored.
    pub(super) id: u64,
    /// What was asked.
    pub(super) ask: OastAsk,
    /// The saved client an [`OastAsk::Identity`] is about.
    pub(super) client: Option<String>,
}

/// Reads and records the open project's answers.
#[derive(Clone)]
pub(super) struct ConsentBook {
    store: Option<ConsentStore>,
    dir: Option<ProjectDir>,
    /// The project that was at the path when Oracle first looked; another
    /// folder put there since gets and gives no answer (ORACLE-3).
    opened: Arc<OnceLock<ProjectKey>>,
    /// This session's answers: they hold when there is no store, or when it
    /// cannot be written.
    session: Arc<StdMutex<Consent>>,
}

impl ConsentBook {
    pub(super) fn of(inner: &Inner) -> Self {
        let options = &inner.options;
        Self {
            store: options.data_dir.as_deref().map(ConsentStore::in_data_dir),
            dir: options
                .paths
                .as_ref()
                .map(|p| ProjectDir::new(p.project_dir.clone())),
            opened: Arc::clone(&inner.oast.opened),
            session: Arc::clone(&inner.oast.consents),
        }
    }

    /// The key of the open project, `None` when its folder cannot be read
    /// or is no longer the one that was opened: answers then hold for the
    /// session only. Blocks (file I/O).
    fn key(&self) -> Option<ProjectKey> {
        let now = ProjectKey::for_dir(self.dir.as_ref()?).ok()?;
        (*self.opened.get_or_init(|| now.clone()) == now).then_some(now)
    }

    /// Blocks (file I/O).
    fn load(&self) -> Consent {
        let mut all = match (&self.store, self.key()) {
            (Some(store), Some(key)) => store.load(&key),
            _ => Consent::default(),
        };
        if let Some(why) = &all.warning {
            tracing::warn!(target: "hexe::oast", "oracle consent: {why}; asking again");
        }
        let session = self
            .session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        for (item, print) in session.items() {
            all.grant(&item, &print);
        }
        all
    }

    /// Blocks (file I/O).
    fn grant(&self, items: &[(String, String)]) {
        {
            let mut session = self.session.lock().unwrap_or_else(PoisonError::into_inner);
            for (item, print) in items {
                session.grant(item, print);
            }
        }
        let (Some(store), Some(key)) = (&self.store, self.key()) else {
            return;
        };
        if let Err(e) = store.grant(&key, items) {
            tracing::warn!(target: "hexe::oast", error = %e, "oracle consent not saved; it will be asked again");
        }
    }

    /// Everything agreed to for this project on this machine. Nothing when
    /// it cannot be read.
    pub(super) async fn read(&self) -> Consent {
        let book = self.clone();
        tokio::task::spawn_blocking(move || book.load())
            .await
            .unwrap_or_else(|e| {
                tracing::warn!(target: "hexe::oast", error = %e, "oracle consent not readable");
                Consent::default()
            })
    }

    async fn record(&self, items: Vec<(String, String)>) {
        let book = self.clone();
        if let Err(e) = tokio::task::spawn_blocking(move || book.grant(&items)).await {
            tracing::warn!(target: "hexe::oast", error = %e, "oracle consent not saved; it will be asked again");
        }
    }

    /// Remembers every client HEXE makes in `store` as made here, and every
    /// response the user saves in it as saved here.
    pub(super) fn watch(&self, store: &OastStore) {
        let book = self.clone();
        let saved: ResponsesSaved = Arc::new(move |responses| {
            let items: Vec<(String, String)> = responses
                .iter()
                .map(|(id, print)| (response_item(id), print.clone()))
                .collect();
            book.grant(&items);
        });
        store.responses().on_saved(saved);
        let book = self.clone();
        let saved: ClientSaved = Arc::new(move |client| {
            if let Some(print) = client.fingerprint() {
                book.grant(&[(CLIENT_ITEM.to_owned(), print)]);
            }
        });
        store.on_client_saved(saved);
    }

    /// Tells `store` which of its responses were saved on this machine.
    pub(super) async fn vouch(&self, store: &OastStore) {
        let given = self.read().await;
        store
            .responses()
            .vouch(|id, print| given.allows(&response_item(id), print));
    }

    /// Records a yes to the server or the hosts `ask` names.
    pub(super) async fn agree(&self, ask: &OastAsk) {
        let items = match ask {
            OastAsk::Server { server } => vec![server_item(server)],
            OastAsk::Provider { plugin, hosts, .. } => std::iter::once(provider_item(plugin))
                .chain(hosts.iter().map(|h| host_item(plugin, h)))
                .collect(),
            OastAsk::Identity => return,
        };
        self.record(items.into_iter().map(yes).collect()).await;
    }

    /// Records that the user takes the saved client `print` for their own.
    pub(super) async fn accept_client(&self, print: String) {
        self.record(vec![(CLIENT_ITEM.to_owned(), print)]).await;
    }
}

fn server_item(server: &str) -> String {
    format!("oracle-server:{}", super::consent_key(server))
}

fn provider_item(plugin: &str) -> String {
    format!("oracle-provider:{plugin}")
}

fn host_item(plugin: &str, host: &str) -> String {
    format!("oracle-host:{plugin}:{host}")
}

fn response_item(id: &PayloadId) -> String {
    format!("oracle-response:{id}")
}

/// `item` with the fingerprint of a plain yes (the item says it all).
fn yes(item: String) -> (String, String) {
    let print = fingerprint(&[item.as_bytes()]);
    (item, print)
}

fn agreed(given: &Consent, item: String) -> bool {
    let (item, print) = yes(item);
    given.allows(&item, &print)
}

/// The hosts agreed to for `plugin`; `None` when its notice was never
/// accepted.
fn hosts_agreed(given: &Consent, plugin: &str) -> Option<Vec<String>> {
    if !agreed(given, provider_item(plugin)) {
        return None;
    }
    let prefix = host_item(plugin, "");
    Some(
        given
            .items()
            .into_iter()
            .filter_map(|(item, _)| item.strip_prefix(&prefix).map(str::to_owned))
            .filter(|h| hexe_core::plugin::capability::valid_host(h))
            .filter(|h| agreed(given, host_item(plugin, h)))
            .collect(),
    )
}

/// What comes before the poller starts.
#[derive(Debug)]
pub(super) enum Next {
    /// A question, with the saved client an [`OastAsk::Identity`] is about.
    Ask((OastAsk, Option<String>)),
    /// Nothing is open: start with this client, the very one that was
    /// checked (the file may change at any time), or report why it cannot
    /// be read.
    Start(Result<Option<ClientState>, OastStoreError>),
}

/// The question still to be answered before the chosen backend may reach
/// its server, if any: first whose client the project folder holds, then
/// the server or the provider's hosts. Without `saved_client` the first is
/// skipped: a new client is about to replace the saved one.
pub(super) async fn next_question(
    inner: &Inner,
    options: &OastOptions,
    store: &OastStore,
    saved_client: bool,
) -> Next {
    let given = ConsentBook::of(inner).read().await;
    let saved = if saved_client {
        store.load_client().await
    } else {
        Ok(None)
    };
    // An unreadable file is no client: starting reports it.
    if let Ok(Some(client)) = &saved {
        let print = client.fingerprint();
        if !print
            .as_deref()
            .is_some_and(|p| given.allows(CLIENT_ITEM, p))
        {
            return Next::Ask((OastAsk::Identity, print));
        }
    }
    if let OastBackendChoice::Plugin { plugin, .. } = &options.backend {
        let slot = &inner.oast;
        if let Some(hosts) = hosts_agreed(&given, plugin) {
            slot.agree(hosts);
        }
        let hosts = inner.plugins.registry().granted_hosts(plugin);
        let new_hosts = match slot.not_agreed(&hosts) {
            Some(new) if new.is_empty() => return Next::Start(saved),
            Some(new) => new,
            None => Vec::new(),
        };
        let ask = OastAsk::Provider {
            plugin: plugin.clone(),
            hosts,
            new_hosts,
        };
        return Next::Ask((ask, None));
    }
    match options.consent.clone() {
        Some(server) if !agreed(&given, server_item(&server)) => {
            Next::Ask((OastAsk::Server { server }, None))
        }
        _ => Next::Start(saved),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// QA-3017: agreed hosts are read back for their own plugin only, and
    /// not before its notice was accepted.
    #[test]
    fn agreed_hosts_are_read_back_for_their_own_plugin() {
        let mut given = Consent::default();
        let mut add = |item: String| {
            let (item, print) = yes(item);
            given.grant(&item, &print);
        };
        add(host_item("acme.x", "a.example"));
        add(host_item("acme.x", "127.0.0.1"));
        add(host_item("acme.y", "b.example"));
        add(provider_item("acme.x"));
        // A record of another shape is not a yes.
        given.grant(&host_item("acme.x", "c.example"), "yes");
        assert_eq!(
            hosts_agreed(&given, "acme.x"),
            Some(vec!["127.0.0.1".to_owned(), "a.example".to_owned()])
        );
        assert_eq!(hosts_agreed(&given, "acme.y"), None, "no accepted notice");
        assert_eq!(hosts_agreed(&given, "acme"), None);
    }
}
