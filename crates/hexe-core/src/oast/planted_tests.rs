use super::*;
use crate::net::Scheme;
use crate::oast::store::PayloadRecord;
use crate::oast::{IdGenerator, Payload, SecretKey, ServerLocation};

fn ids() -> IdGenerator {
    IdGenerator::new(SecretKey::generate().unwrap().correlation_id()).unwrap()
}

fn payload(ids: &IdGenerator) -> Payload {
    Payload::new(
        ids.next_id().unwrap(),
        None,
        Some(ServerLocation::new("oast.test")),
    )
    .unwrap()
}

fn planting(payload: &PayloadId, entry: i64) -> Planting {
    Planting {
        payload: payload.clone(),
        entry: HistoryId(entry),
        source: ToolSource::Recast,
        method: "POST".into(),
        host: "shop.test".into(),
        path: "/api/import".into(),
        at: UNIX_EPOCH + Duration::from_secs(u64::try_from(entry).unwrap()),
        span: 10..43,
        refused: false,
    }
}

fn shop() -> Target {
    Target::new(Scheme::Https, "shop.test", 443)
}

/// A recorder on a store that knows `p`.
async fn recorder(p: &Payload) -> (PlantedRecorder, OastStore) {
    let store = OastStore::open_in_memory().await.unwrap();
    store.known_clients().learn(p.id());
    let rec = PlantedRecorder::new();
    rec.attach(store.clone());
    (rec, store)
}

#[tokio::test]
async fn records_the_request_that_carried_a_payload() {
    let gen = ids();
    let p = payload(&gen);
    let (rec, store) = recorder(&p).await;
    let before = rec.revision();
    let raw =
        format!("POST /api/import?key=hunter2&u=http://{p}/ HTTP/1.1\r\nHost: shop.test\r\n\r\n");
    rec.observe_insert_at(
        HistoryId(212),
        &ToolSource::Recast,
        &shop(),
        5_000,
        raw.as_bytes(),
        None,
    );
    rec.flush().await;
    let all = store.plantings().await.unwrap();
    let [row] = &all[p.id()][..] else {
        panic!("one link: {all:?}");
    };
    assert_eq!(row.entry, HistoryId(212));
    assert_eq!(row.source, ToolSource::Recast);
    assert_eq!(
        (row.method.as_str(), row.host.as_str()),
        ("POST", "shop.test")
    );
    assert_eq!(
        row.path, "/api/import?key=…&u=…",
        "no query value is stored"
    );
    assert_eq!(row.at, UNIX_EPOCH + Duration::from_secs(5));
    assert_eq!(
        &raw.as_bytes()[row.span.clone()],
        p.id().as_str().as_bytes()
    );
    assert!(!row.is_own_load());
    assert_eq!(rec.revision(), before + 1);
}

#[tokio::test]
async fn one_payload_in_many_requests_and_many_payloads_in_one() {
    let gen = ids();
    let (a, b) = (payload(&gen), payload(&gen));
    let (rec, store) = recorder(&a).await;
    // Upper case (a filter that shouts) and a percent-encoded slash before it.
    let raw = format!(
        "GET /?u=%2F%2F{} HTTP/1.1\r\nX: {b} {b}\r\n\r\n",
        a.to_string().to_uppercase()
    );
    for id in [1, 2] {
        rec.observe_insert_at(
            HistoryId(id),
            &ToolSource::Proxy,
            &shop(),
            id,
            raw.as_bytes(),
            None,
        );
    }
    rec.flush().await;
    let all = store.plantings().await.unwrap();
    for p in [&a, &b] {
        let rows: Vec<i64> = all[p.id()].iter().map(|r| r.entry.0).collect();
        assert_eq!(rows, [1, 2]);
    }
}

#[tokio::test]
async fn scanner_rows_and_unknown_payloads_are_left_out() {
    let gen = ids();
    let p = payload(&gen);
    let stranger = payload(&ids());
    let (rec, store) = recorder(&p).await;
    let raw = format!("GET /{p} HTTP/1.1\r\n\r\n");
    rec.observe_insert_at(
        HistoryId(1),
        &ToolSource::Scanner,
        &shop(),
        1,
        raw.as_bytes(),
        None,
    );
    let raw = format!("GET /{stranger} HTTP/1.1\r\n\r\n");
    rec.observe_insert_at(
        HistoryId(2),
        &ToolSource::Proxy,
        &shop(),
        1,
        raw.as_bytes(),
        None,
    );
    // A correlation id with too few characters after it is no payload.
    let raw = format!("GET /{}", p.id().correlation());
    rec.observe_insert_at(
        HistoryId(3),
        &ToolSource::Proxy,
        &shop(),
        1,
        raw.as_bytes(),
        None,
    );
    rec.flush().await;
    assert!(store.plantings().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_request_to_the_payloads_own_host_is_an_own_load() {
    let gen = ids();
    let p = payload(&gen);
    let (rec, store) = recorder(&p).await;
    let to = Target::new(Scheme::Http, p.to_string(), 80);
    let raw = format!("GET / HTTP/1.1\r\nHost: {p}\r\n\r\n");
    rec.observe_insert_at(
        HistoryId(1),
        &ToolSource::Proxy,
        &to,
        1,
        raw.as_bytes(),
        None,
    );
    rec.flush().await;
    assert!(store.plantings().await.unwrap()[p.id()][0].is_own_load());
}

#[test]
fn one_request_is_capped_and_the_rest_counted() {
    let gen = ids();
    let all: Vec<String> = (0..MAX_PER_REQUEST + 3)
        .map(|_| gen.next_id().unwrap().as_str().to_owned())
        .collect();
    let known = KnownClients::default();
    known.learn(&PayloadId::parse(&all[0]).unwrap());
    let (found, over) = known.find(all.join(" ").as_bytes());
    assert_eq!((found.len(), over), (MAX_PER_REQUEST, 3));
}

#[tokio::test]
async fn caps_keep_the_newest_and_count_what_went() {
    let store = OastStore::open_in_memory().await.unwrap();
    let gen = ids();
    let p = gen.next_id().unwrap();
    let rows = (1..=70).map(|n| planting(&p, n)).collect();
    store.record_plantings(rows, 5).await.unwrap();
    let kept = store.plantings().await.unwrap();
    assert_eq!(kept[&p].len(), MAX_PER_PAYLOAD);
    assert_eq!(kept[&p][0].entry, HistoryId(7), "the oldest six went");
    assert_eq!(store.planted_totals().await.unwrap().dropped, 6 + 5);
}

#[tokio::test]
async fn the_project_cap_drops_links_that_never_called_back_first() {
    let store = OastStore::open_in_memory().await.unwrap();
    let gen = ids();
    let hit = gen.next_id().unwrap();
    let called = crate::oast::Interaction {
        no_server_time: false,
        id: crate::oast::InteractionId::new("i1"),
        kind: crate::oast::InteractionKind::Dns,
        at: UNIX_EPOCH,
        client_ip: std::net::IpAddr::from([192, 0, 2, 7]),
        client_port: 1,
        dns: None,
        http: None,
        smtp: None,
        payload_id: hit.clone(),
        custom_data: None,
        server: None,
        provider: None,
    };
    store
        .insert_interactions(vec![(called, UNIX_EPOCH)])
        .await
        .unwrap();
    let mut rows = vec![planting(&hit, 1)];
    rows.extend((2..=10).map(|n| planting(&gen.next_id().unwrap(), n)));
    store.record_plantings_capped(rows, 0, 4, 2).await.unwrap();
    let kept = store.plantings().await.unwrap();
    assert_eq!(kept.len(), 4);
    assert!(kept.contains_key(&hit), "the oldest link, but it was hit");
    assert_eq!(store.planted_totals().await.unwrap().dropped, 6);
}

#[tokio::test]
async fn links_and_known_clients_survive_a_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let gen = ids();
    let p = payload(&gen);
    {
        let store = OastStore::open(dir.path()).await.unwrap();
        store
            .record_payload(PayloadRecord {
                payload: p.clone(),
                created: UNIX_EPOCH,
                note: None,
            })
            .await
            .unwrap();
        store
            .record_plantings(vec![planting(p.id(), 3)], 0)
            .await
            .unwrap();
    }
    let store = OastStore::open(dir.path()).await.unwrap();
    assert_eq!(store.plantings().await.unwrap()[p.id()].len(), 1);
    assert!(store.planted_totals().await.unwrap().since.is_some());
    // Known from the payload rows alone: nothing was generated this session.
    assert_eq!(
        store
            .known_clients()
            .find(p.id().as_str().as_bytes())
            .0
            .len(),
        1
    );
}

#[test]
fn a_link_is_followed_only_when_the_request_still_carries_the_payload() {
    let gen = ids();
    let (p, other) = (gen.next_id().unwrap(), gen.next_id().unwrap());
    let raw = format!("GET /?u={} HTTP/1.1\r\n\r\n", p.as_str().to_uppercase());
    assert_eq!(carries(raw.as_bytes(), &p), Some(8..8 + ID_LEN));
    assert_eq!(carries(raw.as_bytes(), &other), None);
    assert_eq!(carries(b"", &p), None);
}

#[test]
fn paths_lose_values_fragments_and_control_characters() {
    assert_eq!(redact_path("/a?token=x&b&=c#frag"), "/a?token=…&…&=…");
    assert_eq!(redact_path("/a"), "/a");
    assert!(!redact_path("/\u{1b}[31m\u{202e}").contains(['\u{1b}', '\u{202e}']));
    assert!(redact_path(&"/x".repeat(500)).chars().count() <= MAX_PATH_CHARS + 1);
}

/// The start-line and body of a request that plants `p`.
fn planting_request(p: &Payload, note: &str) -> Vec<u8> {
    format!("POST /api/import HTTP/1.1\r\nHost: shop.test\r\n\r\n{note}{p}").into_bytes()
}

fn ms(t: SystemTime) -> i64 {
    i64::try_from(t.duration_since(UNIX_EPOCH).unwrap().as_millis()).unwrap()
}

/// SIGNALSR2-2: from the moment it is sent until its link is written, a
/// request is known, whatever its sender records and when.
#[tokio::test]
async fn a_request_is_known_from_the_moment_it_is_sent() {
    let p = payload(&ids());
    let (rec, store) = recorder(&p).await;
    let raw = planting_request(&p, "");
    assert!(
        rec.sending(b"GET / HTTP/1.1\r\n\r\n").is_none(),
        "no payload"
    );
    let before = SystemTime::now();
    let rev = rec.revision();
    let way = rec.sending(&raw).unwrap();
    assert_ne!(rec.revision(), rev, "the view looks again");
    let sent = rec.unlinked().of(p.id());
    assert_eq!(sent.len(), 1);
    assert!(*sent[0].start() >= before);
    drop(way);
    // Over, but no row yet.
    assert_eq!(rec.unlinked().of(p.id()), sent);
    // The Apprentice dates its row when the answer is in; what counts is
    // when the request went out.
    let late = ms(SystemTime::now()) + 30_000;
    let to = &shop();
    rec.observe_insert_at(HistoryId(1), &ToolSource::Apprentice, to, late, &raw, None);
    rec.flush().await;
    assert!(rec.unlinked().of(p.id()).is_empty());
    assert_eq!(
        ms(store.plantings().await.unwrap()[p.id()][0].at),
        ms(*sent[0].start())
    );
}

/// A cancelled cast leaves no row; the same request sent again does not
/// account for it.
#[tokio::test]
async fn a_send_without_a_row_stays_a_doubt() {
    let p = payload(&ids());
    let (rec, _store) = recorder(&p).await;
    let raw = planting_request(&p, "");
    drop(rec.sending(&raw).unwrap());
    tokio::time::sleep(Duration::from_millis(5)).await;
    let again = ms(SystemTime::now());
    drop(rec.sending(&raw).unwrap());
    let to = &shop();
    rec.observe_insert_at(HistoryId(1), &ToolSource::Recast, to, again, &raw, None);
    rec.flush().await;
    let left = rec.unlinked().of(p.id());
    assert_eq!(left.len(), 1);
    assert!(ms(*left[0].start()) < again);
}

/// Retries are one row, dated by the first of them.
#[tokio::test]
async fn retries_are_accounted_for_by_their_one_row() {
    let p = payload(&ids());
    let (rec, store) = recorder(&p).await;
    let raw = planting_request(&p, "");
    let started = ms(SystemTime::now());
    for _ in 0..3 {
        drop(rec.sending(&raw).unwrap());
    }
    let first = *rec.unlinked().of(p.id())[0].start();
    let to = &shop();
    rec.observe_insert_at(HistoryId(1), &ToolSource::Ritual, to, started, &raw, None);
    rec.flush().await;
    assert!(rec.unlinked().of(p.id()).is_empty());
    assert_eq!(
        ms(store.plantings().await.unwrap()[p.id()][0].at),
        ms(first)
    );
}

/// A pending row is linked while it waits, if its request went out; one that
/// never left HEXE is no cause of anything.
#[tokio::test]
async fn only_what_went_out_is_linked() {
    let p = payload(&ids());
    let (rec, store) = recorder(&p).await;
    let raw = planting_request(&p, "");
    let to = shop();
    let see = |id: i64, outcome| {
        let (id, now) = (HistoryId(id), ms(SystemTime::now()));
        rec.observe_unanswered(id, &ToolSource::Proxy, &to, now, &raw, None, outcome);
    };
    see(1, HistoryOutcome::RequestDropped);
    see(2, HistoryOutcome::RespondedByHook);
    see(3, HistoryOutcome::Failed);
    see(4, HistoryOutcome::Pending);
    rec.flush().await;
    assert!(store.plantings().await.unwrap().is_empty());
    let started = ms(SystemTime::now());
    let way = rec.sending(&raw).unwrap();
    let source = &ToolSource::Proxy;
    let pending = HistoryOutcome::Pending;
    rec.observe_unanswered(HistoryId(5), source, &to, started, &raw, None, pending);
    rec.flush().await;
    assert!(rec.unlinked().of(p.id()).is_empty(), "named while it runs");
    drop(way);
    rec.observe_insert_at(HistoryId(5), source, &to, started, &raw, None);
    // Failed after it was sent: it timed out.
    drop(rec.sending(&raw).unwrap());
    see(6, HistoryOutcome::Failed);
    rec.flush().await;
    let rows: Vec<i64> = store.plantings().await.unwrap()[p.id()]
        .iter()
        .map(|r| r.entry.0)
        .collect();
    assert_eq!(rows, [5, 6]);
}

/// A 407 may be the proxy's or the target's: the request keeps its link,
/// marked, whenever the refusal comes, also after a restart.
#[tokio::test]
async fn a_refused_request_stays_a_marked_link() {
    let p = payload(&ids());
    let (rec, store) = recorder(&p).await;
    let raw = planting_request(&p, "");
    let (to, source) = (shop(), ToolSource::Proxy);
    let see = |id: i64, started, outcome| {
        rec.observe_unanswered(HistoryId(id), &source, &to, started, &raw, None, outcome);
    };
    let marked = || async {
        let all = store.plantings().await.unwrap();
        let rows = all.get(p.id()).cloned().unwrap_or_default();
        rows.iter()
            .map(|r| (r.entry.0, r.refused))
            .collect::<Vec<_>>()
    };
    // Before its row.
    let started = ms(SystemTime::now());
    let way = rec.sending(&raw).unwrap();
    rec.refused(&*way);
    drop(way);
    assert_eq!(rec.unlinked().of(p.id()).len(), 1, "a doubt without a row");
    see(1, started, HistoryOutcome::Failed);
    rec.flush().await;
    assert_eq!(marked().await, [(1, true)]);
    assert!(rec.unlinked().of(p.id()).is_empty());
    // After the pending row has its link, stored or still in the queue.
    for (id, stored) in [(2, true), (3, false)] {
        tokio::time::sleep(Duration::from_millis(3)).await;
        let started = ms(SystemTime::now());
        let way = rec.sending(&raw).unwrap();
        see(id, started, HistoryOutcome::Pending);
        if stored {
            rec.flush().await;
            assert_eq!(marked().await.last(), Some(&(id, false)));
        }
        let rev = rec.revision();
        rec.refused(&*way);
        drop(way);
        see(id, started, HistoryOutcome::Failed);
        rec.flush().await;
        assert_eq!(marked().await.last(), Some(&(id, true)));
        assert_ne!(rec.revision(), rev, "the view looks again");
        assert!(rec.unlinked().of(p.id()).is_empty());
    }
    assert_eq!(marked().await.len(), 3);
}

/// One refused try does not mark a row whose other try was taken, whether
/// the row has its link before the refusal or after it.
#[tokio::test]
async fn a_refusal_marks_its_own_send_only() {
    for linked_first in [true, false] {
        let p = payload(&ids());
        let (rec, store) = recorder(&p).await;
        let raw = planting_request(&p, "");
        let (to, source) = (shop(), ToolSource::Proxy);
        let started = ms(SystemTime::now());
        let see = |outcome| {
            rec.observe_unanswered(HistoryId(1), &source, &to, started, &raw, None, outcome);
        };
        let first = rec.sending(&raw).unwrap();
        if linked_first {
            see(HistoryOutcome::Pending);
        }
        // Its connection dies; the next try is refused.
        drop(first);
        let second = rec.sending(&raw).unwrap();
        rec.refused(&*second);
        drop(second);
        see(HistoryOutcome::Failed);
        rec.flush().await;
        let rows = store.plantings().await.unwrap();
        assert_eq!(rows[p.id()].len(), 1);
        assert!(!rows[p.id()][0].refused, "linked first: {linked_first}");
        // A try after the pending row got its link stays a doubt: the link
        // tells of the first only.
        let open = rec.unlinked().of(p.id()).len();
        assert_eq!(open, usize::from(linked_first));
    }
}

/// What could not be marked makes everything a doubt, not certain.
#[tokio::test]
async fn a_mark_that_is_lost_is_a_doubt_about_all() {
    let p = payload(&ids());
    let (rec, _store) = recorder(&p).await;
    assert!(rec.unlinked().of(p.id()).is_empty());
    rec.0.sends.doubt_all(ts(100));
    rec.0.sends.doubt_all(ts(50));
    assert_eq!(rec.unlinked().of(p.id()), [UNIX_EPOCH..=ts(100)]);
}

fn ts(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

/// A scan that repeats a request with the user's payload can be behind the
/// next hit; the scan's own payloads get no links.
#[tokio::test]
async fn a_probe_with_a_planted_payload_is_linked() {
    let gen = ids();
    let (user, scan) = (payload(&gen), payload(&gen));
    let (rec, store) = recorder(&user).await;
    let raw = planting_request(&user, &format!("{scan} "));
    let to = &shop();
    let first = planting_request(&user, "");
    rec.observe_insert_at(HistoryId(1), &ToolSource::Recast, to, 1_000, &first, None);
    rec.observe_insert_at(HistoryId(2), &ToolSource::Scanner, to, 2_000, &raw, None);
    rec.flush().await;
    let all = store.plantings().await.unwrap();
    assert_eq!(all[user.id()].len(), 2);
    assert!(!all.contains_key(scan.id()));
}

/// SIGNALSR2-5: the hits of a big scan do not push the user's off the page.
#[tokio::test]
async fn a_scans_hits_are_not_read_unless_asked_for() {
    let store = OastStore::open_in_memory().await.unwrap();
    let gen = ids();
    let user = payload(&gen);
    let scans: Vec<Payload> = (0..50).map(|_| payload(&gen)).collect();
    let note = |n: usize| format!("Scan 7 · ssrf · url · payload {n}");
    assert!(crate::signals::is_scan_note(&note(1)));
    let mut batch = Vec::new();
    let mut n = 0;
    let mut hit = |p: &Payload| {
        n += 1;
        let at = UNIX_EPOCH + Duration::from_secs(n);
        let i = crate::oast::Interaction {
            no_server_time: false,
            id: crate::oast::InteractionId::new(format!("i{n}")),
            kind: crate::oast::InteractionKind::Dns,
            at,
            client_ip: std::net::IpAddr::from([192, 0, 2, 1]),
            client_port: 1,
            dns: None,
            http: None,
            smtp: None,
            payload_id: p.id().clone(),
            custom_data: None,
            server: None,
            provider: None,
        };
        (i, at)
    };
    batch.push(hit(&user));
    for (i, p) in scans.iter().enumerate() {
        let (payload, created) = (p.clone(), UNIX_EPOCH);
        let note = Some(note(i));
        let row = PayloadRecord {
            payload,
            created,
            note,
        };
        store.record_payload(row).await.unwrap();
        batch.extend([hit(p), hit(p)]);
    }
    store.insert_interactions(batch).await.unwrap();
    let all = store.ends_per_payload(None, None, 16, 256, 20).await;
    let all = all.unwrap();
    assert_eq!((all.rows.len(), all.hidden), (1, 0));
    assert_eq!(all.rows[0].interaction.payload_id, *user.id());
    let asked = store.ends_per_payload(Some(scans[3].id().clone()), None, 16, 256, 20);
    assert_eq!(asked.await.unwrap().rows.len(), 2);
    let not = Some(user.id().clone());
    let rest = store
        .ends_per_payload(None, not, 16, 256, 20)
        .await
        .unwrap();
    assert_eq!((rest.rows.len(), rest.hidden), (0, 0));
}

proptest::proptest! {
    #[test]
    fn untrusted_bytes_never_panic(bytes in proptest::collection::vec(proptest::num::u8::ANY, 0..400), path in ".*") {
        let gen = ids();
        let p = gen.next_id().unwrap();
        let known = KnownClients::default();
        known.learn(&p);
        let mut raw = bytes.clone();
        raw.extend_from_slice(p.correlation().as_bytes());
        raw.extend_from_slice(&bytes);
        let _ = known.find(&raw);
        let _ = carries(&raw, &p);
        let shown = redact_path(&path);
        proptest::prop_assert!(!shown.chars().any(char::is_control));
    }
}

/// Oracle opens a new store each time it starts; a client registered then is
/// known to that store alone.
#[tokio::test]
async fn a_restarted_oracle_gets_the_links() {
    let old = payload(&ids());
    let new = payload(&ids());
    let (rec, first) = recorder(&old).await;
    let send = |entry: i64, p: &Payload| {
        let raw = format!("GET /?u={p} HTTP/1.1\r\nHost: shop.test\r\n\r\n");
        let id = HistoryId(entry);
        rec.observe_insert_at(
            id,
            &ToolSource::Recast,
            &shop(),
            5_000,
            raw.as_bytes(),
            None,
        );
    };
    send(1, &old);
    let second = OastStore::open_in_memory().await.unwrap();
    rec.attach(second.clone());
    second.known_clients().learn(new.id());
    send(2, &new);
    rec.flush().await;
    assert_eq!(
        first.plantings().await.unwrap()[old.id()].len(),
        1,
        "written to its own"
    );
    assert_eq!(second.plantings().await.unwrap()[new.id()].len(), 1);
}

#[tokio::test]
async fn a_noisy_payload_does_not_push_the_others_out() {
    let store = OastStore::open_in_memory().await.unwrap();
    let gen = ids();
    let (quiet, noisy) = (payload(&gen), payload(&gen));
    let hit = |n: u64, p: &Payload| {
        let at = UNIX_EPOCH + Duration::from_secs(n);
        let i = crate::oast::Interaction {
            no_server_time: false,
            id: crate::oast::InteractionId::new(format!("i{n}")),
            kind: crate::oast::InteractionKind::Dns,
            at,
            client_ip: std::net::IpAddr::from([192, 0, 2, 1]),
            client_port: 1,
            dns: None,
            http: None,
            smtp: None,
            payload_id: p.id().clone(),
            custom_data: None,
            server: None,
            provider: None,
        };
        (i, at)
    };
    let mut batch = vec![hit(0, &quiet)];
    batch.extend((1..=500).map(|n| hit(n, &noisy)));
    store.insert_interactions(batch).await.unwrap();
    let ends = store.ends_per_payload(None, None, 4, 10, 12).await.unwrap();
    assert_eq!(ends.rows.len(), 12);
    let of = |p: &Payload| {
        let mut seqs: Vec<i64> = ends
            .rows
            .iter()
            .filter(|r| r.interaction.payload_id == *p.id())
            .map(|r| r.seq.0)
            .collect();
        seqs.sort_unstable();
        seqs
    };
    assert_eq!(of(&quiet), [1]);
    let kept = of(&noisy);
    assert_eq!((kept[0], kept[kept.len() - 1]), (2, 501), "first and last");
    let (after, unread) = ends.unread[noisy.id()];
    assert_eq!(unread, 500 - kept.len());
    assert!(kept.contains(&after.0) && !kept.contains(&(after.0 + 1)));
    let alone = store
        .ends_per_payload(Some(noisy.id().clone()), None, 1_000, 1_000, 2_000)
        .await
        .unwrap();
    assert_eq!(alone.rows.len(), 500);
    assert!(alone.unread.is_empty());
}
