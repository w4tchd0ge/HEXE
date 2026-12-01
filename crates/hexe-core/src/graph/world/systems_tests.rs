//! The scheduler: the cascade bound, order, containment, what one round
//! sees of another, events and ingest, joined change logs, split buffers,
//! and the world-wide endpoint cap.

use std::num::NonZeroU16;
use std::sync::{Arc, Mutex};

use super::*;
use crate::assets::Proto;
use crate::graph::world::components::{Note, Tags};
use crate::graph::world::{
    Component, EndpointPath, EntityId, EntityKey, GraphChange, HostKey, KeyKind, Method,
    RejectReason, WorldCaps,
};

#[derive(Debug, Clone, PartialEq)]
struct Ping(u64);
impl Component for Ping {
    const NAME: &'static str = "test_ping";
}

#[derive(Debug, Clone, PartialEq)]
struct Pong(u64);
impl Component for Pong {
    const NAME: &'static str = "test_pong";
}

#[derive(Debug, Clone, PartialEq)]
struct Trigger(u64);
impl Component for Trigger {
    const NAME: &'static str = "test_trigger";
}

#[derive(Debug, Clone, PartialEq)]
struct Step(&'static str);
impl Component for Step {
    const NAME: &'static str = "test_step";
}

#[derive(Debug, Clone, PartialEq)]
struct Done(u64);
impl Component for Done {
    const NAME: &'static str = "test_done";
}

fn host(world: &mut World, name: &str) -> EntityId {
    let mut c = Commands::new();
    let h = c.host(HostKey::parse(name).unwrap());
    world.apply(c).entity(h).unwrap()
}

/// Applies one closure's commands and returns the log.
fn apply(world: &mut World, f: impl FnOnce(&mut Commands)) -> ChangeLog {
    let mut c = Commands::new();
    f(&mut c);
    world.apply(c)
}

/// Two systems that answer each other for ever.
fn ping_pong() -> Scheduler {
    let mut r = Registry::new();
    r.component::<Ping>();
    r.component::<Pong>();
    r.system_named("ping", |world, changes, c| {
        for id in changes.set_of::<Ping>() {
            let n = world.get::<Ping>(id).map_or(0, |p| p.0);
            c.set(id, Pong(n + 1));
        }
    })
    .after_set::<Ping>();
    r.system_named("pong", |world, changes, c| {
        for id in changes.set_of::<Pong>() {
            let n = world.get::<Pong>(id).map_or(0, |p| p.0);
            c.set(id, Ping(n + 1));
        }
    })
    .after_set::<Pong>();
    Scheduler::new(r)
}

#[test]
fn a_cascade_is_cut_after_eight_rounds_and_the_rest_runs_on_the_next_tick() {
    let mut world = World::new();
    let id = host(&mut world, "a.example");
    let mut scheduler = ping_pong();
    let log = apply(&mut world, |c| c.set(id, Ping(0)));

    // Two systems that never settle do not hang the caller.
    let settled = scheduler.run(&mut world, log);
    assert_eq!(settled.report.rounds, MAX_ROUNDS);
    assert_eq!(settled.report.runs, MAX_ROUNDS);
    assert!(settled.report.cut);
    assert!(scheduler.has_carry());
    assert_eq!(scheduler.cuts(), 1);
    // Round 1 set Pong(1), round 2 Ping(2), ... round 8 Ping(8): the
    // eighth round's commands are applied, and nobody has seen them yet.
    assert_eq!(world.get::<Pong>(id), Some(&Pong(7)));
    assert_eq!(world.get::<Ping>(id), Some(&Ping(8)));
    // The merged log reports both components as set.
    let names: Vec<&str> = settled
        .log
        .touched()
        .into_iter()
        .map(CompName::as_str)
        .collect();
    assert_eq!(names, ["test_ping", "test_pong"]);

    // The next tick (nothing new applied) picks the remainder up: the
    // change nobody had seen is where it continues, for eight more rounds.
    let settled = scheduler.run(&mut world, ChangeLog::default());
    assert_eq!(settled.report.rounds, MAX_ROUNDS);
    assert!(settled.report.cut && scheduler.has_carry());
    assert_eq!(world.get::<Pong>(id), Some(&Pong(15)));
    assert_eq!(scheduler.cuts(), 2);

    // A reset (the world was thrown away) forgets the carried changes.
    scheduler.reset();
    assert!(!scheduler.has_carry());
    let settled = scheduler.run(&mut world, ChangeLog::default());
    assert_eq!(settled.report.rounds, 0);
}

#[test]
fn a_cascade_that_settles_is_not_cut() {
    // Counts down: seven rounds of work, then nothing.
    let mut r = Registry::new();
    r.system_named("countdown", |world, changes, c| {
        for id in changes.set_of::<Ping>() {
            match world.get::<Ping>(id) {
                Some(Ping(n)) if *n > 0 => c.set(id, Ping(n - 1)),
                _ => {}
            }
        }
    })
    .after_set::<Ping>();
    let mut scheduler = Scheduler::new(r);
    let mut world = World::new();
    let id = host(&mut world, "a.example");
    let log = apply(&mut world, |c| c.set(id, Ping(7)));
    let settled = scheduler.run(&mut world, log);
    assert_eq!(world.get::<Ping>(id), Some(&Ping(0)));
    // Seven rounds queued a change; the eighth ran and queued nothing.
    assert_eq!(settled.report.rounds, 8);
    assert!(!settled.report.cut && !scheduler.has_carry());
}

#[test]
fn systems_run_in_registration_order_and_only_when_subscribed() {
    let order: Arc<Mutex<Vec<&'static str>>> = Arc::default();
    let mut r = Registry::new();
    for name in ["first", "second", "third"] {
        let order = Arc::clone(&order);
        r.system_named(name, move |_, _, _| order.lock().unwrap().push(name))
            .after_set::<Trigger>();
    }
    let seen = Arc::clone(&order);
    r.system_named("other", move |_, _, _| seen.lock().unwrap().push("other"))
        .after_set::<Ping>();
    let seen = Arc::clone(&order);
    // No declaration: it never runs.
    r.system_named("deaf", move |_, _, _| seen.lock().unwrap().push("deaf"));
    assert_eq!(
        r.system_names(),
        ["first", "second", "third", "other", "deaf"]
    );
    let mut scheduler = Scheduler::new(r);
    let mut world = World::new();
    let id = host(&mut world, "a.example");
    for round in 0..3 {
        let log = apply(&mut world, |c| c.set(id, Trigger(round)));
        scheduler.run(&mut world, log);
    }
    assert_eq!(
        *order.lock().unwrap(),
        ["first", "second", "third", "first", "second", "third", "first", "second", "third"]
    );
}

#[test]
fn every_kind_of_subscription_matches_its_change() {
    let hits: Arc<Mutex<Vec<&'static str>>> = Arc::default();
    let mut r = Registry::new();
    fn add<'r>(
        r: &'r mut Registry,
        hits: &Arc<Mutex<Vec<&'static str>>>,
        name: &'static str,
    ) -> SystemReg<'r> {
        let hits = Arc::clone(hits);
        r.system_named(name, move |_, _, _| hits.lock().unwrap().push(name))
    }
    add(&mut r, &hits, "added").on_added();
    add(&mut r, &hits, "removed").on_removed();
    add(&mut r, &hits, "merged").on_merged();
    add(&mut r, &hits, "aliased").on_aliased();
    add(&mut r, &hits, "set").after_set::<Ping>();
    add(&mut r, &hits, "unset").after_removed::<Ping>();
    add(&mut r, &hits, "related").on_relation(RelKind::FoundOn);
    add(&mut r, &hits, "dyn").after_set_named(CompName::new("plugin.x.y").unwrap());
    let mut scheduler = Scheduler::new(r);
    let mut world = World::new();
    let mut step = |world: &mut World, f: &dyn Fn(&mut Commands)| -> Vec<&'static str> {
        let log = apply(world, f);
        scheduler.run(world, log);
        std::mem::take(&mut *hits.lock().unwrap())
    };
    let key = |name: &str| HostKey::parse(name).unwrap();
    assert_eq!(
        step(&mut world, &|c| {
            c.host(key("a.example"));
            c.host(key("b.example"));
        }),
        ["added"]
    );
    let a = world.lookup(&EntityKey::Host(key("a.example"))).unwrap();
    let b = world.lookup(&EntityKey::Host(key("b.example"))).unwrap();
    assert_eq!(step(&mut world, &|c| c.set(a, Ping(1))), ["set"]);
    assert_eq!(step(&mut world, &|c| c.remove::<Ping>(a)), ["unset"]);
    assert_eq!(
        step(&mut world, &|c| c.relate(a, RelKind::FoundOn, b)),
        ["related"]
    );
    assert_eq!(
        step(&mut world, &|c| c.relate(a, RelKind::Reflects, b)),
        Vec::<&str>::new()
    );
    assert_eq!(
        step(&mut world, &|c| c
            .add_alias(a, EntityKey::Host(key("192.0.2.1")))),
        ["aliased"]
    );
    assert_eq!(
        step(&mut world, &|c| c.set_dyn(
            a,
            CompName::new("plugin.x.y").unwrap(),
            serde_json::json!(1)
        )),
        ["dyn"]
    );
    assert_eq!(step(&mut world, &|c| c.merge(b, a)), ["merged"]);
    assert_eq!(step(&mut world, &|c| c.despawn(a)), ["removed"]);
}

#[test]
fn a_panicking_system_is_contained_and_its_commands_dropped() {
    let mut r = Registry::new();
    r.system_named("bad", |_, changes, c| {
        for id in changes.set_of::<Trigger>() {
            c.set(id, Ping(99));
        }
        panic!("boom\nsecond line");
    })
    .after_set::<Trigger>();
    r.system_named("good", |_, changes, c| {
        for id in changes.set_of::<Trigger>() {
            c.set(id, Done(1));
        }
    })
    .after_set::<Trigger>();
    // A plugin's system with the same fault.
    r.set_plugin(Some("acme"));
    r.system_named("plugin.acme.bad", |_, changes, c| {
        for id in changes.set_of::<Trigger>() {
            c.set(id, Pong(99));
        }
        panic!("plugin boom");
    })
    .after_set::<Trigger>();
    r.set_plugin(None);
    let mut scheduler = Scheduler::new(r);
    let mut world = World::new();
    let id = host(&mut world, "a.example");

    let log = apply(&mut world, |c| c.set(id, Trigger(1)));
    let settled = scheduler.run(&mut world, log);
    // What the failed systems queued before they panicked is gone; the
    // system after them ran and its command was applied.
    assert!(world.get::<Ping>(id).is_none());
    assert!(world.get::<Pong>(id).is_none());
    assert_eq!(world.get::<Done>(id), Some(&Done(1)));
    assert_eq!(
        settled.report.failures,
        vec![
            SystemFailure {
                system: "bad".to_owned(),
                message: "boom".to_owned(),
                disabled: false,
            },
            SystemFailure {
                system: "plugin.acme.bad".to_owned(),
                message: "plugin boom".to_owned(),
                disabled: true,
            },
        ]
    );

    // A built-in system is never switched off: it runs (and fails) again.
    // The plugin's is off until someone enables it.
    let log = apply(&mut world, |c| c.set(id, Trigger(2)));
    let settled = scheduler.run(&mut world, log);
    let failed: Vec<&str> = settled
        .report
        .failures
        .iter()
        .map(|f| f.system.as_str())
        .collect();
    assert_eq!(failed, ["bad"]);
    assert!(
        !scheduler.set_enabled("bad", false),
        "not a plugin's system"
    );
    assert!(scheduler.set_enabled("plugin.acme.bad", true));
    let log = apply(&mut world, |c| c.set(id, Trigger(3)));
    let settled = scheduler.run(&mut world, log);
    assert_eq!(settled.report.failures.len(), 2);
}

#[test]
fn commands_of_one_round_are_visible_to_the_next_round_only() {
    let saw: Arc<Mutex<Vec<(&'static str, bool)>>> = Arc::default();
    let mut r = Registry::new();
    r.system_named("writer", |_, changes, c| {
        for id in changes.set_of::<Trigger>() {
            c.set(id, Step("one"));
        }
    })
    .after_set::<Trigger>();
    let seen = Arc::clone(&saw);
    // Registered after the writer and run in the same round: the writer's
    // command is queued, not applied, so the world does not show it yet.
    r.system_named("same-round", move |world, changes, _| {
        for id in changes.set_of::<Trigger>() {
            seen.lock()
                .unwrap()
                .push(("same-round", world.has::<Step>(id)));
        }
    })
    .after_set::<Trigger>();
    let seen = Arc::clone(&saw);
    r.system_named("next-round", move |world, changes, c| {
        for id in changes.set_of::<Step>() {
            seen.lock()
                .unwrap()
                .push(("next-round", world.get::<Step>(id) == Some(&Step("one"))));
            c.set(id, Done(2));
        }
    })
    .after_set::<Step>();
    let mut scheduler = Scheduler::new(r);
    let mut world = World::new();
    let id = host(&mut world, "a.example");
    let log = apply(&mut world, |c| c.set(id, Trigger(1)));
    let settled = scheduler.run(&mut world, log);
    assert_eq!(
        *saw.lock().unwrap(),
        [("same-round", false), ("next-round", true)]
    );
    assert_eq!(world.get::<Done>(id), Some(&Done(2)));
    // Round 1 (writer, same-round), round 2 (next-round); nobody listens
    // to `Done`.
    assert_eq!((settled.report.rounds, settled.report.runs), (2, 3));
    // The merged log holds the caller's change and both rounds'.
    let names: Vec<&str> = settled
        .log
        .touched()
        .into_iter()
        .map(CompName::as_str)
        .collect();
    assert_eq!(names, ["test_done", "test_step", "test_trigger"]);
}

#[test]
fn a_joined_log_shows_systems_a_follow_up_apply() {
    // What the overlay does (EG3): one apply creates an entity, a second
    // attaches its stored note. The caller gets both as one log, and a
    // system subscribed to the note runs.
    let ran: Arc<Mutex<Vec<EntityId>>> = Arc::default();
    let mut r = Registry::new();
    let seen = Arc::clone(&ran);
    r.system_named("on-note", move |world, changes, _| {
        for id in changes.set_of::<Note>() {
            assert!(world.has::<Note>(id));
            seen.lock().unwrap().push(id);
        }
    })
    .after_set::<Note>();
    let mut scheduler = Scheduler::new(r);
    let mut world = World::new();
    let mut c = Commands::new();
    let h = c.host(HostKey::parse("a.example").unwrap());
    let first = world.apply(c);
    let id = first.entity(h).unwrap();
    let attach = apply(&mut world, |c| c.absorb(id, Note::new("stored")));
    let version = attach.version();

    let joined = ChangeLog::join(vec![first, attach]);
    // The first log's handles still resolve; the version is the latest.
    assert_eq!(joined.entity(h), Some(id));
    assert_eq!(joined.version(), version);
    assert!(joined.changed());
    assert_eq!(joined.added().collect::<Vec<_>>(), [id]);
    scheduler.run(&mut world, joined);
    assert_eq!(*ran.lock().unwrap(), [id]);
}

#[test]
fn joining_logs_folds_them_like_one_batch() {
    let mut world = World::new();
    let a = host(&mut world, "a.example");
    // Added in one log, removed in the next: no trace of the entity.
    let mut c = Commands::new();
    let h = c.host(HostKey::parse("gone.example").unwrap());
    c.set(h, Ping(1));
    let one = world.apply(c);
    let gone = one.entity(h).unwrap();
    let two = apply(&mut world, |c| {
        c.despawn(gone);
        c.set(a, Ping(1));
    });
    let three = apply(&mut world, |c| {
        c.set(a, Ping(2));
        c.remove::<Ping>(a);
        c.set(
            a,
            Tags {
                tags: ["x".to_owned()].into(),
            },
        );
    });
    let joined = ChangeLog::join(vec![one, two, three]);
    assert_eq!(
        joined.changes(),
        [
            GraphChange::ComponentRemoved {
                entity: a,
                component: CompName::of::<Ping>(),
            },
            GraphChange::ComponentSet {
                entity: a,
                component: CompName::of::<Tags>(),
            },
        ]
    );
    assert!(!joined.is_quiet());
    assert!(ChangeLog::join(Vec::new()).is_quiet());
}

#[test]
fn ingest_and_event_systems_run_and_are_contained() {
    struct Knock(u64);
    struct Other;
    let mut r = Registry::new();
    r.ingest_system(|msg: &Ingest<'_>, c: &mut Commands| {
        if let Some(port) = msg.port_entity(c) {
            c.set(port, Ping(u64::from(msg.port)));
        }
    });
    r.ingest_system(|msg: &Ingest<'_>, c: &mut Commands| {
        if let Some(port) = msg.port_entity(c) {
            c.set(port, Pong(1));
        }
        assert!(msg.port != 81, "port 81 breaks this one");
    });
    r.on_event(|world: &World, knock: &Knock, c: &mut Commands| {
        for (id, _) in world.iter::<Ping>() {
            c.set(id, Done(knock.0));
        }
    });
    r.on_event(|_: &World, _: &Other, _: &mut Commands| panic!("never sent"));
    let mut scheduler = Scheduler::new(r);
    let mut world = World::new();
    let msg = |port| Ingest {
        host: "a.example",
        port,
        source: "proxy",
        at_ms: 5,
        request: b"GET / HTTP/1.1\r\n\r\n",
        response_head: b"",
    };
    let commands = scheduler.ingest(&msg(80));
    assert!(scheduler.apply(&mut world, commands).log.changed());
    // The second system panics on port 81: its upsert and its set are
    // dropped, the first system's stay.
    let commands = scheduler.ingest(&msg(81));
    let settled = scheduler.apply(&mut world, commands);
    assert_eq!(settled.report.failures.len(), 1);
    let pings: Vec<u64> = world.iter::<Ping>().map(|(_, p)| p.0).collect();
    assert_eq!(pings, [80, 81]);
    assert_eq!(world.iter::<Pong>().count(), 1);
    // An unusable target makes no entity and no failure.
    assert!(scheduler.ingest(&msg(0)).is_empty());

    let commands = scheduler.event(&world, &Knock(7));
    scheduler.apply(&mut world, commands);
    assert_eq!(world.iter::<Done>().filter(|(_, d)| d.0 == 7).count(), 2);
    // An event nobody registered for queues nothing.
    assert!(scheduler.event(&world, &7u8).is_empty());
    assert!(scheduler.take_failures().is_empty());
}

#[test]
fn resources_reach_the_systems_that_asked_for_them() {
    let mut r = Registry::new();
    let limit = r.resource::<u64>();
    r.system_named("capped", move |_, changes, c| {
        let Some(limit) = limit.get() else {
            return;
        };
        for id in changes.set_of::<Trigger>() {
            c.set(id, Done(limit));
        }
    })
    .after_set::<Trigger>();
    let mut scheduler = Scheduler::new(r);
    let mut world = World::new();
    let id = host(&mut world, "a.example");
    // Not supplied yet: the system does nothing.
    let log = apply(&mut world, |c| c.set(id, Trigger(1)));
    scheduler.run(&mut world, log);
    assert!(world.get::<Done>(id).is_none());
    scheduler.provide(9u64);
    let log = apply(&mut world, |c| c.set(id, Trigger(2)));
    scheduler.run(&mut world, log);
    assert_eq!(world.get::<Done>(id), Some(&Done(9)));
}

#[test]
fn a_marked_buffer_splits_into_batches_that_give_the_same_world() {
    let build = |chunk: Option<usize>| {
        let mut world = World::new();
        let mut c = Commands::new();
        for i in 0..50u16 {
            let h = c.host(HostKey::parse(&format!("h{i}.example")).unwrap());
            c.set(h, Ping(u64::from(i)));
            c.cut();
        }
        let batches = match chunk {
            Some(limit) => c.into_chunks(limit),
            None => vec![c],
        };
        let count = batches.len();
        for batch in batches {
            let log = world.apply(batch);
            assert!(log.rejected().is_empty(), "{:?}", log.rejected());
        }
        (crate::graph::feed::fingerprint(&world), count)
    };
    let (whole, one) = build(None);
    assert_eq!(one, 1);
    let (split, many) = build(Some(10));
    // 100 commands, a mark after every 2: batches of exactly 10.
    assert_eq!(many, 10);
    assert_eq!(split, whole);
    // Under the limit, or without marks, the buffer stays whole.
    assert_eq!(build(Some(1_000)).1, 1);
    let mut unmarked = Commands::new();
    for i in 0..10u16 {
        unmarked.host(HostKey::parse(&format!("u{i}.example")).unwrap());
    }
    assert_eq!(unmarked.into_chunks(2).len(), 1);

    // A handle used across a mark is refused in the later batch, never a
    // panic and never the wrong entity.
    let mut c = Commands::new();
    let h = c.host(HostKey::parse("x.example").unwrap());
    c.cut();
    c.set(h, Ping(1));
    let mut world = World::new();
    let mut rejected = Vec::new();
    for batch in c.into_chunks(1) {
        rejected.extend(world.apply(batch).rejected().to_vec());
    }
    assert_eq!(rejected.len(), 1);
    assert_eq!(rejected[0].reason, RejectReason::UnresolvedHandle);
}

#[test]
fn a_system_s_marked_commands_are_applied_in_chunks() {
    // The scheduler splits what a system marked: more than one apply, the
    // same result.
    struct Counting(World, usize);
    impl WorldAccess for Counting {
        fn read<R>(&self, f: impl FnOnce(&World) -> R) -> R {
            f(&self.0)
        }
        fn apply(&mut self, commands: Commands) -> ChangeLog {
            self.1 += 1;
            self.0.apply(commands)
        }
    }
    let mut r = Registry::new();
    r.system_named("bulk", |world, _, c| {
        for (id, _) in world.iter::<Ping>() {
            c.set(id, Done(1));
            c.cut();
        }
    })
    .after_set::<Trigger>();
    let mut scheduler = Scheduler::new(r);
    let mut world = World::new();
    let total = CHUNK * 2 + 10;
    let mut c = Commands::new();
    for i in 0..total {
        let h = c.host(HostKey::parse(&format!("h{i}.example")).unwrap());
        c.set(h, Ping(1));
    }
    let h = c.host(HostKey::parse("go.example").unwrap());
    c.set(h, Trigger(1));
    let log = world.apply(c);
    let mut access = Counting(world, 0);
    let settled = scheduler.settle(&mut access, log);
    assert_eq!(access.1, 3, "two full chunks and the rest");
    assert_eq!(access.0.iter::<Done>().count(), total);
    assert_eq!(settled.log.set_of::<Done>().count(), total);
}

#[test]
fn the_world_wide_endpoint_cap_refuses_and_marks_the_world() {
    let mut world = World::with_caps(WorldCaps {
        endpoints_total: 5,
        ..WorldCaps::default()
    });
    let number = NonZeroU16::new(443).unwrap();
    let upsert = |world: &mut World, host: &str, path: &str| {
        let mut c = Commands::new();
        let h = c.host(HostKey::parse(host).unwrap());
        let p = c.port(h, Proto::Tcp, number);
        let e = c.endpoint(
            p,
            Method::new(b"GET"),
            EndpointPath::new(path.as_bytes()).unwrap(),
        );
        c.set(e, Ping(1));
        let log = world.apply(c);
        (log.entity(e), log)
    };
    // The cap is across ports and hosts (each far below its own cap).
    for i in 0..5 {
        let (id, log) = upsert(&mut world, &format!("h{i}.example"), "/a");
        assert!(id.is_some() && log.rejected().is_empty());
    }
    assert_eq!(world.endpoint_count(), 5);
    assert!(!world.endpoints_truncated());
    let version = world.version();
    let (id, log) = upsert(&mut world, "h9.example", "/b");
    assert!(id.is_none());
    assert_eq!(
        log.rejected()[0].reason,
        RejectReason::CapExceeded {
            kind: KeyKind::Endpoint,
            max: 5
        }
    );
    // The set on the refused endpoint is skipped too; the world says it
    // is short, and the version moved so readers notice.
    assert_eq!(log.rejected().len(), 2);
    assert!(world.endpoints_truncated());
    assert!(world.version() > version);
    assert_eq!(world.endpoint_count(), 5);
    // An endpoint that exists is still found.
    assert!(upsert(&mut world, "h0.example", "/a").0.is_some());

    // The count follows removals and merges, so room comes back.
    let h0 = world
        .lookup(&EntityKey::Host(HostKey::parse("h0.example").unwrap()))
        .unwrap();
    apply(&mut world, |c| c.despawn(h0));
    assert_eq!(world.endpoint_count(), 4);
    let host_of = |world: &World, name: &str| {
        world
            .lookup(&EntityKey::Host(HostKey::parse(name).unwrap()))
            .unwrap()
    };
    let (h1, h2) = (host_of(&world, "h1.example"), host_of(&world, "h2.example"));
    // Both have `GET /a` on 443: the two endpoints become one.
    apply(&mut world, |c| c.merge(h1, h2));
    assert_eq!(world.endpoint_count(), 3);
    let live = world
        .entities()
        .filter(|id| world.kind_of(*id) == Some(KeyKind::Endpoint))
        .count();
    assert_eq!(live, 3);
    assert!(upsert(&mut world, "h9.example", "/b").0.is_some());
    // Still marked: only a rebuild knows what was left out.
    assert!(world.endpoints_truncated());
    assert_eq!(WorldCaps::default().endpoints_total, 200_000);
}

/// One step of [`endpoint_count_case`]: (what, pick, pick, variant).
type CountOp = (u8, u8, u8, u8);

/// Runs `ops` and returns the first step after which the endpoint count
/// and the live endpoints differ (or the cap is exceeded).
fn endpoint_count_case(ops: &[CountOp]) -> Result<(), String> {
    let mut world = World::with_caps(WorldCaps {
        endpoints_total: 6,
        ..WorldCaps::default()
    });
    let hosts = ["a.test", "b.test", "10.0.0.1", "10.0.0.2"];
    let ids = |world: &World, kind: KeyKind| -> Vec<EntityId> {
        world
            .entities()
            .filter(|id| world.kind_of(*id) == Some(kind))
            .collect()
    };
    for (step, &(op, a, b, x)) in ops.iter().enumerate() {
        let mut c = Commands::new();
        match op {
            0 | 1 => {
                let h = c.host(HostKey::parse(hosts[usize::from(a)]).unwrap());
                let port = NonZeroU16::new(80 + u16::from(b)).unwrap();
                let p = c.port(h, Proto::Tcp, port);
                let path = format!("/{x}");
                c.endpoint(
                    p,
                    Method::new(b"GET"),
                    EndpointPath::new(path.as_bytes()).unwrap(),
                );
            }
            2 => {
                let all = ids(&world, KeyKind::Host);
                if let (Some(from), Some(into)) = (
                    all.get(usize::from(a) % all.len().max(1)),
                    all.get(usize::from(b) % all.len().max(1)),
                ) {
                    c.merge(*from, *into);
                }
            }
            3 => {
                let all = ids(&world, KeyKind::Port);
                if let (Some(from), Some(into)) = (
                    all.get(usize::from(a) % all.len().max(1)),
                    all.get(usize::from(b) % all.len().max(1)),
                ) {
                    if usize::from(x) % 2 == 0 {
                        c.merge(*from, *into);
                    } else {
                        c.despawn(*from);
                    }
                }
            }
            _ => {
                let all = ids(&world, KeyKind::Endpoint);
                if let Some(id) = all.get(usize::from(a) % all.len().max(1)) {
                    if x == 0 {
                        c.despawn(*id);
                    } else if let Some(into) = all.get(usize::from(b) % all.len()) {
                        c.merge(*id, *into);
                    }
                }
                let hosts_now = ids(&world, KeyKind::Host);
                if let (1, Some(h), Some(other)) = (x, hosts_now.first(), hosts_now.last()) {
                    // A host gaining another host's address merges them.
                    if let Some(key) = world.keys_of(*other).first().cloned() {
                        if h != other {
                            c.add_alias(*h, key);
                        }
                    }
                }
            }
        }
        world.apply(c);
        let live = ids(&world, KeyKind::Endpoint).len();
        if world.endpoint_count() != live || live > 6 {
            return Err(format!(
                "step {step} {:?}: count {} live {live}",
                (op, a, b, x),
                world.endpoint_count()
            ));
        }
    }
    Ok(())
}

/// The case the property below first found: a host merge cascading into
/// port and endpoint merges, where an endpoint left keyless regained a
/// key from a later merge and was counted out twice (fixed in `apply`).
#[test]
fn an_endpoint_keyless_mid_merge_is_counted_out_once() {
    let ops = [
        (0, 0, 2, 0),
        (0, 0, 0, 0),
        (4, 0, 0, 0),
        (4, 0, 0, 0),
        (0, 1, 0, 0),
        (3, 0, 1, 2),
        (3, 0, 1, 2),
        (0, 0, 0, 2),
        (0, 3, 1, 0),
        (2, 0, 1, 0),
        (3, 1, 2, 0),
        (4, 0, 1, 1),
        (0, 2, 0, 2),
        (0, 2, 1, 2),
        (2, 0, 1, 0),
    ];
    assert_eq!(endpoint_count_case(&ops), Ok(()));
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(192))]

    /// QA (EG4 review): the world-wide endpoint count is bookkeeping kept
    /// by hand through upserts, despawns, merges of hosts, ports and
    /// endpoints, and host aliases; after any sequence it equals the live
    /// endpoint entities, and never exceeds the cap.
    #[test]
    fn the_endpoint_count_equals_the_live_endpoints(
        ops in proptest::collection::vec((0u8..5, 0u8..4, 0u8..3, 0u8..3), 0..60),
    ) {
        proptest::prop_assert_eq!(endpoint_count_case(&ops), Ok(()));
    }
}
