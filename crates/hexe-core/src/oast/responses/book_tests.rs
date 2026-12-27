//! [`ResponseBook`] against a server in memory, step by step: each `poll`
//! is what the poller's task does after one poll.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use serde_json::{json, Value};
use tokio::sync::Notify;

use super::*;
use crate::oast::{
    BackendStatus, ClientState, Interaction, InteractionFilter, MemoryBackend, OastBackend,
    OastClient, OastError, OastStore, Payload, PayloadId, PayloadOptions, SecretKey,
    ServerLocation,
};

/// A server's memory of one client, and how it behaves.
#[derive(Default)]
struct Server {
    list: Mutex<RuleList>,
    run: Mutex<u32>,
    support: Mutex<Option<Support>>,
    /// Answers for the next `replace` calls, before anything is stored.
    refuse: Mutex<Vec<RulesError>>,
    /// Bodies over this are refused.
    max_body: Mutex<Option<usize>>,
    /// Changes the list under the next `replace`, as someone else would.
    meanwhile: Mutex<Vec<RuleList>>,
    /// `support`, `read` and `replace` calls.
    calls: Mutex<Vec<&'static str>>,
    /// While set, `replace` waits for `go`.
    hold: AtomicBool,
    go: Notify,
}

impl Server {
    fn calls(&self) -> Vec<&'static str> {
        std::mem::take(&mut self.calls.lock().unwrap())
    }

    fn list(&self) -> RuleList {
        self.list.lock().unwrap().clone()
    }

    /// Someone else gives `link` a response.
    fn edit(&self, link: &str, response: Option<&LinkResponse>) {
        let mut list = self.list.lock().unwrap();
        let version = list.version + 1;
        *list = std::mem::take(&mut *list).with(link, response);
        list.version = version;
    }

    /// Restarts it; `lost`: with an empty memory.
    fn restart(&self, lost: bool) {
        *self.run.lock().unwrap() += 1;
        if lost {
            *self.list.lock().unwrap() = RuleList::default();
        }
    }
}

struct Client {
    inner: Box<dyn OastClient>,
    server: Option<Arc<Server>>,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Client")
    }
}

impl OastClient for Client {
    fn generate_payload(&self, c: Option<&str>, o: PayloadOptions) -> Result<Payload, OastError> {
        self.inner.generate_payload(c, o)
    }
    fn poll(&self) -> BoxFuture<'_, Result<Vec<Interaction>, OastError>> {
        self.inner.poll()
    }
    fn interactions<'a>(
        &'a self,
        f: &'a InteractionFilter,
    ) -> BoxFuture<'a, Result<Vec<Interaction>, OastError>> {
        self.inner.interactions(f)
    }
    fn server(&self) -> Option<ServerLocation> {
        self.inner.server()
    }
    fn secret_key(&self) -> &SecretKey {
        self.inner.secret_key()
    }
    fn state(&self) -> ClientState {
        self.inner.state()
    }
    fn status(&self) -> BackendStatus {
        self.inner.status()
    }
    fn link_rules(&self) -> Option<&dyn LinkRules> {
        self.server.as_deref().map(|s| s as &dyn LinkRules)
    }
}

impl LinkRules for Server {
    fn run(&self) -> String {
        self.run.lock().unwrap().to_string()
    }

    fn support(&self) -> BoxFuture<'_, Result<Support, RulesError>> {
        self.calls.lock().unwrap().push("support");
        let support = self.support.lock().unwrap().unwrap_or(Support::Yes);
        Box::pin(async move { Ok(support) })
    }

    fn read(&self) -> BoxFuture<'_, Result<RuleList, RulesError>> {
        self.calls.lock().unwrap().push("read");
        Box::pin(async move { Ok(self.list()) })
    }

    fn replace<'a>(
        &'a self,
        version: u64,
        rules: &'a [Value],
    ) -> BoxFuture<'a, Result<RuleList, RulesError>> {
        self.calls.lock().unwrap().push("replace");
        Box::pin(async move {
            if self.hold.load(Ordering::SeqCst) {
                self.go.notified().await;
            }
            if let Some(list) = self.meanwhile.lock().unwrap().pop() {
                *self.list.lock().unwrap() = list;
            }
            if let Some(e) = self.refuse.lock().unwrap().pop() {
                return Err(e);
            }
            let new = RuleList {
                version: version + 1,
                rules: rules.to_vec(),
            };
            if let Some(max) = *self.max_body.lock().unwrap() {
                let over = |link: &str| new.get(link).unwrap().unwrap().body.len() > max;
                if new.links().any(over) {
                    return Err(RulesError::Refused(Refusal::Body(max)));
                }
            }
            let mut list = self.list.lock().unwrap();
            if list.version != version {
                return Err(RulesError::Changed);
            }
            *list = new.clone();
            Ok(new)
        })
    }
}

/// A project with a client of [`Server`].
struct Rig {
    server: Arc<Server>,
    client: Client,
    store: OastStore,
}

impl Rig {
    async fn new() -> Self {
        let server = Arc::new(Server::default());
        let inner = MemoryBackend::new(Some(ServerLocation::new("oast.test")))
            .create_client()
            .await
            .unwrap();
        Self {
            client: Client {
                inner,
                server: Some(Arc::clone(&server)),
            },
            server,
            store: OastStore::open_in_memory().await.unwrap(),
        }
    }

    fn payload(&self) -> PayloadId {
        let options = PayloadOptions::default();
        let payload = self.client.generate_payload(None, options).unwrap();
        payload.id().clone()
    }

    fn book(&self) -> &ResponseBook {
        self.store.responses()
    }

    fn set(&self, id: &PayloadId, response: Option<&LinkResponse>) -> u64 {
        let seen = self.book().open(id).rev;
        self.book().set(id, response.cloned(), seen).unwrap()
    }

    async fn poll(&self) {
        self.book().sync(&self.client, true).await;
        self.store.write_responses().await;
    }

    async fn failed_poll(&self) {
        self.book().sync(&self.client, false).await;
    }

    fn view(&self) -> Arc<ResponsesView> {
        self.book().watch().borrow().clone()
    }

    fn state(&self, id: &PayloadId) -> LinkState {
        self.view().links.get(id).unwrap().clone()
    }

    fn phase(&self, id: &PayloadId) -> Phase {
        self.state(id).phase
    }

    fn is_live(&self, id: &PayloadId) -> bool {
        matches!(self.phase(id), Phase::Live(_))
    }

    /// HEXE again with the same project: the rows are read back.
    /// `here`: the user saved them on this machine.
    async fn restart(self, here: bool) -> Self {
        let rows = self.book().rows_for_test();
        let store = OastStore::open_in_memory().await.unwrap();
        store.responses().load(rows);
        store.responses().vouch(|_, _| here);
        Self { store, ..self }
    }
}

fn status(status: u16) -> LinkResponse {
    LinkResponse {
        status,
        ..LinkResponse::default()
    }
}

fn failed(why: &str, again: bool) -> Phase {
    Phase::Failed {
        why: why.to_owned(),
        again,
    }
}

#[tokio::test]
async fn a_response_is_live_when_the_server_has_it_and_not_before() {
    let rig = Rig::new().await;
    let (a, b) = (rig.payload(), rig.payload());
    rig.set(&a, Some(&status(302)));
    assert_eq!(rig.phase(&a), Phase::Sending);
    assert_eq!(rig.view().support, None, "the server has not said");

    rig.server.hold.store(true, Ordering::SeqCst);
    let poll = rig.poll();
    tokio::pin!(poll);
    tokio::select! {
        () = &mut poll => panic!("the server has not answered"),
        () = tokio::time::sleep(std::time::Duration::from_millis(30)) => {}
    }
    assert_eq!(rig.phase(&a), Phase::Sending);
    assert_eq!(rig.state(&a).live, None);
    rig.server.hold.store(false, Ordering::SeqCst);
    rig.server.go.notify_one();
    poll.await;
    assert!(rig.is_live(&a));
    let state = rig.state(&a);
    assert_eq!(
        (state.wanted, state.live, state.shared),
        (Some(302), Some(302), false)
    );
    assert_eq!(rig.view().support, Some(Support::Yes));
    assert_eq!(rig.view().links.len(), 1, "no other link got one");
    assert_eq!(rig.server.list().get(a.nonce()), Ok(Some(status(302))));
    assert_eq!(rig.server.calls(), ["support", "read", "replace"]);

    // Nothing to do: nothing is asked. A second link leaves the first.
    rig.poll().await;
    assert_eq!(rig.server.calls(), [] as [&str; 0]);
    rig.set(&b, Some(&status(404)));
    rig.poll().await;
    assert_eq!(rig.server.calls(), ["replace"]);
    assert!(rig.is_live(&a) && rig.is_live(&b));
    assert_eq!(rig.server.list().get(a.nonce()), Ok(Some(status(302))));

    // Back to the default one.
    rig.set(&a, None);
    assert_eq!(
        (rig.phase(&a), rig.state(&a).live),
        (Phase::Sending, Some(302))
    );
    rig.poll().await;
    let state = rig.state(&a);
    assert!(rig.is_live(&a) && state.wanted.is_none() && state.live.is_none());
    assert_eq!(rig.server.list().links().collect::<Vec<_>>(), [b.nonce()]);
}

#[tokio::test]
async fn without_contact_a_change_waits_and_goes_with_the_next() {
    let rig = Rig::new().await;
    let a = rig.payload();
    rig.set(&a, Some(&status(302)));
    rig.failed_poll().await;
    assert_eq!(
        rig.phase(&a),
        failed("No contact with the Oracle server", true)
    );
    assert_eq!(rig.server.calls(), [] as [&str; 0]);
    let busy = RulesError::Passing("busy".to_owned());
    *rig.server.refuse.lock().unwrap() = vec![busy];
    rig.poll().await;
    assert_eq!(rig.phase(&a), failed("busy", true));
    rig.poll().await;
    assert!(rig.is_live(&a));
}

// The answer to a `PUT` was lost on the way back.
#[tokio::test]
async fn a_change_that_arrived_unseen_is_not_sent_twice() {
    let rig = Rig::new().await;
    let a = rig.payload();
    rig.poll().await;
    rig.server.calls();
    rig.set(&a, Some(&status(302)));
    let arrived = rig.server.list().with(a.nonce(), Some(&status(302)));
    *rig.server.meanwhile.lock().unwrap() = vec![RuleList {
        version: 1,
        ..arrived
    }];
    *rig.server.refuse.lock().unwrap() = vec![RulesError::Passing("cut".to_owned())];
    rig.poll().await;
    assert_eq!(rig.phase(&a), failed("cut", true));
    rig.poll().await;
    assert!(rig.is_live(&a));
    assert_eq!(rig.server.calls(), ["replace", "read"]);
}

#[tokio::test]
async fn a_refusal_is_the_links_own_and_not_repeated() {
    let rig = Rig::new().await;
    let (a, b, c) = (rig.payload(), rig.payload(), rig.payload());
    *rig.server.max_body.lock().unwrap() = Some(100);
    let big = LinkResponse {
        body: vec![b'x'; 2048],
        ..status(200)
    };
    rig.set(&a, Some(&status(301)));
    rig.set(&b, Some(&big));
    rig.set(&c, Some(&status(303)));
    rig.poll().await;
    assert!(rig.is_live(&a) && rig.is_live(&c));
    let why = "The body has 2.0 KiB, the server takes 100 B";
    assert_eq!(rig.phase(&b), failed(why, false));
    assert_eq!(rig.state(&b).live, None);
    rig.server.calls();
    rig.poll().await;
    assert_eq!(rig.server.calls(), [] as [&str; 0]);

    // The one before stays live.
    rig.set(&a, Some(&big));
    rig.poll().await;
    assert_eq!(rig.phase(&a), failed(why, false));
    assert_eq!(
        (rig.state(&a).wanted, rig.state(&a).live),
        (Some(200), Some(301))
    );

    // A server started again may have another limit.
    *rig.server.max_body.lock().unwrap() = None;
    rig.server.restart(false);
    rig.poll().await;
    assert!(rig.is_live(&a) && rig.is_live(&b) && rig.is_live(&c));
}

#[tokio::test]
async fn a_server_that_cannot_says_why_and_is_left_alone() {
    let rig = Rig::new().await;
    let a = rig.payload();
    rig.set(&a, Some(&status(302)));
    rig.poll().await;
    for (support, why) in [
        (Support::SwitchedOff, "Switched off on the Oracle server"),
        (
            Support::NoAccessToken,
            "Off: the Oracle server has no access token",
        ),
    ] {
        *rig.server.support.lock().unwrap() = Some(support);
        rig.server.restart(false);
        rig.server.calls();
        rig.poll().await;
        rig.poll().await;
        assert_eq!(rig.server.calls(), ["support"]);
        assert_eq!(rig.view().support, Some(support));
        assert_eq!(rig.phase(&a), failed(why, false));
        assert_eq!(rig.state(&a).live, None, "it is not served");
    }
    // One saved while it is off does not wait for ever.
    let b = rig.payload();
    rig.set(&b, Some(&status(404)));
    rig.poll().await;
    let why = "Off: the Oracle server has no access token";
    assert_eq!(rig.phase(&b), failed(why, false));
    *rig.server.support.lock().unwrap() = None;
    rig.server.restart(false);
    rig.poll().await;
    assert!(rig.is_live(&a) && rig.is_live(&b));

    // A kind of server without the interface is not asked anything.
    let other = Client {
        inner: MemoryBackend::default().create_client().await.unwrap(),
        server: None,
    };
    rig.book().sync(&other, false).await;
    assert_eq!(rig.view().support, Some(Support::Missing));
    assert!(Support::Missing
        .problem()
        .is_some_and(|p| p.contains(SINCE_VERSION)));
}

#[tokio::test]
async fn after_a_restart_nothing_is_live_until_the_server_was_asked() {
    let rig = Rig::new().await;
    let a = rig.payload();
    rig.set(&a, Some(&status(302)));
    rig.poll().await;
    let Phase::Live(since) = rig.phase(&a) else {
        panic!("not live");
    };
    rig.server.calls();
    let rig = rig.restart(true).await;
    assert_eq!(rig.phase(&a), Phase::Unconfirmed);
    rig.failed_poll().await;
    assert_eq!(rig.phase(&a), Phase::Unconfirmed);
    rig.poll().await;
    assert_eq!(rig.phase(&a), Phase::Live(since));
    assert_eq!(rig.server.calls(), ["support", "read"], "nothing was sent");
}

#[tokio::test]
async fn what_the_server_lost_is_sent_again() {
    let rig = Rig::new().await;
    let (a, b) = (rig.payload(), rig.payload());
    rig.set(&a, Some(&status(302)));
    rig.set(&b, Some(&status(404)));
    rig.poll().await;
    rig.set(&b, None);
    rig.server.restart(true);
    rig.poll().await;
    assert!(rig.is_live(&a) && rig.is_live(&b));
    assert_eq!(rig.server.list().links().collect::<Vec<_>>(), [a.nonce()]);
    // The version starts again and is taken as it is.
    rig.server.edit(a.nonce(), None);
    rig.server.restart(false);
    rig.poll().await;
    assert_eq!(rig.state(&a).wanted, None, "removed by someone else");
}

// A project folder can come from someone else: what it wants served under
// the user's domain, with the user's token, waits for the user.
#[tokio::test]
async fn a_response_of_a_received_project_is_not_sent_by_itself() {
    let rig = Rig::new().await;
    let (a, b) = (rig.payload(), rig.payload());
    rig.set(&a, Some(&status(302)));
    rig.poll().await;
    rig.set(&b, Some(&status(200)));
    rig.store.write_responses().await;
    let rig = rig.restart(false).await;
    rig.server.calls();
    rig.poll().await;
    assert_eq!(rig.server.calls(), ["support", "read"]);
    assert!(rig.is_live(&a), "the server has it already");
    assert_eq!(rig.phase(&b), Phase::Held);
    // Nor is it when the server loses its list.
    rig.server.restart(true);
    rig.poll().await;
    assert_eq!((rig.phase(&a), rig.phase(&b)), (Phase::Held, Phase::Held));
    assert_eq!(rig.server.list().rules.len(), 0);
    // The user looks at it and saves it.
    let opened = rig.book().open(&b);
    rig.book()
        .set(&b, opened.wanted.as_deref().cloned(), opened.rev)
        .unwrap();
    rig.poll().await;
    assert!(rig.is_live(&b));
    assert_eq!(rig.phase(&a), Phase::Held);
}

#[tokio::test]
async fn only_what_was_saved_here_is_reported_as_such() {
    let rig = Rig::new().await;
    let (a, b) = (rig.payload(), rig.payload());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    rig.book().on_saved(Arc::new(move |saved| {
        sink.lock().unwrap().extend_from_slice(saved);
    }));
    rig.server.edit(b.nonce(), Some(&status(200)));
    rig.set(&a, Some(&status(302)));
    rig.poll().await;
    assert!(rig.is_live(&b), "taken over from the server");
    let print = fingerprint(&a, Some(&status(302)));
    assert_eq!(*seen.lock().unwrap(), [(a.clone(), print.clone())]);
    // The fingerprint is of this response for this link.
    assert_ne!(print, fingerprint(&b, Some(&status(302))));
    assert_ne!(print, fingerprint(&a, Some(&status(303))));
    assert_ne!(print, fingerprint(&a, None));
}

#[tokio::test]
async fn a_change_on_the_server_alone_is_taken_over() {
    let rig = Rig::new().await;
    let (a, b) = (rig.payload(), rig.payload());
    let rev = rig.set(&a, Some(&status(302)));
    rig.poll().await;
    assert_eq!(rig.state(&a).rev, rev);
    rig.server.edit(a.nonce(), Some(&status(500)));
    rig.server.edit(b.nonce(), Some(&status(404)));
    rig.book().look_again();
    rig.poll().await;
    assert_eq!(
        (rig.state(&a).wanted, rig.state(&a).live),
        (Some(500), Some(500))
    );
    assert_eq!(
        rig.state(&b).wanted,
        Some(404),
        "a link the project knew nothing of"
    );
    // A form opened before does not overwrite it unseen.
    assert_eq!(rig.book().set(&a, Some(status(200)), rev), Err(Stale));
    assert_eq!(rig.book().set(&b, Some(status(200)), 0), Err(Stale));
    assert_eq!(rig.state(&a).wanted, Some(500));
    rig.set(&a, Some(&status(200)));
    rig.poll().await;
    assert_eq!(rig.state(&a).live, Some(200));
}

#[tokio::test]
async fn when_both_sides_changed_a_link_the_user_decides() {
    for overwrite in [true, false] {
        let rig = Rig::new().await;
        let a = rig.payload();
        rig.set(&a, Some(&status(302)));
        rig.poll().await;
        let rev = rig.set(&a, Some(&status(303)));
        rig.server.edit(a.nonce(), Some(&status(500)));
        rig.poll().await;
        assert_eq!(rig.phase(&a), Phase::Changed);
        assert_eq!(rig.server.list().get(a.nonce()), Ok(Some(status(500))));
        // Still so after a restart of HEXE, and it does not ask twice.
        rig.store.write_responses().await;
        let rig = rig.restart(true).await;
        rig.poll().await;
        let first = rig.state(&a);
        rig.book().look_again();
        rig.poll().await;
        assert_eq!(rig.state(&a), first);
        assert_eq!(first.phase, Phase::Changed);
        let opened = rig.book().open(&a);
        assert_eq!(opened.wanted.as_deref(), Some(&status(303)));
        assert_eq!(opened.theirs, Some(Some(Arc::new(status(500)))));
        assert_ne!(opened.rev, rev);
        if overwrite {
            rig.set(&a, Some(&status(303)));
            rig.poll().await;
            assert_eq!(rig.server.list().get(a.nonce()), Ok(Some(status(303))));
        } else {
            rig.book().take_servers(&a);
            rig.poll().await;
            assert_eq!(rig.server.list().get(a.nonce()), Ok(Some(status(500))));
            assert_eq!(rig.state(&a).wanted, Some(500));
        }
        assert!(rig.is_live(&a));
        assert_eq!(rig.book().open(&a).theirs, None);
    }
}

// Two editors at once: the other one's rules are read again and kept.
#[tokio::test]
async fn a_list_that_changed_is_read_again_and_only_this_link_is_put_in() {
    let rig = Rig::new().await;
    let (a, b) = (rig.payload(), rig.payload());
    rig.poll().await;
    rig.server.calls();
    rig.set(&a, Some(&status(302)));
    let foreign = json!({"id": "x", "match": {"path": "/a*"}, "response": {"unknown": [1]}});
    let changed = RuleList {
        version: 4,
        rules: vec![foreign.clone()],
    }
    .with(b.nonce(), Some(&status(404)));
    *rig.server.meanwhile.lock().unwrap() = vec![changed];
    rig.poll().await;
    assert_eq!(rig.server.calls(), ["replace", "read", "replace"]);
    let list = rig.server.list();
    assert_eq!(list.version, 5);
    assert!(list.rules.contains(&foreign));
    assert_eq!(list.get(b.nonce()), Ok(Some(status(404))));
    assert!(rig.is_live(&a));
    assert!(rig.state(&a).shared, "the other rule matches this link too");
}

#[tokio::test]
async fn a_list_that_keeps_changing_is_given_up_for_now() {
    let rig = Rig::new().await;
    let a = rig.payload();
    rig.set(&a, Some(&status(302)));
    let changed = |version| RuleList {
        version,
        rules: Vec::new(),
    };
    *rig.server.meanwhile.lock().unwrap() = (1..=4).rev().map(|n| changed(n * 10)).collect();
    rig.poll().await;
    assert_eq!(
        rig.phase(&a),
        failed("The server's list keeps changing", true)
    );
    rig.poll().await;
    assert!(rig.is_live(&a));
}

#[tokio::test]
async fn a_change_made_while_another_is_on_its_way_is_not_called_live() {
    let rig = Rig::new().await;
    let a = rig.payload();
    rig.poll().await;
    rig.set(&a, Some(&status(302)));
    rig.server.hold.store(true, Ordering::SeqCst);
    let poll = rig.poll();
    tokio::pin!(poll);
    tokio::select! {
        () = &mut poll => panic!("the server has not answered"),
        () = tokio::time::sleep(std::time::Duration::from_millis(30)) => {}
    }
    rig.set(&a, Some(&status(303)));
    rig.server.go.notify_one();
    tokio::select! {
        () = &mut poll => panic!("the second change is on its way"),
        () = tokio::time::sleep(std::time::Duration::from_millis(30)) => {}
    }
    let state = rig.state(&a);
    assert_eq!(
        (state.phase, state.wanted, state.live),
        (Phase::Sending, Some(303), Some(302))
    );
    rig.server.go.notify_one();
    poll.await;
    assert_eq!(rig.server.list().get(a.nonce()), Ok(Some(status(303))));
    assert!(rig.is_live(&a));
}

#[tokio::test]
async fn the_links_of_an_earlier_client_are_left_alone() {
    let rig = Rig::new().await;
    let a = rig.payload();
    rig.set(&a, Some(&status(302)));
    rig.poll().await;
    let new = Client {
        inner: MemoryBackend::new(Some(ServerLocation::new("oast.test")))
            .create_client()
            .await
            .unwrap(),
        server: Some(Arc::default()),
    };
    rig.book().sync(&new, true).await;
    let view = rig.view();
    assert_eq!(rig.phase(&a), Phase::Unconfirmed);
    assert_ne!(view.client.as_deref(), Some(a.correlation()));
    let server = new.server.clone().unwrap();
    assert_eq!(server.calls(), ["support", "read"]);

    // Saved anyway: it says at once that it goes nowhere, also after the
    // server was restarted.
    rig.set(&a, Some(&status(303)));
    assert_eq!(rig.phase(&a), failed(EARLIER_CLIENT, false));
    server.restart(false);
    rig.book().sync(&new, true).await;
    assert_eq!(rig.phase(&a), failed(EARLIER_CLIENT, false));
    assert_eq!(server.list().rules.len(), 0);

    // The same for one saved before the first poll said which client runs.
    let rig = rig.restart(true).await;
    rig.set(&a, Some(&status(404)));
    assert_eq!(rig.phase(&a), Phase::Sending);
    rig.book().sync(&new, true).await;
    assert_eq!(rig.phase(&a), failed(EARLIER_CLIENT, false));
    assert_eq!(server.list().rules.len(), 0);
}

#[tokio::test]
async fn rows_are_written_and_read_back() {
    let dir = tempfile::tempdir().unwrap();
    let at = dir.path().join("oast");
    let rig = Rig::new().await;
    let store = OastStore::open(&at).await.unwrap();
    let rig = Rig { store, ..rig };
    let (a, b, c) = (rig.payload(), rig.payload(), rig.payload());
    let full = LinkResponse {
        status: 302,
        reason: Some("Elsewhere".to_owned()),
        content_type: "text/html".to_owned(),
        headers: vec![("Location".to_owned(), "https://example.org/é".to_owned())],
        body: vec![0, 0xff, b'\n'],
    };
    rig.set(&a, Some(&full));
    rig.set(&b, Some(&status(404)));
    rig.poll().await;
    // One waits to be sent, one is gone.
    rig.set(&c, Some(&full));
    rig.store.write_responses().await;
    rig.set(&b, None);
    rig.poll().await;
    drop(rig.store);

    let store = OastStore::open(&at).await.unwrap();
    let view = store.responses().watch().borrow().clone();
    assert_eq!(view.links.len(), 2);
    assert_eq!(view.links[&a].live, Some(302));
    assert_eq!(view.links[&a].phase, Phase::Unconfirmed);
    assert_eq!(store.responses().open(&a).wanted.as_deref(), Some(&full));
    assert!(SystemTime::now() > SystemTime::UNIX_EPOCH);

    // Rows that are not valid responses are left out.
    let db = rusqlite::Connection::open(at.join("oast.sqlite")).unwrap();
    let bad = [
        ("x", "null"),
        (
            b.as_str(),
            "{\"status\":100,\"content_type\":\"a\",\"headers\":[],\"body\":\"\"}",
        ),
        (c.as_str(), "not json"),
    ];
    for (id, wanted) in bad {
        db.execute(
            "INSERT OR REPLACE INTO responses VALUES (?, ?, NULL, 1, NULL)",
            [id, wanted],
        )
        .unwrap();
    }
    drop((store, db));
    let store = OastStore::open(&at).await.unwrap();
    let view = store.responses().watch().borrow().clone();
    assert_eq!(view.links.keys().collect::<Vec<_>>(), [&a]);
}
