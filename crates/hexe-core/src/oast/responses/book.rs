//! [`ResponseBook`]: what the user wants each link to answer, what the
//! server confirmed, and how the two are brought together (K10).
//!
//! # How they are compared
//!
//! Three versions of one link's response decide: the **wanted** one, the one
//! the server last **confirmed**, and the one **on the server**.
//!
//! | On the server | Then |
//! |---|---|
//! | is the wanted one | it is live |
//! | is the confirmed one | only this side changed it: send |
//! | is another, and wanted = confirmed | only the other side did: take it over |
//! | is another, and wanted ≠ confirmed | both did: the user decides |
//!
//! A list whose version is lower than one seen before was lost by the
//! server: nothing counts as confirmed then, and what was there is sent
//! again.
//!
//! # What is sent
//!
//! Only what the user saved **on this machine** ([`ResponseBook::vouch`]). A
//! project folder can come from somebody else, and a response is content
//! under the user's domain, sent with their access token. One that came with
//! the folder, or was taken over from the server, waits until the user saves
//! it.
//!
//! A change is in the book at once, so the UI never waits; it is written to
//! the project in the background and sent by the poller's task, which alone
//! talks to the server. `live` is only ever set from a list the server sent.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use tokio::sync::watch;

use super::{LinkResponse, LinkRules, Refusal, RuleList, RulesError, Support};
use crate::oast::{OastClient, PayloadId};
use crate::project::consent;

/// Most links looked at in a server's list or a project file.
pub(crate) const MAX_LINKS: usize = 1_000;
/// How often a list changed by someone else is read again for one save.
const MAX_CONFLICTS: usize = 3;
/// Why a change waits while polls fail.
const NO_CONTACT: &str = "No contact with the Oracle server";
/// Why a link of another client than the running one stays as it is.
pub const EARLIER_CLIENT: &str = "This payload belongs to an earlier Oracle client";

/// What the UI shows of the links' responses. No header value and no body
/// is in it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResponsesView {
    /// Whether the server offers it; `None`: it has not said yet.
    pub support: Option<Support>,
    /// The running client's correlation id. The links of another one cannot
    /// be changed any more.
    pub client: Option<String>,
    /// The links with a response of their own, now or until a moment ago.
    pub links: HashMap<PayloadId, LinkState>,
    /// The project could not store the last change.
    pub unsaved: bool,
}

/// One link's state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkState {
    /// Changes whenever something the user has to know about did: a form
    /// that was opened at another one shows something old.
    pub rev: u64,
    /// Status code of the wanted response (`None`: the default response).
    pub wanted: Option<u16>,
    /// Status code of the custom response the server has, as far as it was
    /// confirmed.
    pub live: Option<u16>,
    /// Where the wanted response stands.
    pub phase: Phase,
    /// Another rule on the server also matches this link.
    pub shared: bool,
}

/// Where a link's wanted response stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Phase {
    /// In the project, not compared with the server since HEXE started.
    Unconfirmed,
    /// Not saved on this machine: it is sent when the user saves it.
    Held,
    /// On its way.
    Sending,
    /// The server confirmed it, first at this time.
    Live(SystemTime),
    /// Not on the server.
    Failed {
        /// Why, in words for the user (can hold server text).
        why: String,
        /// HEXE tries again by itself.
        again: bool,
    },
    /// The server's one was changed by someone else: the user decides.
    Changed,
}

/// A link's response as the form opens it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Opened {
    /// Its [`LinkState::rev`] (0 for a link without an entry).
    pub rev: u64,
    /// The wanted response (`None`: the default one).
    pub wanted: Option<Arc<LinkResponse>>,
    /// The server's, while the two are in conflict (`Some(None)`: the
    /// server has the default one).
    pub theirs: Option<Option<Arc<LinkResponse>>>,
}

/// A change was refused because the link changed since it was opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the response was changed meanwhile")]
pub struct Stale;

/// A link's row in the project (`responses`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// The payload.
    pub id: PayloadId,
    /// What the user wants (`None`: the default response).
    pub wanted: Option<Arc<LinkResponse>>,
    /// What the server confirmed (`None`: the default response).
    pub confirmed: Option<Arc<LinkResponse>>,
    /// The list's version then (0: never confirmed).
    pub version: u64,
    /// When it was first confirmed.
    pub since: Option<SystemTime>,
    /// The user saved it on this machine. The project does not say so
    /// ([`ResponseBook::vouch`]).
    pub vouched: bool,
}

/// Told, on a blocking thread, which responses the user saved here, each
/// with its fingerprint.
pub type ResponsesSaved = Arc<dyn Fn(&[(PayloadId, String)]) + Send + Sync>;

/// Names exactly this response for this link (what [`ResponseBook::vouch`]
/// is asked about).
pub fn fingerprint(id: &PayloadId, response: Option<&LinkResponse>) -> String {
    let json = serde_json::to_vec(&response).unwrap_or_default();
    consent::fingerprint(&[b"oracle-response", id.as_str().as_bytes(), &json])
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum Fate {
    /// Not compared yet.
    #[default]
    Stored,
    Held,
    Sending,
    Live,
    Failed {
        why: String,
        again: bool,
    },
    Changed {
        theirs: Option<Arc<LinkResponse>>,
        version: u64,
    },
}

impl Fate {
    /// A change for a link of another client than the running one.
    fn earlier_client() -> Self {
        Self::Failed {
            why: EARLIER_CLIENT.to_owned(),
            again: false,
        }
    }
}

#[derive(Debug, Clone, Default)]
struct Entry {
    wanted: Option<Arc<LinkResponse>>,
    confirmed: Option<Arc<LinkResponse>>,
    version: u64,
    since: Option<SystemTime>,
    rev: u64,
    vouched: bool,
    fate: Fate,
    shared: bool,
}

impl Entry {
    /// The server has `response` for this link since `now`.
    fn confirm(&mut self, response: Option<Arc<LinkResponse>>, version: u64, now: SystemTime) {
        self.confirmed = response;
        self.version = version;
        self.since = Some(now);
    }
}

/// One change to send.
struct Change {
    id: PayloadId,
    response: Option<Arc<LinkResponse>>,
}

#[derive(Default)]
struct Book {
    entries: HashMap<PayloadId, Entry>,
    revs: u64,
    client: Option<String>,
    /// What [`LinkRules::run`] said when `support` and `list` were read.
    run: Option<String>,
    /// The server was asked for its support in this run.
    asked: bool,
    support: Option<Support>,
    /// The server's list as last seen in this run.
    list: Option<RuleList>,
    /// Compared with the server in this run.
    compared: bool,
    /// Entries whose row is out of date.
    dirty: BTreeSet<PayloadId>,
    unsaved: bool,
}

impl Book {
    fn next_rev(&mut self) -> u64 {
        self.revs += 1;
        self.revs
    }

    /// Link `id`'s row, when it has or had a response of its own.
    fn row(&self, id: PayloadId) -> Option<Row> {
        let e = self.entries.get(&id)?;
        (e.wanted.is_some() || e.confirmed.is_some()).then(|| Row {
            id,
            wanted: e.wanted.clone(),
            confirmed: e.confirmed.clone(),
            version: e.version,
            since: e.since,
            vouched: e.vouched,
        })
    }

    fn mine(&self) -> Vec<PayloadId> {
        let Some(client) = &self.client else {
            return Vec::new();
        };
        let mine = |id: &&PayloadId| id.correlation() == client;
        let mut ids: Vec<PayloadId> = self.entries.keys().filter(mine).cloned().collect();
        ids.sort_unstable();
        ids
    }

    fn view(&self) -> ResponsesView {
        let off = self.support.is_some_and(|s| s != Support::Yes);
        let status = |r: &Option<Arc<LinkResponse>>| r.as_ref().map(|r| r.status);
        let state = |e: &Entry| LinkState {
            rev: e.rev,
            wanted: status(&e.wanted),
            live: status(&e.confirmed).filter(|_| !off),
            phase: match &e.fate {
                Fate::Stored => Phase::Unconfirmed,
                Fate::Held => Phase::Held,
                Fate::Sending => Phase::Sending,
                Fate::Live => Phase::Live(e.since.unwrap_or(SystemTime::UNIX_EPOCH)),
                Fate::Failed { why, again } => Phase::Failed {
                    why: why.clone(),
                    again: *again,
                },
                Fate::Changed { .. } => Phase::Changed,
            },
            shared: e.shared,
        };
        ResponsesView {
            support: self.support,
            client: self.client.clone(),
            links: self
                .entries
                .iter()
                .map(|(id, e)| (id.clone(), state(e)))
                .collect(),
            unsaved: self.unsaved,
        }
    }

    /// The client that polls now. What an earlier one had is not known to
    /// be live any more.
    fn set_client(&mut self, client: &str) {
        if self.client.as_deref() == Some(client) {
            return;
        }
        self.client = Some(client.to_owned());
        self.run = None;
        self.support = None;
        for (id, e) in &mut self.entries {
            e.fate = match e.fate {
                // Saved before the first poll: still on its way.
                Fate::Sending if id.correlation() == client => continue,
                Fate::Sending => Fate::earlier_client(),
                _ => Fate::Stored,
            };
        }
    }

    /// The server's present run. In a new one everything is asked again, and
    /// what was refused gets another try.
    fn enter(&mut self, run: String) {
        if self.run.as_ref() == Some(&run) {
            return;
        }
        self.run = Some(run);
        self.asked = false;
        self.look_again();
        for id in self.mine() {
            if let Some(Fate::Failed { again, .. }) = self.entries.get_mut(&id).map(|e| &mut e.fate)
            {
                *again = true;
            }
        }
    }

    fn look_again(&mut self) {
        self.list = None;
        self.compared = false;
    }

    fn set_support(&mut self, support: Support) {
        self.asked = true;
        self.support = Some(support);
        let Some(why) = support.problem() else {
            return;
        };
        self.look_again();
        for id in self.mine() {
            if let Some(e) = self.entries.get_mut(&id) {
                if e.wanted.is_some() || e.confirmed.is_some() {
                    e.fate = Fate::Failed {
                        why: why.clone(),
                        again: false,
                    };
                }
            }
        }
    }

    /// No contact: what is on its way waits for the next.
    fn offline(&mut self, why: &str) {
        for e in self.entries.values_mut() {
            if e.fate == Fate::Sending {
                e.fate = Fate::Failed {
                    why: why.to_owned(),
                    again: true,
                };
            }
        }
    }

    /// Whether a contact has something to do.
    fn has_work(&self) -> bool {
        let waits = |e: &Entry| matches!(e.fate, Fate::Sending | Fate::Failed { again: true, .. });
        !self.compared || self.entries.values().any(waits)
    }

    /// Compares every link of the client with the server's `list` (module
    /// docs) and returns what is to be sent.
    fn compare(&mut self, list: &RuleList, now: SystemTime) -> Vec<Change> {
        self.compared = true;
        let Some(client) = self.client.clone() else {
            return Vec::new();
        };
        for link in list.links().take(MAX_LINKS) {
            if let Ok(id) = PayloadId::parse(&format!("{client}{link}")) {
                self.entries.entry(id).or_default();
            }
        }
        let ids = self.mine();
        let seen = ids.iter().filter_map(|id| self.entries.get(id));
        let lost = list.version < seen.map(|e| e.version).max().unwrap_or(0);
        if lost {
            tracing::info!(target: "hexe::oast", "the oracle server lost this project's responses");
        }
        let mut send = Vec::new();
        for id in ids {
            let rev = self.next_rev();
            let Some(e) = self.entries.get_mut(&id) else {
                continue;
            };
            if lost {
                e.confirmed = None;
                e.version = 0;
                self.dirty.insert(id.clone());
            }
            e.shared = list.also_matched(id.nonce());
            let Ok(theirs) = list.get(id.nonce()) else {
                e.fate = Fate::Failed {
                    why: "The server has a response HEXE cannot read".to_owned(),
                    again: false,
                };
                continue;
            };
            let theirs = theirs.map(Arc::new);
            if theirs == e.wanted {
                if theirs != e.confirmed || e.since.is_none() {
                    e.confirm(theirs, list.version, now);
                    self.dirty.insert(id);
                }
                e.fate = Fate::Live;
            } else if theirs == e.confirmed {
                match e.fate {
                    _ if !e.vouched => e.fate = Fate::Held,
                    Fate::Failed { again: false, .. } => {}
                    _ => {
                        e.fate = Fate::Sending;
                        send.push(Change {
                            response: e.wanted.clone(),
                            id,
                        });
                    }
                }
            } else if e.wanted == e.confirmed {
                e.wanted.clone_from(&theirs);
                e.confirm(theirs, list.version, now);
                e.vouched = false;
                e.fate = Fate::Live;
                e.rev = rev;
                self.dirty.insert(id);
            } else {
                let new = Fate::Changed {
                    theirs,
                    version: list.version,
                };
                if e.fate != new {
                    e.fate = new;
                    e.rev = rev;
                }
            }
        }
        send
    }

    /// The server took `changes`; `list` is what it has now.
    fn sent(&mut self, changes: &[Change], list: &RuleList, now: SystemTime) {
        for c in changes {
            let Some(e) = self.entries.get_mut(&c.id) else {
                continue;
            };
            let theirs = list.get(c.id.nonce()).map(|r| r.map(Arc::new));
            if theirs.as_ref() == Ok(&c.response) {
                e.confirm(c.response.clone(), list.version, now);
                self.dirty.insert(c.id.clone());
                // Else a newer change waits: that one is not live.
                if e.wanted == c.response {
                    e.fate = Fate::Live;
                }
            } else if e.wanted == c.response {
                e.fate = Fate::Failed {
                    why: "The server did not keep the response".to_owned(),
                    again: false,
                };
            }
        }
    }

    fn fail(&mut self, changes: &[Change], again: bool, why: impl Fn(&Change) -> String) {
        for c in changes {
            if let Some(e) = self.entries.get_mut(&c.id) {
                if e.wanted == c.response {
                    e.fate = Fate::Failed { why: why(c), again };
                }
            }
        }
    }
}

/// The responses of one project's links. Part of its
/// [`OastStore`](crate::oast::OastStore).
pub struct ResponseBook {
    book: Mutex<Book>,
    views: watch::Sender<Arc<ResponsesView>>,
    /// Held while rows are written, so that the newest state is written last.
    pub(crate) writing: tokio::sync::Mutex<()>,
    saved: Mutex<Option<ResponsesSaved>>,
}

impl Default for ResponseBook {
    fn default() -> Self {
        Self {
            book: Mutex::default(),
            views: watch::Sender::new(Arc::default()),
            writing: tokio::sync::Mutex::default(),
            saved: Mutex::default(),
        }
    }
}

impl std::fmt::Debug for ResponseBook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResponseBook")
            .field("links", &self.lock().entries.len())
            .finish_non_exhaustive()
    }
}

impl ResponseBook {
    fn lock(&self) -> MutexGuard<'_, Book> {
        self.book.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes the book and publishes the view when it is another one now.
    fn update<T>(&self, change: impl FnOnce(&mut Book) -> T) -> T {
        let mut book = self.lock();
        let out = change(&mut book);
        let view = book.view();
        // Under the lock: views come in the order of the changes.
        self.views.send_if_modified(|old| {
            let new = **old != view;
            if new {
                *old = Arc::new(view);
            }
            new
        });
        out
    }

    /// What the UI shows, and every change of it (the newest is kept).
    pub fn watch(&self) -> watch::Receiver<Arc<ResponsesView>> {
        self.views.subscribe()
    }

    /// Fills the book from the project's rows.
    pub(crate) fn load(&self, rows: Vec<Row>) {
        self.update(|b| {
            for row in rows {
                let rev = b.next_rev();
                b.entries.insert(
                    row.id,
                    Entry {
                        wanted: row.wanted,
                        confirmed: row.confirmed,
                        version: row.version,
                        since: row.since,
                        rev,
                        ..Entry::default()
                    },
                );
            }
        });
    }

    /// Says which responses read from the project the user saved on this
    /// machine: `here` gets the link and its [`fingerprint`]. Until then
    /// none of them is sent.
    pub fn vouch(&self, here: impl Fn(&PayloadId, &str) -> bool) {
        self.update(|b| {
            for (id, e) in &mut b.entries {
                if !e.vouched {
                    e.vouched = here(id, &fingerprint(id, e.wanted.as_deref()));
                }
            }
        });
    }

    /// Has `saved` told of the responses the user saves from now on.
    pub fn on_saved(&self, saved: ResponsesSaved) {
        *self.saved.lock().unwrap_or_else(PoisonError::into_inner) = Some(saved);
    }

    pub(crate) fn saved(&self) -> Option<ResponsesSaved> {
        self.saved
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The response of link `id` as the form opens it.
    pub fn open(&self, id: &PayloadId) -> Opened {
        let book = self.lock();
        let Some(e) = book.entries.get(id) else {
            return Opened::default();
        };
        Opened {
            rev: e.rev,
            wanted: e.wanted.clone(),
            theirs: match &e.fate {
                Fate::Changed { theirs, .. } => Some(theirs.clone()),
                _ => None,
            },
        }
    }

    /// Has link `id` answer `response` (`None`: the default one). `seen` is
    /// the [`LinkState::rev`] the user looked at: a link that changed since
    /// is left as it is. In a conflict the user has seen, this overwrites
    /// the server's. Returns the new one.
    pub fn set(
        &self,
        id: &PayloadId,
        response: Option<LinkResponse>,
        seen: u64,
    ) -> Result<u64, Stale> {
        self.update(|b| {
            if b.entries.get(id).map_or(0, |e| e.rev) != seen {
                return Err(Stale);
            }
            let rev = b.next_rev();
            let earlier = b.client.as_deref().is_some_and(|c| c != id.correlation());
            let e = b.entries.entry(id.clone()).or_default();
            if let Fate::Changed { theirs, version } = std::mem::take(&mut e.fate) {
                e.confirmed = theirs;
                e.version = version;
            }
            e.wanted = response.map(Arc::new);
            e.vouched = true;
            e.fate = if earlier {
                Fate::earlier_client()
            } else {
                Fate::Sending
            };
            e.rev = rev;
            b.dirty.insert(id.clone());
            Ok(rev)
        })
    }

    /// Ends link `id`'s conflict with the server's response.
    pub fn take_servers(&self, id: &PayloadId) {
        self.update(|b| {
            let rev = b.next_rev();
            let Some(e) = b.entries.get_mut(id) else {
                return;
            };
            if let Fate::Changed { theirs, version } = &e.fate {
                let (theirs, version) = (theirs.clone(), *version);
                e.wanted.clone_from(&theirs);
                e.confirm(theirs, version, SystemTime::now());
                e.vouched = false;
                e.fate = Fate::Live;
                e.rev = rev;
                b.dirty.insert(id.clone());
            }
        });
    }

    /// Has the next contact read the server's list again.
    pub fn look_again(&self) {
        self.lock().look_again();
    }

    /// The rows out of date, `None` for a link that needs none any more.
    pub(crate) fn take_dirty(&self) -> Vec<(PayloadId, Option<Row>)> {
        let mut b = self.lock();
        let ids = std::mem::take(&mut b.dirty);
        ids.into_iter().map(|id| (id.clone(), b.row(id))).collect()
    }

    /// Every row, as the project would have them.
    #[cfg(test)]
    pub(super) fn rows_for_test(&self) -> Vec<Row> {
        let b = self.lock();
        b.entries
            .keys()
            .filter_map(|id| b.row(id.clone()))
            .collect()
    }

    /// How writing the rows of `ids` went.
    pub(crate) fn written(&self, ids: Vec<PayloadId>, ok: bool) {
        self.update(|b| {
            if !ok {
                b.dirty.extend(ids);
            }
            b.unsaved = !ok;
        });
    }

    /// Brings the book and `client`'s server together, after a poll that
    /// worked or did not (`ok`).
    pub(crate) async fn sync(&self, client: &dyn OastClient, ok: bool) {
        self.update(|b| b.set_client(client.secret_key().correlation_id().as_str()));
        let Some(rules) = client.link_rules() else {
            self.update(|b| b.set_support(Support::Missing));
            return;
        };
        if !ok {
            self.update(|b| b.offline(NO_CONTACT));
            return;
        }
        self.update(|b| b.enter(rules.run()));
        if !self.lock().asked {
            match rules.support().await {
                Ok(support) => self.update(|b| b.set_support(support)),
                Err(e) => return self.update(|b| b.offline(&passing(e))),
            }
        }
        let support = self.lock().support;
        match support {
            Some(Support::Yes) => self.exchange(rules).await,
            // What was saved since fails for the same reason.
            Some(no) => self.update(|b| b.set_support(no)),
            None => {}
        }
    }

    /// Reads the list if need be and sends what is to be sent.
    async fn exchange(&self, rules: &dyn LinkRules) {
        let mut conflicts = 0;
        // After a refusal each change goes alone: the reason is then its own.
        let mut alone = false;
        while self.lock().has_work() {
            let known = self.lock().list.take();
            let list = match known {
                Some(list) => list,
                None => match rules.read().await {
                    Ok(list) => list,
                    Err(e) => return self.update(|b| b.offline(&passing(e))),
                },
            };
            let mut send = self.update(|b| b.compare(&list, SystemTime::now()));
            if alone {
                send.truncate(1);
            }
            if send.is_empty() {
                self.lock().list = Some(list);
                return;
            }
            let new = send.iter().fold(list.clone(), |l, c| {
                l.with(c.id.nonce(), c.response.as_deref())
            });
            match rules.replace(list.version, &new.rules).await {
                Ok(new) => self.update(|b| {
                    b.sent(&send, &new, SystemTime::now());
                    b.list = Some(new);
                }),
                Err(RulesError::Changed) if conflicts < MAX_CONFLICTS => conflicts += 1,
                Err(RulesError::Changed) => {
                    let why = "The server's list keeps changing";
                    return self.update(|b| b.fail(&send, true, |_| why.to_owned()));
                }
                // It may have arrived: the next contact reads the list.
                Err(RulesError::Passing(why)) => {
                    return self.update(|b| b.fail(&send, true, |_| why.clone()));
                }
                Err(RulesError::Refused(refusal)) => self.update(|b| {
                    b.list = Some(list);
                    if send.len() == 1 {
                        b.fail(&send, false, |c| refusal.words(c.response.as_deref()));
                        b.asked &= refusal != Refusal::SwitchedOff;
                    }
                    alone = true;
                }),
            }
        }
    }
}

/// Why nothing could be read.
fn passing(e: RulesError) -> String {
    match e {
        RulesError::Passing(why) => why,
        RulesError::Changed => "The server's list keeps changing".to_owned(),
        RulesError::Refused(refusal) => refusal.words(None),
    }
}
