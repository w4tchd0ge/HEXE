//! Scope marking: hosts and endpoints, excludes, path-limited rules, a
//! rule change, merged hosts, and the query the markers exist for.

use std::collections::BTreeMap;
use std::num::NonZeroU16;

use super::*;
use crate::findings::FindingId;
use crate::graph::world::components::{Finding, Port, Tags};
use crate::graph::world::systems::{Ingest, Scheduler};
use crate::graph::world::{EndpointPath, EntityKey, HostKey, Method};
use crate::scope::ScopeRule;

struct Rig {
    world: World,
    scheduler: Scheduler,
    scope: SharedScope,
}

fn rig(scope: Scope) -> Rig {
    let mut scheduler = Scheduler::builtin();
    let scope = SharedScope::new(scope);
    scheduler.provide(scope.clone());
    Rig {
        world: World::new(),
        scheduler,
        scope,
    }
}

fn host_rule(spec: &str) -> ScopeRule {
    ScopeRule::host(spec).unwrap()
}

impl Rig {
    /// One recorded exchange, through the ingest systems and the cascade.
    fn traffic(&mut self, host: &str, port: u16, target: &str) {
        let request = format!("GET {target} HTTP/1.1\r\nHost: {host}\r\n\r\n");
        let commands = self.scheduler.ingest(&Ingest {
            host,
            port,
            source: "proxy",
            at_ms: 1,
            request: request.as_bytes(),
            response_head: b"",
        });
        let settled = self.scheduler.apply(&mut self.world, commands);
        assert!(settled.report.failures.is_empty());
    }

    /// Commands from outside, then the cascade.
    fn apply(&mut self, f: impl FnOnce(&World, &mut Commands)) {
        let mut c = Commands::new();
        f(&self.world, &mut c);
        let settled = self.scheduler.apply(&mut self.world, c);
        assert!(settled.report.failures.is_empty());
        assert!(!settled.report.cut);
    }

    /// The rules were edited: the event the engine sends.
    fn rules(&mut self, scope: Scope) {
        self.scope.set(scope);
        let commands = self.scheduler.event(&self.world, &ScopeRulesChanged);
        self.scheduler.apply(&mut self.world, commands);
    }

    /// Every marked entity by durable key: `in` or `excluded`.
    fn marks(&self) -> BTreeMap<String, &'static str> {
        let mut out = BTreeMap::new();
        for id in self.world.entities() {
            let mark = match (
                self.world.has::<InScope>(id),
                self.world.has::<Excluded>(id),
            ) {
                (true, false) => "in",
                (false, true) => "excluded",
                (false, false) => continue,
                (true, true) => "both (never)",
            };
            out.insert(self.world.durable_key(id).unwrap().to_string(), mark);
        }
        out
    }

    fn host(&self, name: &str) -> EntityId {
        self.world
            .lookup(&EntityKey::Host(HostKey::parse(name).unwrap()))
            .unwrap()
    }
}

fn map(pairs: &[(&str, &'static str)]) -> BTreeMap<String, &'static str> {
    pairs.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect()
}

#[test]
fn hosts_and_endpoints_are_marked_as_they_appear_and_ports_never() {
    let scope = Scope::new()
        .include(host_rule("shop.example"))
        .include(host_rule("192.0.2.0/24"))
        .exclude(host_rule("bank.example"));
    let mut rig = rig(scope);
    rig.traffic("shop.example", 443, "/cart?id=1");
    rig.traffic("192.0.2.7", 8080, "/status");
    rig.traffic("bank.example", 443, "/login");
    rig.traffic("other.example", 443, "/");
    assert_eq!(
        rig.marks(),
        map(&[
            ("host:name:shop.example", "in"),
            ("endpoint:name:shop.example/tcp/443/GET /cart", "in"),
            ("host:ip:192.0.2.7", "in"),
            ("endpoint:ip:192.0.2.7/tcp/8080/GET /status", "in"),
            ("host:name:bank.example", "excluded"),
            ("endpoint:name:bank.example/tcp/443/GET /login", "excluded"),
        ])
    );
    // Ports and parameters inherit nothing.
    assert!(rig
        .world
        .iter::<Port>()
        .all(|(id, _)| !rig.world.has::<InScope>(id) && !rig.world.has::<Excluded>(id)));
    // Marking again changes nothing: the system queues no command.
    let version = rig.world.version();
    rig.traffic("shop.example", 443, "/cart?id=1");
    let commands = rig.scheduler.event(&rig.world, &ScopeRulesChanged);
    assert!(commands.is_empty());
    assert!(rig.world.version() > version, "only `Seen` moved");
}

#[test]
fn a_path_limited_include_marks_only_the_matching_endpoints() {
    let rule = host_rule("shop.example").with_path("/api").unwrap();
    let mut rig = rig(Scope::new().include(rule));
    rig.traffic("shop.example", 443, "/api/orders");
    rig.traffic("shop.example", 443, "/apiary");
    rig.traffic("shop.example", 443, "/blog");
    rig.traffic("shop.example", 443, "/");
    // The host is what `Scope::host_status` says of it (a rule that names
    // the host puts it in tool scope even with a path limit); of its
    // endpoints only the ones under the path are marked. `/api`-style
    // prefixes are plain string prefixes.
    assert_eq!(
        rig.marks(),
        map(&[
            ("host:name:shop.example", "in"),
            ("endpoint:name:shop.example/tcp/443/GET /api/orders", "in"),
            ("endpoint:name:shop.example/tcp/443/GET /apiary", "in"),
        ])
    );

    // An exclude under an included host: the host stays in, the endpoints
    // under the excluded path are excluded.
    let scope = Scope::new()
        .include(host_rule("shop.example"))
        .exclude(host_rule("shop.example").with_path("/admin").unwrap());
    rig.rules(scope);
    rig.traffic("shop.example", 443, "/admin/users");
    assert_eq!(
        rig.marks(),
        map(&[
            ("host:name:shop.example", "in"),
            ("endpoint:name:shop.example/tcp/443/GET /api/orders", "in"),
            ("endpoint:name:shop.example/tcp/443/GET /apiary", "in"),
            ("endpoint:name:shop.example/tcp/443/GET /blog", "in"),
            ("endpoint:name:shop.example/tcp/443/GET /", "in"),
            (
                "endpoint:name:shop.example/tcp/443/GET /admin/users",
                "excluded"
            ),
        ])
    );
}

#[test]
fn a_rule_change_marks_everything_again() {
    let mut rig = rig(Scope::new());
    rig.traffic("shop.example", 443, "/cart");
    rig.traffic("other.example", 80, "/");
    // No rule: nothing is in scope (the strict reading).
    assert!(rig.marks().is_empty());

    rig.rules(Scope::new().include(host_rule("shop.example")));
    let included = map(&[
        ("host:name:shop.example", "in"),
        ("endpoint:name:shop.example/tcp/443/GET /cart", "in"),
    ]);
    assert_eq!(rig.marks(), included);

    // include → exclude: the markers swap, never both.
    rig.rules(
        Scope::new()
            .include(host_rule("shop.example"))
            .exclude(host_rule("shop.example")),
    );
    assert_eq!(
        rig.marks(),
        map(&[
            ("host:name:shop.example", "excluded"),
            ("endpoint:name:shop.example/tcp/443/GET /cart", "excluded"),
        ])
    );

    // exclude → removed: back to in scope; then no rule at all: unmarked.
    rig.rules(Scope::new().include(host_rule("shop.example")));
    assert_eq!(rig.marks(), included);
    rig.rules(Scope::new());
    assert!(rig.marks().is_empty());

    // A disabled rule decides nothing.
    rig.rules(Scope::new().include(host_rule("shop.example").enabled(false)));
    assert!(rig.marks().is_empty());
}

#[test]
fn a_rule_change_on_a_large_world_is_split_into_batches() {
    let mut rig = rig(Scope::new());
    rig.apply(|_, c| {
        let host = c.host(HostKey::parse("big.example").unwrap());
        let port = c.port(host, Proto::Tcp, NonZeroU16::new(443).unwrap());
        for i in 0..3_000 {
            let path = EndpointPath::new(format!("/p/{i}").as_bytes()).unwrap();
            let method = Method::new(b"GET");
            let e = c.endpoint(port, method, path.clone());
            c.set(e, Endpoint { method, path });
        }
    });
    rig.scope.set(Scope::new().include(host_rule("big.example")));
    let commands = rig.scheduler.event(&rig.world, &ScopeRulesChanged);
    assert_eq!(commands.len(), 3_001);
    let chunks = commands.into_chunks(1_000);
    assert!(
        chunks.len() >= 3 && chunks.iter().all(|c| c.len() <= 1_000 + REMARK_UNIT),
        "{:?}",
        chunks.iter().map(Commands::len).collect::<Vec<_>>()
    );
    for chunk in chunks {
        assert!(rig.world.apply(chunk).rejected().is_empty());
    }
    assert_eq!(rig.world.query::<(Endpoint, InScope)>().count(), 3_000);
}

#[test]
fn a_host_is_read_by_every_key_and_a_merge_keeps_the_right_marker() {
    // The rule names the address; traffic used the name.
    let mut rig = rig(Scope::new().include(host_rule("192.0.2.10")));
    rig.traffic("shop.example", 443, "/cart");
    assert!(rig.marks().is_empty());

    // A scan validates the name for the address: the traffic host is
    // merged into the scanned one. The survivor answers to both keys.
    rig.apply(|world, c| {
        let scanned = c.host(HostKey::parse("192.0.2.10").unwrap());
        c.set(scanned, Host::default());
        let traffic = world
            .lookup(&EntityKey::Host(HostKey::parse("shop.example").unwrap()))
            .unwrap();
        c.merge(traffic, scanned);
    });
    assert_eq!(
        rig.marks(),
        map(&[
            ("host:ip:192.0.2.10", "in"),
            ("endpoint:ip:192.0.2.10/tcp/443/GET /cart", "in"),
        ])
    );
    assert_eq!(rig.host("shop.example"), rig.host("192.0.2.10"));

    // An exclude by the other key wins over the include by the first.
    rig.rules(
        Scope::new()
            .include(host_rule("192.0.2.10"))
            .exclude(host_rule("shop.example")),
    );
    assert_eq!(
        rig.marks(),
        map(&[
            ("host:ip:192.0.2.10", "excluded"),
            ("endpoint:ip:192.0.2.10/tcp/443/GET /cart", "excluded"),
        ])
    );

    // The other order: an in-scope name-keyed host with a marker absorbs
    // nothing wrong when a second, unmarked host is merged into it, and a
    // new alias key alone re-marks it.
    let mut rig = self::rig(Scope::new().include(host_rule("198.51.100.5")));
    rig.traffic("api.example", 80, "/v1");
    assert!(rig.marks().is_empty());
    rig.apply(|world, c| {
        let host = world
            .lookup(&EntityKey::Host(HostKey::parse("api.example").unwrap()))
            .unwrap();
        c.add_alias(
            host,
            EntityKey::Host(HostKey::parse("198.51.100.5").unwrap()),
        );
    });
    assert_eq!(
        rig.marks(),
        map(&[
            ("host:ip:198.51.100.5", "in"),
            ("endpoint:ip:198.51.100.5/tcp/80/GET /v1", "in"),
        ])
    );
}

#[test]
fn the_scheme_comes_from_what_is_known_of_the_port() {
    use crate::graph::world::components::Service;
    use crate::scope::Protocol;
    // Only https is in scope.
    let rule = host_rule("shop.example").with_protocol(Protocol::Https);
    let mut rig = rig(Scope::new().include(rule));
    rig.traffic("shop.example", 443, "/a");
    rig.traffic("shop.example", 80, "/b");
    rig.traffic("shop.example", 8443, "/c");
    // 443 is https, 80 is http, an unknown port is tried both ways and is
    // in scope only when both schemes are (QA review: the request really
    // sent to 8443 may have been plain http, which this rule leaves out).
    let on = |rig: &Rig, port: u16, path: &str| {
        rig.marks()
            .contains_key(&format!("endpoint:name:shop.example/tcp/{port}/GET {path}"))
    };
    assert!(on(&rig, 443, "/a") && !on(&rig, 80, "/b") && !on(&rig, 8443, "/c"));

    // Only http in scope: the unknown port is still not marked; a scan
    // saying it speaks TLS settles it (setting `Service` re-marks).
    rig.rules(Scope::new().include(host_rule("shop.example").with_protocol(Protocol::Http)));
    assert!(!on(&rig, 443, "/a") && on(&rig, 80, "/b") && !on(&rig, 8443, "/c"));
    // Any scheme: the unknown port is in scope both ways.
    rig.rules(Scope::new().include(host_rule("shop.example")));
    assert!(on(&rig, 443, "/a") && on(&rig, 80, "/b") && on(&rig, 8443, "/c"));
    // An exclude limited to one scheme excludes the unknown port (the more
    // restrictive reading) but not the port known to speak the other.
    rig.rules(
        Scope::new()
            .include(host_rule("shop.example"))
            .exclude(host_rule("shop.example").with_protocol(Protocol::Http)),
    );
    let excluded = |rig: &Rig, port: u16, path: &str| {
        rig.marks()
            .get(&format!("endpoint:name:shop.example/tcp/{port}/GET {path}"))
            .copied()
            == Some("excluded")
    };
    assert!(on(&rig, 443, "/a") && !excluded(&rig, 443, "/a"));
    assert!(excluded(&rig, 80, "/b") && excluded(&rig, 8443, "/c"));
    // Only https again: 8443 unmarked until a scan says it speaks TLS;
    // setting `Service` re-marks the port's endpoints.
    rig.rules(Scope::new().include(host_rule("shop.example").with_protocol(Protocol::Https)));
    assert!(!on(&rig, 8443, "/c"));
    rig.apply(|world, c| {
        let host = world
            .lookup(&EntityKey::Host(HostKey::parse("shop.example").unwrap()))
            .unwrap();
        let port = c.port(host, Proto::Tcp, NonZeroU16::new(8443).unwrap());
        c.set(
            port,
            Service {
                tunnel: Some("ssl".to_owned()),
                ..Service::default()
            },
        );
    });
    assert!(on(&rig, 8443, "/c"));
}

#[test]
fn in_scope_endpoints_with_a_finding_is_one_query() {
    let mut rig = rig(Scope::new()
        .include(host_rule("shop.example"))
        .exclude(host_rule("shop.example").with_path("/admin").unwrap()));
    for path in ["/cart", "/search", "/admin/users", "/about"] {
        rig.traffic("shop.example", 443, path);
    }
    rig.traffic("other.example", 443, "/cart");
    // Findings on: an in-scope endpoint, an excluded one, an out-of-scope
    // one. A tag on another in-scope endpoint is not a finding.
    rig.apply(|world, c| {
        let endpoint = |host: &str, path: &str| {
            let host = world
                .lookup(&EntityKey::Host(HostKey::parse(host).unwrap()))
                .unwrap();
            let port = world
                .lookup(&EntityKey::port(host, Proto::Tcp, 443).unwrap())
                .unwrap();
            world
                .lookup(&EntityKey::Endpoint {
                    port,
                    method: Method::new(b"GET"),
                    path: EndpointPath::new(path.as_bytes()).unwrap(),
                })
                .unwrap()
        };
        let targets = [
            endpoint("shop.example", "/search"),
            endpoint("shop.example", "/admin/users"),
            endpoint("other.example", "/cart"),
        ];
        for (n, target) in targets.into_iter().enumerate() {
            let finding = c.upsert(EntityKey::Finding(FindingId::from_bytes([u8::try_from(n).unwrap() + 1; 16])));
            c.relate(finding, RelKind::FoundOn, target);
        }
        c.set(
            endpoint("shop.example", "/about"),
            Tags {
                tags: ["todo".to_owned()].into(),
            },
        );
    });
    let world = &rig.world;
    let mut hits: Vec<String> = world
        .query::<(Endpoint, InScope)>()
        .filter(|e| world.has_incoming(e.id, &RelKind::FoundOn))
        .map(|e| e.data.0.path.as_str().to_owned())
        .collect();
    hits.sort();
    assert_eq!(hits, ["/search"]);
    // The same question the other way round agrees.
    assert_eq!(world.query::<(Endpoint, InScope)>().count(), 3);
    assert_eq!(world.query::<(Endpoint, Excluded)>().count(), 1);
    assert_eq!(world.iter::<Finding>().count(), 0);
}

#[test]
fn without_a_scope_the_system_marks_nothing() {
    // A scheduler nobody gave the project scope to (a private task).
    let mut scheduler = Scheduler::builtin();
    let mut world = World::new();
    let commands = scheduler.ingest(&Ingest {
        host: "shop.example",
        port: 443,
        source: "proxy",
        at_ms: 1,
        request: b"GET / HTTP/1.1\r\n\r\n",
        response_head: b"",
    });
    scheduler.apply(&mut world, commands);
    assert_eq!(world.count_named("in_scope"), 0);
    assert!(scheduler.event(&world, &ScopeRulesChanged).is_empty());
}

/// A small random rule set over the hosts, ports and paths the property
/// below sends traffic to.
fn rules_of(picks: &[(u8, u8, bool)]) -> Scope {
    use crate::scope::Protocol;
    let mut scope = Scope::new();
    for (host, shape, exclude) in picks {
        let name = ["a.test", "b.test", "192.0.2.9", "*.c.test"][usize::from(*host % 4)];
        let rule = host_rule(name);
        let rule = match shape % 5 {
            0 => rule,
            1 => rule.with_protocol(Protocol::Https),
            2 => rule.with_protocol(Protocol::Http),
            3 => rule.with_path("/x").unwrap(),
            _ => rule.with_ports("8080").unwrap(),
        };
        scope = if *exclude {
            scope.exclude(rule)
        } else {
            scope.include(rule)
        };
    }
    scope
}

/// The schemes the scope system tries for a port nothing more is known of.
fn schemes_for(port: u16) -> &'static [Scheme] {
    match port {
        443 => &[Scheme::Https],
        80 => &[Scheme::Http],
        _ => &[Scheme::Http, Scheme::Https],
    }
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(96))]

    /// QA (EG4 review): marking again after a rule change gives exactly
    /// the markers a fresh world built under the new rules gets, and an
    /// endpoint is never marked in scope when one of the schemes it may
    /// have been reached with is out of scope or excluded.
    #[test]
    fn a_re_mark_equals_a_fresh_mark(
        traffic in proptest::collection::vec((0u8..4, 0u8..4, 0u8..3), 0..24),
        before in proptest::collection::vec((0u8..4, 0u8..5, proptest::bool::ANY), 0..4),
        after in proptest::collection::vec((0u8..4, 0u8..5, proptest::bool::ANY), 0..4),
    ) {
        let hosts = ["a.test", "b.test", "192.0.2.9", "d.c.test"];
        let ports = [80u16, 443, 8080, 9000];
        let paths = ["/", "/x/y", "/z"];
        let send = |rig: &mut Rig| {
            for (h, p, q) in &traffic {
                rig.traffic(hosts[usize::from(*h)], ports[usize::from(*p)], paths[usize::from(*q)]);
            }
        };
        let mut moved = rig(rules_of(&before));
        send(&mut moved);
        moved.rules(rules_of(&after));
        let mut fresh = rig(rules_of(&after));
        send(&mut fresh);
        let marks = fresh.marks();
        proptest::prop_assert_eq!(moved.marks(), marks.clone());

        // The safety rule, checked against `Scope` itself.
        let scope = rules_of(&after);
        for (h, p, q) in &traffic {
            let (host, port, path) =
                (hosts[usize::from(*h)], ports[usize::from(*p)], paths[usize::from(*q)]);
            let kind = if host.parse::<std::net::IpAddr>().is_ok() { "ip" } else { "name" };
            let key = format!("endpoint:{kind}:{host}/tcp/{port}/GET {path}");
            if marks.get(&key) == Some(&"in") {
                for scheme in schemes_for(port) {
                    let url = UrlParts::new(*scheme, host, port, path);
                    proptest::prop_assert_eq!(scope.url_status(&url), ScopeStatus::InScope, "{}", key);
                }
            }
        }
    }
}
