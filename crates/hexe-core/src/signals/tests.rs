use super::*;
use crate::canary::HitExchange;
use crate::oast::store::PayloadRecord;
use crate::oast::{IdGenerator, InteractionId, Payload, SecretKey, ServerLocation};

fn at(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

fn ids() -> IdGenerator {
    IdGenerator::new(SecretKey::generate().unwrap().correlation_id()).unwrap()
}

fn made(gen: &IdGenerator, custom: Option<&str>, note: Option<&str>, when: u64) -> PayloadSummary {
    PayloadSummary {
        record: PayloadRecord {
            payload: Payload::new(
                gen.next_id().unwrap(),
                custom,
                Some(ServerLocation::new("oast.test")),
            )
            .unwrap(),
            created: at(when),
            note: note.map(str::to_owned),
        },
        hits: 0,
    }
}

fn id(p: &PayloadSummary) -> PayloadId {
    p.record.payload.id().clone()
}

fn call(p: &PayloadId, seq: i64, kind: InteractionKind, when: u64) -> InteractionSummary {
    InteractionSummary {
        no_server_time: false,
        seq: OastSeq(seq),
        id: InteractionId::new(format!("i{seq}")),
        kind,
        payload_id: p.clone(),
        custom_data: None,
        client_ip: IpAddr::from([203, 0, 113, 7]),
        client_port: 4444,
        server_at: at(when),
        received_at: at(when),
        server: None,
        detail: "A query".into(),
    }
}

/// [`call`] that the server saw at `server` and HEXE fetched at `received`.
fn fetched(p: &PayloadId, seq: i64, server: u64, received: u64) -> InteractionSummary {
    InteractionSummary {
        no_server_time: false,
        server_at: at(server),
        ..call(p, seq, InteractionKind::Http, received)
    }
}

/// A 407 that the target itself may have written: the request stays a
/// candidate and makes neither itself nor another one certain.
#[test]
fn a_refused_request_is_a_doubt() {
    let gen = ids();
    let p = made(&gen, None, None, 1);
    // The hit is at 1000; `(sent, refused)`.
    let judge = |sent: &[(u64, bool)]| {
        let links = sent.iter().zip(1..).map(|((t, refused), entry)| Planting {
            refused: *refused,
            ..link(&id(&p), entry, "shop.test", *t)
        });
        let snap = build(Sources {
            interactions: vec![fetched(&id(&p), 1, 1_000, 1_001)],
            plantings: HashMap::from([(id(&p), links.collect())]),
            payloads: vec![p.clone()],
            ..Sources::default()
        });
        (snap.hits[0].cause_of(0), snap.hits[0].candidates(0))
    };
    assert_eq!(judge(&[(990, false)]), (Cause::Request(0), vec![0]));
    assert_eq!(judge(&[(990, true)]), (Cause::Unsure, vec![0]));
    // The other one is not certain either; it may stand out.
    assert_eq!(
        judge(&[(900, false), (990, true)]),
        (Cause::Unsure, vec![1, 0])
    );
    assert_eq!(judge(&[(980, true), (990, false)]).0, Cause::Unsure);
    assert_eq!(judge(&[(100, true), (990, false)]).0, Cause::Probably(1));
    // A refused one stands out for nothing.
    assert_eq!(judge(&[(100, false), (990, true)]).0, Cause::Unsure);
}

/// HEXE's own load that was refused did not surely call: the call is not
/// marked as HEXE's own, and names no request.
#[test]
fn a_refused_own_load_is_a_doubt() {
    let gen = ids();
    let p = made(&gen, None, None, 100);
    let host = p.record.payload.to_string();
    let load = Planting {
        refused: true,
        ..link(&id(&p), 1, &host, 210)
    };
    let snap = build(Sources {
        interactions: vec![fetched(&id(&p), 1, 211, 212)],
        plantings: HashMap::from([(id(&p), vec![load, link(&id(&p), 2, "shop.test", 205)])]),
        payloads: vec![p.clone()],
        ..Sources::default()
    });
    let hit = &snap.hits[0];
    assert!(matches!(
        hit.returns[0].via,
        Via::Callback { own: false, .. }
    ));
    assert_eq!(hit.cause_of(0), Cause::Unsure);
}

/// The cause of the oldest-numbered callback of `calls`, given requests sent
/// at `sent`.
fn cause(sent: &[u64], calls: impl Fn(&PayloadId) -> Vec<InteractionSummary>) -> Cause {
    cause_of(1, sent, None, calls)
}

/// The cause of callback `seq` of `calls`, given requests sent at `sent` and
/// one at `running` that no link tells of.
fn cause_of(
    seq: i64,
    sent: &[u64],
    running: Option<u64>,
    calls: impl Fn(&PayloadId) -> Vec<InteractionSummary>,
) -> Cause {
    judged(seq, sent, running, calls).0
}

/// [`cause_of`] with the candidates' places in `sent`.
fn judged(
    seq: i64,
    sent: &[u64],
    running: Option<u64>,
    calls: impl Fn(&PayloadId) -> Vec<InteractionSummary>,
) -> (Cause, Vec<usize>) {
    let gen = ids();
    let p = made(&gen, None, None, 1);
    let links = sent
        .iter()
        .zip(1..)
        .map(|(t, entry)| link(&id(&p), entry, "shop.test", *t))
        .collect();
    let snap = build(Sources {
        interactions: calls(&id(&p)),
        plantings: HashMap::from([(id(&p), links)]),
        unlinked: running.map_or_else(Unlinked::default, |t| Unlinked::one(id(&p), at(t))),
        payloads: vec![p],
        ..Sources::default()
    });
    let found = snap.hits.iter().find_map(|c| {
        let is = |r: &Return| matches!(r.via, Via::Callback { seq: OastSeq(n), .. } if n == seq);
        let i = c.returns.iter().position(is)?;
        Some((c.cause_of(i), c.candidates(i)))
    });
    found.unwrap()
}

fn link(p: &PayloadId, entry: i64, host: &str, when: u64) -> Planting {
    Planting {
        payload: p.clone(),
        entry: HistoryId(entry),
        source: ToolSource::Recast,
        method: "POST".into(),
        host: host.into(),
        path: "/api/import".into(),
        at: at(when),
        span: 5..38,
        refused: false,
    }
}

fn canary(label: &str) -> Canary {
    Canary::create(label).unwrap()
}

fn canary_hit(c: &Canary, txn: i64, side: Side, seen: Option<u64>) -> CanaryHit {
    CanaryHit {
        canary: c.id.clone(),
        txn: txn.into(),
        source: ToolSource::Proxy,
        side,
        form_index: 0,
        form_label: "raw".into(),
        byte_range: 4..19,
        exchange: HitExchange {
            method: "GET".into(),
            host: "shop.test".into(),
            path: "/search?q=secret".into(),
            seen: seen.map(at),
            started: None,
        },
    }
}

#[test]
fn a_dns_lookup_and_its_request_are_one_card_that_leads_to_the_request() {
    let gen = ids();
    let p = made(&gen, Some("ssrf1"), Some("Copied"), 100);
    let snap = build(Sources {
        interactions: vec![
            call(&id(&p), 2, InteractionKind::Http, 203),
            call(&id(&p), 1, InteractionKind::Dns, 202),
        ],
        plantings: HashMap::from([(id(&p), vec![link(&id(&p), 212, "shop.test", 110)])]),
        payloads: vec![p.clone()],
        ..Sources::default()
    });
    let [c] = &snap.hits[..] else {
        panic!("one card: {snap:?}");
    };
    assert_eq!(c.name, "ssrf1");
    assert_eq!((c.counts.dns, c.counts.http, c.counts.total()), (1, 1, 2));
    assert_eq!(c.latest(), Some(at(203)));
    assert_eq!(c.plant_of(0), Some(0));
    assert_eq!(c.plants[0].entry, HistoryId(212));
    assert!(!c.only_own());
    assert!(snap.waiting.is_empty(), "it came back");
}

#[test]
fn a_later_call_is_a_card_of_its_own_and_keys_are_stable() {
    let gen = ids();
    let p = made(&gen, None, None, 1);
    let rows = |last: i64| {
        (1..=last)
            .map(|n| {
                let when = if n < 3 {
                    100
                } else {
                    100 + BURST_GAP.as_secs() + 1
                };
                call(&id(&p), n, InteractionKind::Dns, when)
            })
            .collect::<Vec<_>>()
    };
    let keys = |last| {
        build(Sources {
            interactions: rows(last),
            payloads: vec![p.clone()],
            ..Sources::default()
        })
        .hits
        .into_iter()
        .map(|c| c.key.first)
        .collect::<Vec<_>>()
    };
    assert_eq!(keys(2), [1]);
    assert_eq!(keys(3), [3, 1], "newest first");
    assert_eq!(keys(4), [3, 1], "a growing burst keeps its key");
}

/// The older request may call back late: neither is certain, the newest
/// before the hit is the likeliest.
#[test]
fn of_two_requests_none_is_named_and_the_likeliest_comes_first() {
    let call = |p: &PayloadId| vec![fetched(p, 1, 26, 27)];
    assert_eq!(
        judged(1, &[10, 20, 300], None, call),
        (Cause::Unsure, vec![1, 0])
    );
    // A day apart the newer one is likely, and still not certain.
    let call = |p: &PayloadId| vec![fetched(p, 1, 90_001, 90_002)];
    assert_eq!(cause(&[10, 90_000], call), Cause::Probably(1));
}

/// The threshold of `docs/ux/signals.md` §4, at its edges.
#[test]
fn one_request_is_likely_when_it_clearly_stands_out() {
    let call = |p: &PayloadId| vec![fetched(p, 1, 1_000, 1_002)];
    // At most 60 s before the hit, all others at least 10 minutes.
    assert_eq!(cause(&[100, 400, 940], call), Cause::Probably(2));
    assert_eq!(cause(&[400, 939], call), Cause::Unsure);
    assert_eq!(cause(&[401, 999], call), Cause::Unsure);
    // Sent after the hit, but before HEXE had it: the clock may be wrong.
    assert_eq!(cause(&[100, 999, 1_001], call), Cause::Unsure);
    // Sent long after: no candidate at all.
    assert_eq!(cause(&[100, 999, 2_000], call), Cause::Probably(1));
    // One without a row may be the cause, however old it is.
    assert_eq!(cause_of(1, &[100, 999], Some(50), call), Cause::Unsure);
    // Without a server time nobody knows how long the hit waited.
    let undated = |p: &PayloadId| {
        let mut i = fetched(p, 1, 990, 1_000);
        i.no_server_time = true;
        vec![i]
    };
    assert_eq!(cause(&[100, 999], undated), Cause::Unsure);
}

/// A likely request is shown, and never handed out as the certain one.
#[test]
fn a_likely_request_is_no_certain_link() {
    let gen = ids();
    let p = made(&gen, None, None, 1);
    let links = vec![
        link(&id(&p), 1, "shop.test", 100),
        link(&id(&p), 2, "shop.test", 990),
    ];
    let snap = build(Sources {
        interactions: vec![fetched(&id(&p), 1, 1_000, 1_002)],
        plantings: HashMap::from([(id(&p), links)]),
        payloads: vec![p],
        ..Sources::default()
    });
    let card = &snap.hits[0];
    assert_eq!((card.plant_of(0), card.likely_of(0)), (None, Some(1)));
    assert_eq!(card.candidates(0), [1, 0]);
    let filed = |n: usize| {
        let (draft, note) = finding::draft(card, card.plants.get(n), None).unwrap();
        let crate::findings::NewEvidenceKind::Note { text } = note.kind else {
            panic!("a note");
        };
        (draft.title, text)
    };
    let (title, note) = filed(1);
    assert_eq!(title, "HTTP callback, probably after POST /api/import");
    assert!(note.contains("probably behind the callbacks"), "{note}");
    assert!(!note.contains("only request"), "{note}");
    // The user's own pick.
    let (title, note) = filed(0);
    assert_eq!(title, "HTTP callback after POST /api/import");
    assert!(note.contains("not certain that this request"), "{note}");
}

#[test]
fn a_hit_is_never_put_down_to_a_later_request() {
    assert_eq!(
        cause(&[90], |p| vec![fetched(p, 1, 49, 50)]),
        Cause::Unknown
    );
    // Fetched long after: the request went out in between.
    assert_ne!(
        cause(&[600], |p| vec![fetched(p, 1, 50, 3_600)]),
        Cause::Request(0)
    );
    // One server time that is plainly wrong does not help it either.
    assert_eq!(
        cause(&[90], |p| vec![fetched(p, 1, 500, 50)]),
        Cause::Unknown
    );
}

/// The server's time counts, not the time HEXE fetched the hit.
#[test]
fn a_request_sent_before_the_fetch_but_after_the_hit_is_not_the_cause() {
    // 22 s may be a late fetch or a clock that is behind; that the clocks
    // agreed at another time does not settle it.
    let alone = |p: &PayloadId| vec![fetched(p, 1, 8, 30)];
    let prompt = |p: &PayloadId| vec![fetched(p, 1, 8, 30), fetched(p, 2, 100, 101)];
    assert_eq!(cause(&[1, 20], alone), Cause::Unsure);
    assert_eq!(cause(&[1, 20], prompt), Cause::Unsure);
    // Nothing was sent in between: it does not matter.
    assert_eq!(cause(&[1, 40], alone), Cause::Request(0));
}

#[test]
fn a_request_that_may_be_later_than_the_hit_is_a_doubt() {
    // Sent just after HEXE had the hit: our own clock may have been set.
    let call = |p: &PayloadId| vec![fetched(p, 1, 13, 14)];
    assert_eq!(cause(&[10, 18], call), Cause::Unsure);
    assert_eq!(cause(&[10, 20], call), Cause::Request(0));
    // The only one, and the server's time is a little earlier.
    let call = |p: &PayloadId| vec![fetched(p, 1, 9, 12)];
    assert_eq!(cause(&[10], call), Cause::Request(0));
    // Much earlier: it seems to be no cause at all.
    let call = |p: &PayloadId| vec![fetched(p, 1, 9, 60)];
    assert_eq!(cause(&[30], call), Cause::Unsure);
}

/// A server ten minutes ahead: what HEXE received shows it.
#[test]
fn a_server_clock_that_is_ahead_is_corrected() {
    let calls = |p: &PayloadId| vec![fetched(p, 1, 702, 103), fetched(p, 2, 901, 302)];
    assert_eq!(cause(&[100, 200], calls), Cause::Request(0));
}

/// One callback with a wrong time does not move the later ones, and does not
/// make the wrong request certain (SIGNALSR2-1).
#[test]
fn one_wrong_server_time_does_not_shift_the_other_hits() {
    let sent = [100, 999];
    let calls = |p: &PayloadId| vec![fetched(p, 1, 500, 50), fetched(p, 2, 1_000, 1_001)];
    assert_eq!(cause_of(2, &sent, None, calls), Cause::Unsure);
    // Two of them: the later hit is still not the older request's.
    let calls = |p: &PayloadId| {
        vec![
            fetched(p, 1, 500, 50),
            fetched(p, 2, 520, 70),
            fetched(p, 3, 1_000, 1_001),
        ]
    };
    assert_eq!(cause_of(3, &sent, None, calls), Cause::Unsure);
}

/// A single callback does not correct a clock, two fetches do; that orders
/// the candidates and names none.
#[test]
fn a_clock_is_corrected_only_by_two_fetches() {
    let sent = [1_000, 1_300];
    let one = |p: &PayloadId| vec![fetched(p, 1, 1_601, 1_002), fetched(p, 2, 1_701, 1_402)];
    assert_eq!(judged(2, &sent, None, one), (Cause::Unsure, vec![1, 0]));
    let two = |p: &PayloadId| {
        let mut rows = one(p);
        rows.push(fetched(p, 3, 1_801, 1_202));
        rows
    };
    // It happened at 1102.
    assert_eq!(judged(2, &sent, None, two), (Cause::Unsure, vec![0, 1]));
}

/// Once in step, later minutes behind: the time between is open.
#[test]
fn a_server_clock_that_falls_behind_later_is_not_trusted() {
    let calls = |p: &PayloadId| vec![fetched(p, 1, 500, 501), fetched(p, 2, 700, 1_001)];
    assert_eq!(cause_of(2, &[600, 999], None, calls), Cause::Unsure);
}

/// A request on its way when the hit came in is a candidate (SIGNALSR2-2).
#[test]
fn a_hit_during_a_request_is_not_put_down_to_the_one_before() {
    let call = |p: &PayloadId| vec![fetched(p, 1, 301, 305)];
    assert_eq!(cause_of(1, &[10], Some(300), call), Cause::Unsure);
    assert_eq!(cause_of(1, &[], Some(300), call), Cause::Unsure);
    assert_eq!(cause_of(1, &[290], Some(200), call), Cause::Unsure);
    // Sent after the hit: no doubt.
    assert_eq!(cause_of(1, &[10], Some(400), call), Cause::Request(0));
}

/// A stand-in for the server's time is not read as one, however far it is
/// from the time of the fetch (SIGNALSR2-8).
#[test]
fn a_stand_in_time_is_no_server_time() {
    let gen = ids();
    let p = made(&gen, None, None, 1);
    for (stand_in, want) in [(false, at(8)), (true, at(30))] {
        let mut i = fetched(&id(&p), 1, 8, 30);
        i.no_server_time = stand_in;
        let snap = build(Sources {
            interactions: vec![i],
            payloads: vec![p.clone()],
            ..Sources::default()
        });
        assert_eq!(snap.hits[0].returns[0].at, Some(want));
    }
}

/// A row from before the flag has a stand-in too: a time a few milliseconds
/// from the fetch. A server clock that is ahead does not move it.
#[test]
fn an_old_stand_in_time_is_not_corrected() {
    let old = |p: &PayloadId| {
        let mut row = fetched(p, 3, 1_300, 1_300);
        row.server_at -= Duration::from_millis(20);
        vec![
            fetched(p, 1, 1_601, 1_002),
            fetched(p, 2, 1_801, 1_202),
            row,
        ]
    };
    assert_eq!(dated(3, old), Some(at(1_300)));
}

/// Two fetches show a clock that is ten minutes ahead. That dates the hits
/// around them; two hours later the clock may have been set right.
#[test]
fn a_clock_is_corrected_only_near_the_fetches_that_show_it() {
    let calls = |late: u64| {
        move |p: &PayloadId| {
            vec![
                fetched(p, 1, 1_601, 1_002),
                fetched(p, 2, 1_801, 1_202),
                fetched(p, 3, late, late + 300),
            ]
        }
    };
    assert_eq!(dated(3, calls(1_900)), Some(at(1_900 - 599)));
    assert_eq!(dated(3, calls(9_000)), Some(at(9_000)));
}

/// When callback `seq` of `calls` is said to have happened.
fn dated(
    seq: i64,
    calls: impl FnOnce(&PayloadId) -> Vec<InteractionSummary>,
) -> Option<SystemTime> {
    let p = made(&ids(), None, None, 1);
    let snap = build(Sources {
        interactions: calls(&id(&p)),
        payloads: vec![p],
        ..Sources::default()
    });
    let is = |r: &&Return| matches!(r.via, Via::Callback { seq: OastSeq(n), .. } if n == seq);
    let all = snap.hits.iter().flat_map(|c| &c.returns);
    all.clone().find(is).and_then(|r| r.at)
}

/// A payload older than the links may have been sent before them, and HEXE's
/// own load may be behind a call long after it.
#[test]
fn what_was_not_recorded_is_a_doubt() {
    let gen = ids();
    let p = made(&gen, None, None, 100);
    let host = p.record.payload.to_string();
    let judge = |since: u64, own: bool| {
        let mut links = vec![link(&id(&p), 2, "shop.test", 250)];
        if own {
            links.insert(0, link(&id(&p), 1, &host, 210));
        }
        let snap = build(Sources {
            interactions: vec![fetched(&id(&p), 1, 9_000, 9_001)],
            plantings: HashMap::from([(id(&p), links)]),
            payloads: vec![p.clone()],
            links: PlantedTotals {
                dropped: 0,
                since: Some(at(since)),
            },
            ..Sources::default()
        });
        snap.hits[0].cause_of(0)
    };
    assert_eq!(judge(50, false), Cause::Request(0));
    assert_eq!(judge(200, false), Cause::Unsure);
    assert_eq!(judge(50, true), Cause::Unsure);
}

#[test]
fn a_hit_without_a_server_time_names_a_request_only_when_there_is_one() {
    let call = |p: &PayloadId| vec![call(p, 1, InteractionKind::Dns, 50)];
    assert_eq!(cause(&[10], call), Cause::Request(0));
    assert_eq!(cause(&[10, 20], call), Cause::Unsure);
}

/// The night's hits, fetched together in the morning, are not one event, and
/// HEXE's own load the evening before is still recognised.
#[test]
fn hits_fetched_together_are_told_apart_by_the_servers_time() {
    let gen = ids();
    let p = made(&gen, None, None, 1);
    let host = p.record.payload.to_string();
    let snap = build(Sources {
        interactions: vec![
            fetched(&id(&p), 1, 100, 40_000),
            fetched(&id(&p), 2, 9_000, 40_000),
        ],
        plantings: HashMap::from([(id(&p), vec![link(&id(&p), 7, &host, 99)])]),
        payloads: vec![p],
        ..Sources::default()
    });
    let own: Vec<_> = snap.hits.iter().map(Card::only_own).collect();
    assert_eq!(own, [false, true], "newest first");
}

#[test]
fn an_echo_is_not_put_down_to_a_request_after_it() {
    let c = canary("admin-id");
    let snap = build(Sources {
        canary_hits: vec![
            canary_hit(&c, 10, Side::Response, Some(50)),
            canary_hit(&c, 20, Side::Request, Some(60)),
        ],
        canaries: vec![c],
        ..Sources::default()
    });
    assert_eq!(snap.hits[0].cause_of(0), Cause::Unknown);
}

/// Echoes and sightings follow the rule of the callbacks.
#[test]
fn an_echo_names_a_request_only_when_there_is_one() {
    let c = canary("admin-id");
    let judge = |sent: &[(i64, u64)], echo: (i64, u64)| {
        let mut canary_hits = vec![canary_hit(&c, echo.0, Side::Response, Some(echo.1))];
        let sent = sent
            .iter()
            .map(|(n, t)| canary_hit(&c, *n, Side::Request, Some(*t)));
        canary_hits.extend(sent);
        let snap = build(Sources {
            canary_hits,
            canaries: vec![c.clone()],
            ..Sources::default()
        });
        (snap.hits[0].cause_of(0), snap.hits[0].candidates(0))
    };
    let echo = (10, 1_000);
    assert_eq!(judge(&[(1, 100)], echo), (Cause::Request(0), vec![0]));
    assert_eq!(
        judge(&[(1, 900), (2, 990)], echo),
        (Cause::Unsure, vec![1, 0])
    );
    assert_eq!(judge(&[(1, 100), (2, 990)], echo).0, Cause::Probably(1));
    // Its own request carried the canary: likely, a stored one is possible.
    assert_eq!(judge(&[(10, 1_000)], echo).0, Cause::Request(0));
    assert_eq!(
        judge(&[(1, 990), (10, 1_000)], echo),
        (Cause::Probably(1), vec![1, 0])
    );
    // A request that ran while the echo's did, though its row is newer.
    assert_eq!(judge(&[(1, 900), (12, 995)], echo).0, Cause::Unsure);
    assert_eq!(judge(&[(12, 1_060)], echo).0, Cause::Unknown);
}

/// A canary's request with a 407 follows the rule of the payloads.
#[test]
fn a_refused_canary_request_is_a_doubt() {
    let c = canary("admin-id");
    let judge = |sent: &[(i64, u64)], refused: &[i64]| {
        let mut canary_hits = vec![canary_hit(&c, 10, Side::Response, Some(1_000))];
        let sent = sent.iter();
        canary_hits.extend(sent.map(|(n, t)| canary_hit(&c, *n, Side::Request, Some(*t))));
        let snap = build(Sources {
            canary_hits,
            canaries: vec![c.clone()],
            refused: refused.iter().map(|n| HistoryId(*n)).collect(),
            ..Sources::default()
        });
        (snap.hits[0].cause_of(0), snap.hits[0].candidates(0))
    };
    assert_eq!(judge(&[(1, 990)], &[]), (Cause::Request(0), vec![0]));
    assert_eq!(judge(&[(1, 990)], &[1]), (Cause::Unsure, vec![0]));
    let two = [(1, 900), (2, 990)];
    assert_eq!(judge(&two, &[2]), (Cause::Unsure, vec![1, 0]));
    assert_eq!(judge(&[(1, 100), (2, 990)], &[2]).0, Cause::Unsure);
    assert_eq!(judge(&[(1, 100), (2, 990)], &[1]).0, Cause::Probably(1));
}

/// The times of a slow exchange: sent at its start, echoed at its end.
#[test]
fn an_echo_counts_from_the_answer_and_a_plant_from_its_send() {
    let c = canary("admin-id");
    let mut slow = canary_hit(&c, 2, Side::Request, Some(1_100));
    slow.exchange.started = Some(at(990));
    let snap = build(Sources {
        canary_hits: vec![
            canary_hit(&c, 1, Side::Request, Some(950)),
            canary_hit(&c, 3, Side::Response, Some(1_000)),
            slow,
        ],
        canaries: vec![c],
        ..Sources::default()
    });
    assert_eq!(snap.hits[0].cause_of(0), Cause::Unsure);
    assert_eq!(snap.hits[0].candidates(0), [1, 0]);
}

/// Old rows have no times: their order names one only when it is alone.
#[test]
fn an_undated_echo_names_only_a_lone_request_before_it() {
    let c = canary("admin-id");
    let judge = |sent: &[i64]| {
        let mut canary_hits = vec![canary_hit(&c, 10, Side::Response, None)];
        canary_hits.extend(sent.iter().map(|n| canary_hit(&c, *n, Side::Request, None)));
        let snap = build(Sources {
            canary_hits,
            canaries: vec![c.clone()],
            ..Sources::default()
        });
        snap.hits[0].cause_of(0)
    };
    assert_eq!(judge(&[4]), Cause::Request(0));
    assert_eq!(judge(&[4, 5]), Cause::Unsure);
    assert_eq!(judge(&[11]), Cause::Unsure);
    assert_eq!(judge(&[]), Cause::Unknown);
}

/// Requests cut from a canary's card are still possible causes.
#[test]
fn an_echo_with_dropped_requests_is_not_sure() {
    let c = canary("cookie");
    let n = i64::try_from(MAX_PLANTS).unwrap() + 1;
    let mut canary_hits: Vec<_> = (1..=n)
        .map(|t| canary_hit(&c, t, Side::Request, Some(u64::try_from(t).unwrap() * 10)))
        .collect();
    canary_hits.push(canary_hit(&c, n + 1, Side::Response, Some(21)));
    let snap = build(Sources {
        canary_hits,
        canaries: vec![c],
        ..Sources::default()
    });
    assert_eq!(snap.hits[0].cause_of(0), Cause::Unsure);
}

#[test]
fn a_payload_asked_for_has_a_card_whoever_made_it() {
    let gen = ids();
    let scan = made(&gen, None, Some("Scan 7 · ssrf · url · payload 1"), 9);
    let ritual = made(&gen, None, Some("Ritual #2 · request 1"), 9);
    let ask = |p: &PayloadSummary, calls: Vec<InteractionSummary>| {
        build(Sources {
            interactions: calls,
            payloads: vec![scan.clone(), ritual.clone()],
            asked: Some(id(p)),
            ..Sources::default()
        })
    };
    let snap = ask(&scan, vec![call(&id(&scan), 1, InteractionKind::Dns, 20)]);
    assert_eq!(snap.hits[0].key.token, Token::Payload(id(&scan)));
    let snap = ask(&ritual, Vec::new());
    assert_eq!(snap.waiting[0].key.token, Token::Payload(id(&ritual)));
    assert_eq!(snap.attacks.len(), 1, "and still counts in its attack");
}

#[test]
fn a_long_burst_keeps_its_first_call_and_counts_what_was_cut() {
    let gen = ids();
    let p = made(&gen, None, None, 1);
    let snap = build(Sources {
        interactions: (1..=300)
            .map(|n| call(&id(&p), n, InteractionKind::Dns, 100))
            .collect(),
        interactions_hidden: 7,
        unread: HashMap::from([(id(&p), (OastSeq(16), 7))]),
        payloads: vec![p],
        ..Sources::default()
    });
    let [c] = &snap.hits[..] else {
        panic!("one card");
    };
    assert_eq!(c.returns.len(), MAX_RETURNS);
    assert!(matches!(
        c.returns[0].via,
        Via::Callback {
            seq: OastSeq(1),
            ..
        }
    ));
    assert_eq!(c.cut, 44 + 7);
    assert_eq!(snap.hidden, 44 + 7);
}

/// The rows between the first and the newest calls are not read: the card
/// that goes on after them keeps its key at each new call (SIGNALSR2-3).
#[test]
fn a_payload_called_all_the_time_keeps_its_card() {
    let gen = ids();
    let p = made(&gen, None, None, 1);
    let read = |last: i64| {
        let newest = last - 255;
        let seqs = (1..=16).chain(newest..=last);
        let when = |n: i64| 100 + 15 * u64::try_from(n).unwrap();
        let mut calls: Vec<_> = seqs
            .map(|n| call(&id(&p), n, InteractionKind::Dns, when(n)))
            .collect();
        // One burst up to the gap.
        for c in &mut calls[..16] {
            (c.server_at, c.received_at) = (at(100), at(100));
        }
        for c in &mut calls[16..] {
            (c.server_at, c.received_at) = (at(9_000), at(9_000));
        }
        let unread = usize::try_from(newest - 17).unwrap();
        build(Sources {
            interactions: calls,
            unread: HashMap::from([(id(&p), (OastSeq(16), unread))]),
            payloads: vec![p.clone()],
            ..Sources::default()
        })
    };
    for last in [300, 301, 302] {
        let snap = read(last);
        let [c] = &snap.hits[..] else {
            panic!("one card");
        };
        assert_eq!(c.key.first, 1);
        assert_eq!(c.latest(), Some(at(9_000)));
    }
}

#[test]
fn a_call_after_hexes_own_load_is_marked_and_that_load_is_no_plant() {
    let gen = ids();
    let p = made(&gen, None, None, 1);
    let host = p.record.payload.to_string();
    let snap = build(Sources {
        interactions: vec![call(&id(&p), 1, InteractionKind::Http, 25)],
        plantings: HashMap::from([(id(&p), vec![link(&id(&p), 7, &host, 24)])]),
        payloads: vec![p],
        ..Sources::default()
    });
    assert!(snap.hits[0].only_own());
    assert!(snap.hits[0].plants.is_empty());
    assert_eq!(snap.hits[0].plant_of(0), None);
}

#[test]
fn a_literal_ip_server_is_the_oracle_not_a_target() {
    let gen = ids();
    let p = id(&made(&gen, None, None, 1));
    for (host, own) in [
        ("192.0.2.1", true),
        ("192.0.2.1:8080", true),
        ("192.0.2.10", false),
    ] {
        assert_eq!(
            to_oracle(&link(&p, 1, host, 1), Some("192.0.2.1")),
            own,
            "{host}"
        );
    }
    assert!(to_oracle(
        &link(&p, 1, "[2001:db8::1]:80", 1),
        Some("2001:db8::1")
    ));
}

#[test]
fn ritual_payloads_fold_and_scanner_payloads_stay_out() {
    let gen = ids();
    let mut payloads: Vec<_> = (1..=5)
        .map(|n| made(&gen, None, Some(&format!("Ritual #2 · request {n}")), n))
        .collect();
    payloads.push(made(&gen, None, Some("Scan 7 · ssrf · url · payload 1"), 9));
    payloads.push(made(&gen, Some("xxe"), None, 8));
    let hit = id(&payloads[2]);
    let scan = id(&payloads[5]);
    let snap = build(Sources {
        interactions: vec![
            call(&hit, 1, InteractionKind::Dns, 20),
            call(&scan, 2, InteractionKind::Dns, 20),
        ],
        payloads,
        ..Sources::default()
    });
    assert_eq!(snap.hits.len(), 1);
    assert_eq!(snap.hits[0].name, "Ritual #2 · request 3");
    let [a] = &snap.attacks[..] else {
        panic!("one attack: {snap:?}");
    };
    assert_eq!((a.name.as_str(), a.hit, a.total), ("Ritual #2", 1, 5));
    let names: Vec<_> = snap.waiting.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["xxe"]);
}

#[test]
fn the_notes_the_app_writes_are_recognised() {
    let note = crate::ritual::oracle::request_note(Some("Ritual #2"), 36);
    assert_eq!(attack_of(&note), Some("Ritual #2"));
    assert_eq!(attack_of("see request 5"), None);
    assert!(is_scan_note("Scan 3 · blind-ssrf · query · payload 2"));
    assert!(!is_scan_note("Scan the shop"));
}

#[test]
fn a_canary_is_planted_in_requests_and_comes_back_in_responses_and_the_dom() {
    let c = canary("admin-id");
    let quiet = canary("");
    let mut waiting = canary("sent");
    waiting.active = false;
    let seen = Sighting {
        n: 7,
        canary: c.id.clone(),
        sink: crate::canary::sightings::Sink::InnerHtml,
        url: "https://shop.test/profile".into(),
        frame_url: "https://shop.test/profile".into(),
        snippet: String::new(),
        stack: String::new(),
        when_ms: 60_000,
        seen_ms: 60_000,
        last_ms: 60_000,
        count: 1,
        page: Some(231),
    };
    let snap = build(Sources {
        sightings: vec![seen],
        canary_hits: vec![
            canary_hit(&c, 231, Side::Response, Some(50)),
            canary_hit(&c, 212, Side::Request, Some(40)),
            canary_hit(&c, 212, Side::Request, Some(40)),
            canary_hit(&c, 212, Side::Response, Some(40)),
            canary_hit(&waiting, 300, Side::Request, None),
        ],
        canaries: vec![c.clone(), quiet.clone(), waiting.clone()],
        ..Sources::default()
    });
    let [card] = &snap.hits[..] else {
        panic!("one card: {snap:?}");
    };
    assert_eq!(card.name, "admin-id");
    assert_eq!((card.plants.len(), card.counts.traffic), (1, 2));
    assert_eq!(card.counts.dom, 1);
    let page = Some(HistoryId(231));
    assert!(matches!(card.returns[2].via, Via::Dom { n: 7, page: p, .. } if p == page));
    assert_eq!(card.plants[0].path, "/search?q=…");
    assert_eq!(card.plant_of(0), Some(0), "the echo's own exchange");
    assert_eq!(card.plant_of(1), Some(0), "the request before it");
    assert_eq!(snap.waiting.len(), 2);
    let sent = snap.waiting.iter().find(|w| w.name == "sent").unwrap();
    assert!(!sent.active);
    assert_eq!(sent.plants[0].entry, HistoryId(300));
    assert!(snap.waiting.iter().any(|w| w.name == quiet.id.as_str()));
}

#[test]
fn many_returns_keep_the_newest_and_count_all() {
    let c = canary("echo");
    let n = i64::try_from(MAX_RETURNS).unwrap() + 10;
    let snap = build(Sources {
        canary_hits: (1..=n)
            .map(|t| canary_hit(&c, t, Side::Response, None))
            .collect(),
        canaries: vec![c],
        ..Sources::default()
    });
    let card = &snap.hits[0];
    assert_eq!(card.returns.len(), MAX_RETURNS);
    assert_eq!(card.counts.traffic, MAX_RETURNS + 10);
    let Via::Traffic { exchange, .. } = &card.returns[MAX_RETURNS - 1].via else {
        panic!("traffic");
    };
    assert_eq!(exchange.entry, HistoryId(n));
}

#[test]
fn caps_say_what_they_hid() {
    let gen = ids();
    let payloads = (0..MAX_WAITING + 4)
        .map(|n| made(&gen, None, None, n as u64))
        .collect();
    let snap = build(Sources {
        payloads,
        payloads_hidden: 3,
        interactions_hidden: 2,
        ..Sources::default()
    });
    assert_eq!(snap.waiting.len(), MAX_WAITING);
    assert_eq!(snap.hidden, 4 + 3 + 2);
}

/// SIGNALSR2-4.
#[test]
fn a_payload_asked_for_outlives_the_caps() {
    let gen = ids();
    let old = made(&gen, None, Some("Ritual #1 · request 1"), 1);
    let mut payloads = vec![old.clone()];
    payloads.extend((0..MAX_WAITING + 4).map(|n| made(&gen, None, None, 10 + n as u64)));
    let build = |asked: Option<PayloadId>, interactions| {
        build(Sources {
            payloads: payloads.clone(),
            asked,
            interactions,
            ..Sources::default()
        })
    };
    let has = |cards: &[Card]| {
        cards
            .iter()
            .any(|c| c.key.token == Token::Payload(id(&old)))
    };
    let snap = build(Some(id(&old)), Vec::new());
    assert!(has(&snap.waiting));
    assert_eq!(snap.waiting.len(), MAX_WAITING);
    // And as a hit, older than the cap's worth of other hits.
    let hits = |n: usize| {
        let mut rows = vec![call(&id(&old), 1, InteractionKind::Dns, 2)];
        let other = id(&payloads[1]);
        rows.extend((0..n).map(|i| {
            let (seq, when) = (i as i64 + 2, 1_000 + 60 * i as u64);
            call(&other, seq, InteractionKind::Dns, when)
        }));
        rows
    };
    let snap = build(Some(id(&old)), hits(MAX_CARDS + 1));
    assert!(has(&snap.hits));
    assert_eq!(snap.hits.len(), MAX_CARDS);
    assert!(!has(&build(None, hits(MAX_CARDS + 1)).hits));
}

/// The canary side of a snapshot is capped too (SIGNALSVIEW-7).
#[test]
fn a_canary_in_very_many_requests_keeps_the_newest() {
    let c = canary("cookie");
    let n = i64::try_from(MAX_PLANTS).unwrap() + 10;
    let snap = build(Sources {
        canary_hits: (1..=n)
            .map(|t| canary_hit(&c, t, Side::Request, Some(1)))
            .collect(),
        canaries: vec![c],
        ..Sources::default()
    });
    let plants = &snap.waiting[0].plants;
    assert_eq!(plants.len(), MAX_PLANTS);
    assert_eq!(plants.last().map(|p| p.entry), Some(HistoryId(n)));
    assert_eq!(snap.hidden, 10);
}

proptest::proptest! {
    /// Whatever the times and clocks: every hit is on exactly one card, and
    /// no request is named that was sent after HEXE had the hit.
    #[test]
    fn bursts_keep_every_hit(
        times in proptest::collection::vec((0u64..200, 0u64..200), 0..60),
        sent in proptest::collection::vec(0u64..200, 0..6),
        note in ".{0,80}",
    ) {
        let gen = ids();
        let p = made(&gen, None, Some(&note), 1);
        let rows: Vec<_> = times
            .iter()
            .enumerate()
            .map(|(n, (server, got))| fetched(&id(&p), n as i64 + 1, *server, *got))
            .collect();
        let snap = build(Sources {
            interactions: rows,
            plantings: HashMap::from([(
                id(&p),
                sent.iter().zip(1..).map(|(t, n)| link(&id(&p), n, "a.test", *t)).collect(),
            )]),
            payloads: vec![p],
            ..Sources::default()
        });
        if !is_scan_note(&note) {
            let total: usize = snap.hits.iter().map(|c| c.counts.total()).sum();
            proptest::prop_assert_eq!(total, times.len());
        }
        for c in &snap.hits {
            proptest::prop_assert!(!c.name.chars().any(char::is_control));
            for (i, ret) in c.returns.iter().enumerate() {
                let got = ret.received.unwrap();
                match c.cause_of(i) {
                    Cause::Request(p) => {
                        proptest::prop_assert!(c.plants[p].at.unwrap() <= got);
                        proptest::prop_assert_eq!(c.candidates(i), vec![p]);
                    }
                    // Never ten minutes apart here.
                    Cause::Probably(_) => proptest::prop_assert!(false, "none stands out"),
                    Cause::Unsure => {}
                    Cause::Unknown => {
                        proptest::prop_assert!(c.plants.iter().all(|p| p.at.unwrap() > got
                            || !c.can_be_behind(i, p)));
                    }
                }
            }
            proptest::prop_assert_eq!(c.cause_of(c.returns.len()), Cause::Unknown);
        }
    }
}

proptest::proptest! {
    /// Two or more requests with one payload, a server clock up to ten
    /// minutes off, answers that come late and fetches up to an hour later
    /// (all of them, if so drawn): the request named is always the one that
    /// caused the hit. Times are in milliseconds.
    #[test]
    fn a_named_request_is_always_the_true_one(
        mut sent in proptest::collection::vec(0u64..4_000_000, 2..6),
        hits in proptest::collection::vec(
            (0usize..6, 0u64..2_000_000, 0u64..3_600_000),
            1..8,
        ),
        offset in -600_000i64..600_000,
        late in 0u64..3_600_000,
        lost in proptest::option::of(0usize..6),
        refused in proptest::collection::vec(proptest::bool::ANY, 6),
    ) {
        sent.sort_unstable();
        let base = 10_000_000u64;
        let ms = |t: u64| UNIX_EPOCH + Duration::from_millis(base + t);
        let gen = ids();
        let p = made(&gen, None, None, 1);
        // One of the requests may have no link, only its send.
        let lost = lost.filter(|n| *n < sent.len());
        let links = (0..sent.len()).filter(|n| Some(*n) != lost).map(|n| Planting {
            at: ms(sent[n]),
            refused: refused[n],
            ..link(&id(&p), i64::try_from(n).unwrap(), "shop.test", 0)
        });
        let links: Vec<_> = links.collect();
        let mut truth = HashMap::new();
        let mut rows = Vec::new();
        for (seq, (by, delay, fetch)) in (1i64..).zip(&hits) {
            let by = by % sent.len();
            let happened = sent[by] + delay;
            truth.insert(seq, i64::try_from(by).unwrap());
            rows.push(InteractionSummary {
                server_at: ms(happened.saturating_add_signed(offset)),
                received_at: ms(happened + late + fetch),
                ..call(&id(&p), seq, InteractionKind::Http, 0)
            });
        }
        let snap = build(Sources {
            interactions: rows,
            plantings: HashMap::from([(id(&p), links)]),
            unlinked: lost.map_or_else(Unlinked::default, |n| Unlinked::one(id(&p), ms(sent[n]))),
            payloads: vec![p],
            ..Sources::default()
        });
        for c in &snap.hits {
            for (i, r) in c.returns.iter().enumerate() {
                let Via::Callback { seq, .. } = &r.via else {
                    panic!("a callback");
                };
                let cause = truth[&seq.0];
                if let Cause::Probably(n) = c.cause_of(i) {
                    proptest::prop_assert_eq!(c.plant_of(i), None, "never certain");
                    proptest::prop_assert_eq!(c.candidates(i).first().copied(), Some(n));
                    proptest::prop_assert!(!c.plants[n].refused, "a doubt");
                }
                match c.cause_of(i) {
                    Cause::Request(n) => {
                        proptest::prop_assert_eq!(c.plants[n].entry, HistoryId(cause));
                        proptest::prop_assert!(!c.plants[n].refused, "a doubt");
                    }
                    Cause::Probably(_) | Cause::Unsure => {
                        let listed = c.candidates(i).iter().any(|n| c.plants[*n].entry.0 == cause);
                        let known = lost.and_then(|n| i64::try_from(n).ok()) != Some(cause);
                        proptest::prop_assert_eq!(listed, known, "the true one is listed");
                    }
                    Cause::Unknown => proptest::prop_assert!(false, "it was sent before"),
                }
            }
        }
    }
}

proptest::proptest! {
    /// The same for a canary: requests that overlap, some of them refused,
    /// and echoes up to an hour later. Rows are numbered as they end. Times
    /// are in milliseconds.
    #[test]
    fn a_named_canary_request_is_always_the_true_one(
        sent in proptest::collection::vec(
            (0u64..4_000_000, 0u64..60_000, proptest::bool::ANY),
            1..6,
        ),
        echoes in proptest::collection::vec(
            (0usize..6, 0u64..3_600_000, 0u64..60_000),
            1..8,
        ),
    ) {
        let ms = |t: u64| UNIX_EPOCH + Duration::from_millis(10_000_000 + t);
        let c = canary("admin-id");
        // `(started, seen, the request it echoes, refused)`.
        let mut rows: Vec<(u64, u64, Option<usize>, bool)> = sent
            .iter()
            .map(|(start, took, refused)| (*start, start + took, None, *refused))
            .collect();
        rows.extend(echoes.iter().map(|(by, delay, took)| {
            let by = by % sent.len();
            let start = sent[by].0 + delay;
            (start, start + took, Some(by), false)
        }));
        let mut order: Vec<usize> = (0..rows.len()).collect();
        order.sort_by_key(|n| rows[*n].1);
        let mut entry = vec![0i64; rows.len()];
        for (id, n) in (1i64..).zip(order) {
            entry[n] = id;
        }
        let mut truth = HashMap::new();
        let mut refused = HashSet::new();
        let mut canary_hits = Vec::new();
        for (n, (start, seen, by, no)) in rows.iter().enumerate() {
            let side = match by {
                Some(by) => {
                    truth.insert(HistoryId(entry[n]), HistoryId(entry[*by]));
                    Side::Response
                }
                None => Side::Request,
            };
            if *no {
                refused.insert(HistoryId(entry[n]));
            }
            let mut hit = canary_hit(&c, entry[n], side, None);
            hit.exchange.started = Some(ms(*start));
            hit.exchange.seen = Some(ms(*seen));
            canary_hits.push(hit);
        }
        let snap = build(Sources {
            canary_hits,
            canaries: vec![c],
            refused: refused.clone(),
            ..Sources::default()
        });
        let card = &snap.hits[0];
        for (i, r) in card.returns.iter().enumerate() {
            let Via::Traffic { exchange, .. } = &r.via else {
                panic!("an echo");
            };
            let cause = truth[&exchange.entry];
            if let Some(n) = card.likely_of(i) {
                proptest::prop_assert!(!refused.contains(&card.plants[n].entry), "a doubt");
            }
            match card.plant_of(i) {
                Some(n) => proptest::prop_assert_eq!(card.plants[n].entry, cause),
                None => {
                    let listed = card.candidates(i);
                    let listed = listed.iter().any(|n| card.plants[*n].entry == cause);
                    proptest::prop_assert!(listed, "the true one is listed");
                }
            }
        }
    }
}

#[test]
fn a_card_carries_its_copy_text_note_and_canary() {
    let gen = ids();
    let p = made(&gen, Some("ssrf1"), Some("import form"), 100);
    let c = canary("csrf-x");
    let snap = build(Sources {
        payloads: vec![p.clone()],
        canaries: vec![c.clone()],
        ..Sources::default()
    });
    let [a, b] = &snap.waiting[..] else {
        panic!("two waiting: {snap:?}");
    };
    let (payload, canary) = if a.canary.is_some() { (b, a) } else { (a, b) };
    assert_eq!(payload.text, p.record.payload.to_string());
    assert_eq!(payload.note, "import form");
    assert_eq!(canary.text, c.id.as_str());
    assert_eq!(canary.canary.as_ref().map(|k| &k.id), Some(&c.id));
}

/// The draft of the first hit of `interactions`, planted as `method path`.
fn drafted(
    interactions: impl Fn(&PayloadId) -> Vec<InteractionSummary>,
    path: &str,
) -> Result<(String, String), finding::Refusal> {
    let gen = ids();
    let p = made(&gen, Some("ssrf1"), None, 100);
    let mut l = link(&id(&p), 212, "shop.test", 110);
    l.path = path.into();
    let snap = build(Sources {
        interactions: interactions(&id(&p)),
        plantings: HashMap::from([(id(&p), vec![l])]),
        payloads: vec![p.clone()],
        ..Sources::default()
    });
    let card = snap.hits.first().or(snap.waiting.first()).unwrap();
    let (draft, note) = finding::draft(card, card.plants.first(), None)?;
    let crate::findings::NewEvidenceKind::Note { text } = note.kind else {
        panic!("a note");
    };
    Ok((draft.title, text))
}

#[test]
fn a_callback_finding_names_the_request_and_lists_the_calls() {
    let (title, note) = drafted(
        |p| {
            vec![
                call(p, 1, InteractionKind::Dns, 202),
                call(p, 2, InteractionKind::Http, 203),
            ]
        },
        "/api/import",
    )
    .unwrap();
    assert_eq!(title, "HTTP and DNS callback after POST /api/import");
    assert!(note.contains("history row #212"), "{note}");
    assert!(
        note.contains("only request with the payload that HEXE knows of"),
        "{note}"
    );
    assert!(note.contains("#1 ") && note.contains("#2 "), "{note}");
    assert!(note.contains("203.0.113.7"), "{note}");
}

#[test]
fn a_finding_needs_a_callback_and_its_title_is_capped() {
    assert_eq!(
        drafted(|_| Vec::new(), "/").unwrap_err(),
        finding::Refusal::NoCallback
    );
    let (title, _) = drafted(
        |p| vec![call(p, 1, InteractionKind::Dns, 202)],
        &format!("/{}", "é".repeat(5_000)),
    )
    .unwrap();
    assert_eq!(title.chars().count(), 120);
}

/// A request sent after one of the calls is no cause of the finding.
#[test]
fn a_finding_does_not_name_a_request_sent_after_the_hit() {
    let (title, note) = drafted(|p| vec![fetched(p, 1, 49, 50)], "/api/import").unwrap();
    assert_eq!(title, "HTTP callback on ssrf1");
    assert!(
        !note.contains("#212") && !note.contains("/api/import"),
        "{note}"
    );
    assert!(note.contains("not sure which request"), "{note}");
}
