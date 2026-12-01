//! Canary tracking: hits onto endpoints and parameters, `Reflects` in both
//! orders, clearing, and the hit list a follower reads from the Canary
//! engine.

use super::*;
use crate::canary::{Canary, CanaryEngine, CanaryId, HitCursor};
use crate::findings::Side;
use crate::graph::world::systems::{Ingest, Scheduler};
use crate::graph::world::EntityKey;
use crate::history::{HistoryId, ToolSource};

const TOKEN: &str = "cnry_AAAAAAAAAAAA";
const OTHER: &str = "cnry_BBBBBBBBBBBB";

struct Rig {
    world: World,
    scheduler: Scheduler,
}

fn rig() -> Rig {
    Rig {
        world: World::new(),
        scheduler: Scheduler::builtin(),
    }
}

/// A transaction's hits: every place `canary` occurs in the request, and
/// one response-side hit when `reflected`.
fn row(txn: i64, host: &str, request: &str, canary: &str, reflected: bool) -> CanaryRow {
    let mut hits: Vec<RowHit> = request
        .match_indices(canary)
        .map(|(at, found)| RowHit {
            canary: canary.to_owned(),
            response: false,
            range: at as u32..(at + found.len()) as u32,
        })
        .collect();
    if reflected {
        hits.push(RowHit {
            canary: canary.to_owned(),
            response: true,
            range: 40..40 + canary.len() as u32,
        });
    }
    CanaryRow {
        txn,
        host: host.to_owned(),
        port: 443,
        request: request.as_bytes().to_vec(),
        hits,
    }
}

impl Rig {
    fn hit(&mut self, row: &CanaryRow) {
        let commands = self.scheduler.event(&self.world, row);
        let settled = self.scheduler.apply(&mut self.world, commands);
        assert!(settled.report.failures.is_empty() && !settled.report.cut);
        assert!(settled.log.rejected().is_empty(), "{:?}", settled.log.rejected());
    }

    fn traffic(&mut self, host: &str, request: &str) {
        let commands = self.scheduler.ingest(&Ingest {
            host,
            port: 443,
            source: "proxy",
            at_ms: 1,
            request: request.as_bytes(),
            response_head: b"",
        });
        self.scheduler.apply(&mut self.world, commands);
    }

    fn reset(&mut self) {
        let commands = self.scheduler.event(&self.world, &CanaryReset);
        self.scheduler.apply(&mut self.world, commands);
    }

    /// `key: canary×hits@last[rq][rs]` of every entity with a `CanaryHit`.
    fn marks(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .world
            .iter::<CanaryHit>()
            .map(|(id, hit)| {
                let marks: Vec<String> = hit
                    .marks
                    .iter()
                    .map(|m| {
                        format!(
                            "{}x{}@{}{}{}",
                            &m.canary[5..6],
                            m.hits,
                            m.last_txn,
                            if m.request { " rq" } else { "" },
                            if m.response { " rs" } else { "" }
                        )
                    })
                    .collect();
                format!(
                    "{}: {}",
                    self.world.durable_key(id).unwrap(),
                    marks.join(", ")
                )
            })
            .collect();
        out.sort();
        out
    }

    /// Every `Reflects` relation as `param -> endpoint`.
    fn reflects(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .world
            .relations()
            .iter(Dir::Out)
            .filter(|rel| rel.kind == RelKind::Reflects)
            .map(|rel| {
                format!(
                    "{} -> {}",
                    self.world.durable_key(rel.from).unwrap(),
                    self.world.durable_key(rel.to).unwrap()
                )
            })
            .collect();
        out.sort();
        out
    }
}

fn get(path_and_query: &str) -> String {
    format!("GET {path_and_query} HTTP/1.1\r\nHost: shop.example\r\n\r\n")
}

fn post(path: &str, body: &str) -> String {
    format!(
        "POST {path} HTTP/1.1\r\nHost: shop.example\r\n\
         Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

const SEARCH: &str = "endpoint:name:shop.example/tcp/443/GET /search";
const Q: &str = "param:name:shop.example/tcp/443/GET /search?query:q";

#[test]
fn a_hit_marks_the_endpoint_and_the_parameter_that_carried_it() {
    let mut rig = rig();
    let request = get(&format!("/search?q={TOKEN}&page=2"));
    rig.traffic("shop.example", &request);
    // Request side only: the endpoint and the parameter, no relation.
    rig.hit(&row(7, "shop.example", &request, TOKEN, false));
    assert_eq!(
        rig.marks(),
        [format!("{SEARCH}: Ax1@7 rq"), format!("{Q}: Ax1@7 rq")]
    );
    assert!(rig.reflects().is_empty());

    // A later transaction reflects it: both sides on the endpoint, and the
    // parameter reflects into it.
    rig.hit(&row(9, "shop.example", &request, TOKEN, true));
    assert_eq!(
        rig.marks(),
        [format!("{SEARCH}: Ax3@9 rq rs"), format!("{Q}: Ax2@9 rq")]
    );
    assert_eq!(rig.reflects(), [format!("{Q} -> {SEARCH}")]);
    // `page` carried nothing.
    assert_eq!(rig.world.iter::<CanaryHit>().count(), 2);
    let mark = rig
        .world
        .iter::<CanaryHit>()
        .find_map(|(_, hit)| hit.of(TOKEN).filter(|m| m.response).cloned())
        .unwrap();
    assert_eq!((mark.hits, mark.last_txn), (3, 9));
}

#[test]
fn a_stored_token_reflects_across_transactions_in_either_order() {
    let submit = post("/comment", &format!("text={TOKEN}&name=x"));
    let view = get("/thread/5");
    let build = |submit_first: bool| {
        let mut rig = rig();
        let carried = row(1, "shop.example", &submit, TOKEN, false);
        // The view's own request does not hold the token; its response does.
        let shown = row(2, "shop.example", &view, TOKEN, true);
        let order = if submit_first {
            [&carried, &shown]
        } else {
            [&shown, &carried]
        };
        for r in order {
            rig.hit(r);
        }
        rig
    };
    let a = build(true);
    let b = build(false);
    let expected = [
        "param:name:shop.example/tcp/443/POST /comment?form:text \
         -> endpoint:name:shop.example/tcp/443/GET /thread/5"
            .to_owned(),
    ];
    assert_eq!(a.reflects(), expected);
    assert_eq!(b.reflects(), expected);
    assert_eq!(a.marks(), b.marks());
    assert_eq!(
        crate::graph::feed::fingerprint(&a.world),
        crate::graph::feed::fingerprint(&b.world)
    );
    // The submitting endpoint saw it in a request only: nothing reflects
    // into it.
    assert_eq!(a.marks().len(), 3);
}

#[test]
fn hits_before_or_after_the_traffic_ingest_give_the_same_world() {
    let request = get(&format!("/search?q={TOKEN}"));
    let hit = row(3, "shop.example", &request, TOKEN, true);
    let mut first = rig();
    first.hit(&hit);
    // The Canary system made the entities itself, with the ingest's keys.
    assert_eq!(first.reflects(), [format!("{Q} -> {SEARCH}")]);
    first.traffic("shop.example", &request);
    let mut second = rig();
    second.traffic("shop.example", &request);
    second.hit(&hit);
    assert_eq!(
        crate::graph::feed::fingerprint(&first.world),
        crate::graph::feed::fingerprint(&second.world)
    );
    assert_eq!(first.marks(), second.marks());
}

#[test]
fn a_cookie_carrier_hangs_under_the_root_endpoint_and_two_canaries_stay_apart() {
    let mut rig = rig();
    let request = format!(
        "GET /account HTTP/1.1\r\nHost: shop.example\r\nCookie: track={TOKEN}; theme=dark\r\n\r\n"
    );
    rig.hit(&row(4, "shop.example", &request, TOKEN, true));
    // Another canary is reflected by the same endpoint, carried by nothing
    // the graph keys (a header).
    let other = format!("GET /account HTTP/1.1\r\nHost: shop.example\r\nX-Probe: {OTHER}\r\n\r\n");
    rig.hit(&row(5, "shop.example", &other, OTHER, true));
    assert_eq!(
        rig.reflects(),
        ["param:name:shop.example/tcp/443/* /?cookie:track \
          -> endpoint:name:shop.example/tcp/443/GET /account"]
    );
    assert_eq!(
        rig.marks(),
        [
            "endpoint:name:shop.example/tcp/443/GET /account: Ax2@4 rq rs, Bx2@5 rq rs",
            "param:name:shop.example/tcp/443/* /?cookie:track: Ax1@4 rq",
        ]
    );
}

#[test]
fn a_reset_clears_every_sighting_and_relation() {
    let mut rig = rig();
    let request = get(&format!("/search?q={TOKEN}"));
    rig.traffic("shop.example", &request);
    rig.hit(&row(1, "shop.example", &request, TOKEN, true));
    let other = get(&format!("/find?term={OTHER}"));
    rig.hit(&row(2, "shop.example", &other, OTHER, true));
    assert_eq!((rig.marks().len(), rig.reflects().len()), (4, 2));
    let entities = rig.world.len();

    // A canary was removed or switched off: everything goes, then the
    // hits that still count are handed over again.
    rig.reset();
    assert!(rig.marks().is_empty() && rig.reflects().is_empty());
    assert_eq!(rig.world.count_named("canary_hit"), 0);
    // Entities stay: they are the traffic's, not the canary's.
    assert_eq!(rig.world.len(), entities);
    rig.hit(&row(2, "shop.example", &other, OTHER, true));
    assert_eq!(
        rig.reflects(),
        ["param:name:shop.example/tcp/443/GET /find?query:term \
          -> endpoint:name:shop.example/tcp/443/GET /find"]
    );
    assert_eq!(rig.marks().len(), 2);
    // A reset of a world without sightings queues nothing.
    rig.reset();
    assert!(rig.scheduler.event(&rig.world, &CanaryReset).is_empty());
}

#[test]
fn hostile_rows_make_nothing_and_reflects_is_capped() {
    let mut rig = rig();
    // No host, port 0, no request line, a range past the end.
    let mut bad = row(1, "not a host", &get("/x"), TOKEN, true);
    rig.hit(&bad);
    bad = row(1, "shop.example", &get("/x"), TOKEN, true);
    bad.port = 0;
    rig.hit(&bad);
    bad = row(1, "shop.example", "", TOKEN, true);
    rig.hit(&bad);
    assert!(rig.world.is_empty());
    let mut odd = row(1, "shop.example", &get("/x?a=1"), TOKEN, false);
    odd.hits.push(RowHit {
        canary: TOKEN.to_owned(),
        response: false,
        range: u32::MAX - 1..u32::MAX,
    });
    odd.hits.push(RowHit {
        canary: TOKEN.to_owned(),
        response: false,
        // Inverted (start past end), as a broken producer might send it.
        range: std::ops::Range { start: 9, end: 3 },
    });
    rig.hit(&odd);
    assert_eq!(rig.marks(), ["endpoint:name:shop.example/tcp/443/GET /x: Ax2@1 rq"]);

    // One parameter, more reflecting endpoints than the cap.
    let mut rig = self::rig();
    let request = get(&format!("/search?q={TOKEN}"));
    rig.hit(&row(1, "shop.example", &request, TOKEN, false));
    for i in 0..(MAX_REFLECTS as i64 + 20) {
        rig.hit(&row(10 + i, "shop.example", &get(&format!("/page/{i}")), TOKEN, true));
    }
    assert_eq!(rig.reflects().len(), MAX_REFLECTS);

    // More canaries on one endpoint than the cap: the smallest ids stay.
    let mut hit = CanaryHit::default();
    for i in (0..100).rev() {
        hit.merge(CanaryHit::one(CanaryMark {
            canary: format!("cnry_{i:03}"),
            hits: 1,
            last_txn: i,
            request: true,
            response: false,
        }));
    }
    assert_eq!(hit.marks.len(), MAX_CANARIES);
    assert_eq!(hit.marks[0].canary, "cnry_000");
    assert_eq!(hit.marks[MAX_CANARIES - 1].canary, format!("cnry_{:03}", MAX_CANARIES - 1));
}

// ---- the Canary engine's hit list, as a follower reads it ------------------

fn engine() -> (CanaryEngine, CanaryId, CanaryId) {
    let a = CanaryId::parse(TOKEN).unwrap();
    let b = CanaryId::parse(OTHER).unwrap();
    let engine = CanaryEngine::with_canaries(vec![
        Canary::new(a.clone(), "a"),
        Canary::new(b.clone(), "b"),
    ]);
    (engine, a, b)
}

fn scan(engine: &CanaryEngine, id: i64, token: &str, reflected: bool) {
    let request = get(&format!("/search?q={token}"));
    let response = format!("HTTP/1.1 200 OK\r\n\r\n<p>{token}</p>");
    engine.scan(
        HistoryId(id),
        &ToolSource::Proxy,
        request.as_bytes(),
        reflected.then_some(response.as_bytes()),
    );
}

#[test]
fn a_follower_reads_the_hit_list_in_pages_from_its_cursor() {
    let (engine, _, _) = engine();
    for id in 1..=5 {
        scan(&engine, id, TOKEN, id % 2 == 0);
    }
    let total = engine.hit_count();
    assert!(total >= 7, "{total}");

    // Pages: every hit exactly once, in the order recorded.
    let mut cursor = HitCursor::default();
    let mut seen = Vec::new();
    loop {
        let page = engine.hits_since(cursor, 3);
        assert!(!page.reset);
        assert!(page.hits.len() <= 3);
        seen.extend(page.hits);
        cursor = page.cursor;
        if !page.more {
            break;
        }
    }
    assert_eq!(seen.len(), total);
    let full: Vec<(i64, Side)> = engine.hits().iter().map(|h| (h.txn.0, h.side)).collect();
    let read: Vec<(i64, Side)> = seen.iter().map(|h| (h.txn.0, h.side)).collect();
    assert_eq!(read, full);
    // Nothing new: an empty page, the cursor stays.
    let page = engine.hits_since(cursor, 100);
    assert!(page.hits.is_empty() && !page.more && !page.reset);
    assert_eq!(page.cursor, cursor);
    // New hits continue from the cursor.
    scan(&engine, 6, TOKEN, false);
    let page = engine.hits_since(cursor, 100);
    assert!(!page.reset);
    assert!(page.hits.iter().all(|h| h.txn.0 == 6) && !page.hits.is_empty());
    // A limit of 0 still makes progress.
    assert_eq!(engine.hits_since(HitCursor::default(), 0).hits.len(), 1);
}

#[test]
fn removing_or_switching_a_canary_resets_the_follower_and_inactive_hits_do_not_count() {
    let (engine, a, b) = engine();
    scan(&engine, 1, TOKEN, true);
    scan(&engine, 2, OTHER, true);
    let first = engine.hits_since(HitCursor::default(), 100);
    let cursor = first.cursor;
    let of = |page: &crate::canary::HitPage, id: &CanaryId| {
        page.hits.iter().filter(|h| &h.canary == id).count()
    };
    assert!(of(&first, &a) > 0 && of(&first, &b) > 0);

    // Switched off: the follower must forget and read again; the canary's
    // hits are still in the engine (the Canary tab shows them) but are not
    // handed out.
    assert_eq!(engine.set_active(&a, false), Some(false));
    let page = engine.hits_since(cursor, 100);
    assert!(page.reset);
    assert_eq!(of(&page, &a), 0);
    assert_eq!(of(&page, &b), of(&first, &b));
    assert_eq!(engine.hit_count(), first.hits.len());
    let cursor = page.cursor;
    assert!(!engine.hits_since(cursor, 100).reset);

    // Switched on again: a reset once more, and its hits count again.
    engine.set_active(&a, true);
    let page = engine.hits_since(cursor, 100);
    assert!(page.reset);
    assert_eq!(of(&page, &a), of(&first, &a));
    let cursor = page.cursor;

    // Removed: reset, and its hits are gone for good.
    assert!(engine.remove_canary(&b));
    let page = engine.hits_since(cursor, 100);
    assert!(page.reset);
    assert_eq!(of(&page, &b), 0);
    assert_eq!(page.hits.len(), of(&first, &a));
    // Renaming or adding a canary does not disturb a follower.
    engine.rename(&a, "renamed");
    engine.add_canary(Canary::new(CanaryId::generate().unwrap(), "new"));
    assert!(!engine.hits_since(page.cursor, 100).reset);
    // Replacing the whole set does.
    engine.set_canaries(Vec::new());
    let page = engine.hits_since(page.cursor, 100);
    assert!(page.reset && page.hits.is_empty());
}

#[tokio::test]
async fn the_engine_signals_a_follower_only_when_something_it_counts_changed() {
    let (engine, a, _) = engine();
    let changed = engine.changed();
    let woke = |changed: &std::sync::Arc<tokio::sync::Notify>| {
        // One signal is stored: a waiter that comes later still gets it.
        let notified = changed.notified();
        futures_lite_now(notified)
    };
    assert!(!woke(&changed));
    // A row without a canary: no signal (the insert path pays nothing).
    engine.scan(HistoryId(1), &ToolSource::Proxy, b"GET / HTTP/1.1\r\n\r\n", None);
    assert!(!woke(&changed));
    scan(&engine, 2, TOKEN, false);
    assert!(woke(&changed));
    // The same row again records nothing new: no signal.
    scan(&engine, 2, TOKEN, false);
    assert!(!woke(&changed));
    engine.set_active(&a, false);
    assert!(woke(&changed));
    engine.remove_canary(&a);
    assert!(woke(&changed));
}

/// True when `future` is ready without waiting.
fn futures_lite_now(future: impl std::future::Future<Output = ()>) -> bool {
    let mut future = std::pin::pin!(future);
    let waker = std::task::Waker::noop();
    let mut cx = std::task::Context::from_waker(waker);
    future.as_mut().poll(&mut cx).is_ready()
}

#[test]
fn an_entity_key_for_a_marked_parameter_reads_back() {
    // The carrier's key is the ingest's key: a later lookup by the same
    // parts finds the marked entity.
    let mut rig = rig();
    let request = post("/login", &format!("user={TOKEN}"));
    rig.hit(&row(1, "shop.example", &request, TOKEN, false));
    rig.traffic("shop.example", &request);
    let param = rig
        .world
        .iter::<CanaryHit>()
        .map(|(id, _)| id)
        .find(|id| rig.world.kind_of(*id) == Some(KeyKind::Param))
        .unwrap();
    assert!(rig.world.has::<Param>(param));
    assert!(rig.world.has::<crate::graph::world::components::Seen>(param));
    assert!(matches!(
        rig.world.keys_of(param).first(),
        Some(EntityKey::Param { .. })
    ));
}
