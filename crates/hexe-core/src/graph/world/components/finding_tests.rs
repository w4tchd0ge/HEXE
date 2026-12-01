//! Finding linking: both orders, a target that comes back, a retarget,
//! and a host that gains the name a finding uses.

use std::time::{Duration, UNIX_EPOCH};

use super::*;
use crate::findings::{Asset, Finding as StoredFinding, FindingDraft, FindingPlace};
use crate::graph::feed::{self, RowPlace};
use crate::graph::world::systems::{Ingest, Scheduler};
use crate::history::HistoryId;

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

impl Rig {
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

    fn apply(&mut self, f: impl FnOnce(&World, &mut Commands)) {
        let mut c = Commands::new();
        f(&self.world, &mut c);
        let settled = self.scheduler.apply(&mut self.world, c);
        assert!(settled.report.failures.is_empty() && !settled.report.cut);
    }

    /// The findings sync of one finding, then the cascade.
    fn sync(&mut self, finding: &StoredFinding, rows: &[RowPlace]) {
        let place = place_of(finding, rows.len());
        let commands = feed::finding(&self.world, finding, Some(&place), rows);
        let settled = self.scheduler.apply(&mut self.world, commands);
        assert!(settled.log.rejected().is_empty());
    }

    /// What the finding is found on, by durable key, sorted.
    fn found_on(&self, id: FindingId) -> Vec<String> {
        let entity = self.world.lookup(&EntityKey::Finding(id)).expect("finding");
        let mut out: Vec<String> = self
            .world
            .neighbors(entity, &RelKind::FoundOn, Dir::Out)
            .iter()
            .map(|e| self.world.durable_key(*e).unwrap().to_string())
            .collect();
        out.sort();
        out
    }
}

fn stored(title: &str, assets: Vec<Asset>) -> StoredFinding {
    let mut draft = FindingDraft::titled(title);
    draft.assets = assets;
    let at = UNIX_EPOCH + Duration::from_secs(10);
    StoredFinding {
        id: FindingId::generate().unwrap(),
        seq: 1,
        draft,
        evidence: Vec::new(),
        created_at: at,
        updated_at: at,
        version: 1,
    }
}

fn place_of(f: &StoredFinding, rows: usize) -> FindingPlace {
    FindingPlace {
        id: f.id,
        seq: f.seq,
        title: f.draft.title.clone(),
        severity: f.draft.severity,
        host: f.draft.assets.first().map(|a| a.host.clone()),
        history: (rows > 0).then_some(HistoryId(1)),
        evidence: (1..rows).map(|n| HistoryId(i64::try_from(n).unwrap() + 1)).collect(),
    }
}

fn row(host: &str, port: u16, target: &str) -> RowPlace {
    feed::row_place(
        host,
        port,
        format!("GET {target} HTTP/1.1\r\n\r\n").as_bytes(),
    )
    .unwrap()
}

fn with_port(host: &str, port: u16) -> Asset {
    let mut asset = Asset::host(host);
    asset.port = Some(port);
    asset
}

/// A finding entity that names targets but that nothing has related yet:
/// what the system alone does with it.
fn bare_finding(rig: &mut Rig, targets: Vec<FindingTarget>) -> FindingId {
    let id = FindingId::generate().unwrap();
    rig.apply(|_, c| {
        let entity = c.upsert(EntityKey::Finding(id));
        c.set(
            entity,
            FindingTargets {
                targets,
                truncated: false,
            },
        );
    });
    id
}

fn target(host: &str, port: Option<u16>, path: Option<&str>) -> FindingTarget {
    FindingTarget {
        host: HostKey::parse(host).unwrap(),
        port: port.and_then(NonZeroU16::new),
        endpoint: path.map(|p| {
            (
                Method::new(b"GET"),
                EndpointPath::new(p.as_bytes()).unwrap(),
            )
        }),
    }
}

const ALL: [&str; 3] = [
    "endpoint:name:shop.example/tcp/443/GET /search",
    "host:name:shop.example",
    "port:name:shop.example/tcp/8443",
];

#[test]
fn a_finding_first_is_linked_when_its_targets_appear_later() {
    let mut rig = rig();
    let id = bare_finding(
        &mut rig,
        vec![
            target("shop.example", None, None),
            target("shop.example", Some(8443), None),
            target("shop.example", Some(443), Some("/search")),
        ],
    );
    // Nothing it names exists: no relation, and no entity was invented.
    assert!(rig.found_on(id).is_empty());
    assert_eq!(rig.world.len(), 1);

    // Traffic makes the host and the endpoint: linked at once, without a
    // findings sync.
    rig.traffic("shop.example", 443, "/search?q=1");
    assert_eq!(rig.found_on(id), [ALL[0], ALL[1]]);
    // Another endpoint of the host is not its business.
    rig.traffic("shop.example", 443, "/other");
    assert_eq!(rig.found_on(id), [ALL[0], ALL[1]]);
    // A scan (here: any writer) makes the port later still.
    rig.traffic("shop.example", 8443, "/");
    assert_eq!(rig.found_on(id), ALL);
}

#[test]
fn the_endpoint_first_then_the_finding_gives_the_same_links() {
    let mut rig = rig();
    rig.traffic("shop.example", 443, "/search?q=1");
    rig.traffic("shop.example", 8443, "/");
    let id = bare_finding(
        &mut rig,
        vec![
            target("shop.example", None, None),
            target("shop.example", Some(8443), None),
            target("shop.example", Some(443), Some("/search")),
        ],
    );
    assert_eq!(rig.found_on(id), ALL);
}

#[test]
fn the_findings_sync_and_the_system_agree_in_both_orders() {
    let finding = stored(
        "SQL injection",
        vec![Asset::host("shop.example"), with_port("shop.example", 8443)],
    );
    let rows = [row("shop.example", 443, "/search?q=1")];

    // Finding first (the sync names its targets, as in EG2), traffic later.
    let mut first = rig();
    first.sync(&finding, &rows);
    assert_eq!(first.found_on(finding.id), ALL);
    first.traffic("shop.example", 443, "/search?q=1");
    first.traffic("shop.example", 8443, "/");
    assert_eq!(first.found_on(finding.id), ALL);

    // Traffic first, the finding later.
    let mut second = rig();
    second.traffic("shop.example", 443, "/search?q=1");
    second.traffic("shop.example", 8443, "/");
    second.sync(&finding, &rows);
    assert_eq!(second.found_on(finding.id), ALL);

    // One world, whichever came first.
    assert_eq!(
        feed::fingerprint(&first.world),
        feed::fingerprint(&second.world)
    );
    let targets = first
        .world
        .lookup(&EntityKey::Finding(finding.id))
        .and_then(|e| first.world.get::<FindingTargets>(e))
        .unwrap();
    assert_eq!(targets.targets.len(), 3);
}

#[test]
fn a_target_that_went_away_and_came_back_is_linked_again() {
    let mut rig = rig();
    let finding = stored("XSS", vec![Asset::host("shop.example")]);
    let rows = [row("shop.example", 443, "/search")];
    rig.sync(&finding, &rows);
    assert_eq!(rig.found_on(finding.id), [ALL[0], ALL[1]]);

    // The host is removed (everything under it with it): the relations go.
    rig.apply(|world, c| {
        let host = world
            .lookup(&EntityKey::Host(HostKey::parse("shop.example").unwrap()))
            .unwrap();
        c.despawn(host);
    });
    assert!(rig.found_on(finding.id).is_empty());

    // It comes back through traffic: no findings sync runs, the finding's
    // version has not moved, and it is linked again.
    rig.traffic("shop.example", 443, "/search");
    assert_eq!(rig.found_on(finding.id), [ALL[0], ALL[1]]);
}

#[test]
fn a_retarget_removes_the_stale_relations() {
    let mut rig = rig();
    rig.traffic("shop.example", 443, "/search");
    rig.traffic("shop.example", 443, "/login");
    rig.traffic("other.example", 80, "/");
    let id = bare_finding(
        &mut rig,
        vec![
            target("shop.example", None, None),
            target("shop.example", Some(443), Some("/search")),
        ],
    );
    assert_eq!(rig.found_on(id), [ALL[0], ALL[1]]);

    // The finding now names another endpoint and another host.
    rig.apply(|world, c| {
        let entity = world.lookup(&EntityKey::Finding(id)).unwrap();
        c.set(
            entity,
            FindingTargets {
                targets: vec![
                    target("other.example", None, None),
                    target("shop.example", Some(443), Some("/login")),
                ],
                truncated: false,
            },
        );
    });
    assert_eq!(
        rig.found_on(id),
        [
            "endpoint:name:shop.example/tcp/443/GET /login",
            "host:name:other.example",
        ]
    );

    // Through the sync as well: one asset fewer, no row.
    let mut finding = stored(
        "IDOR",
        vec![Asset::host("shop.example"), Asset::host("other.example")],
    );
    rig.sync(&finding, &[row("shop.example", 443, "/search")]);
    assert_eq!(
        rig.found_on(finding.id),
        [ALL[0], "host:name:other.example", ALL[1]]
    );
    finding.draft.assets.truncate(1);
    rig.sync(&finding, &[]);
    assert_eq!(rig.found_on(finding.id), [ALL[1]]);
    // No targets at all: found nowhere.
    rig.apply(|world, c| {
        let entity = world.lookup(&EntityKey::Finding(finding.id)).unwrap();
        c.set(entity, FindingTargets::default());
    });
    assert!(rig.found_on(finding.id).is_empty());
}

#[test]
fn a_host_that_gains_the_name_a_finding_uses_is_linked() {
    let mut rig = rig();
    // The scan knows the host by address only; traffic went to the address.
    rig.traffic("192.0.2.10", 443, "/search");
    let id = bare_finding(
        &mut rig,
        vec![
            target("shop.example", None, None),
            target("shop.example", Some(443), Some("/search")),
        ],
    );
    assert!(rig.found_on(id).is_empty());
    // The name is validated for the address later: an alias key.
    rig.apply(|world, c| {
        let host = world
            .lookup(&EntityKey::Host(HostKey::parse("192.0.2.10").unwrap()))
            .unwrap();
        c.add_alias(host, EntityKey::Host(HostKey::parse("shop.example").unwrap()));
    });
    assert_eq!(
        rig.found_on(id),
        [
            "endpoint:ip:192.0.2.10/tcp/443/GET /search",
            "host:ip:192.0.2.10",
        ]
    );
}

#[test]
fn targets_are_capped_and_deduplicated() {
    let mut targets = FindingTargets::default();
    for i in 0..200u16 {
        targets.push(target("shop.example", Some(1 + i % 100), None));
    }
    assert_eq!(targets.targets.len(), MAX_FINDING_TARGETS);
    assert!(targets.truncated);
    let mut again = FindingTargets::default();
    again.push(target("shop.example", None, None));
    again.push(target("shop.example", None, None));
    assert_eq!(again.targets.len(), 1);
    assert!(!again.truncated);
}

/// QA (EG4 review): a finding on more hosts than its targets keep stays
/// found on every one the findings sync related it to: the linking system
/// must not take back the relations past the cap.
#[test]
fn a_finding_past_the_target_cap_keeps_every_relation_of_the_sync() {
    let mut rig = rig();
    let assets: Vec<Asset> = (0..100u16)
        .map(|i| Asset::host(format!("h{i}.example")))
        .collect();
    let finding = stored("TLS", assets);
    rig.sync(&finding, &[]);
    assert_eq!(rig.found_on(finding.id).len(), 100);
    // A later entity (traffic to one of the hosts) runs the system again.
    rig.traffic("h99.example", 443, "/");
    rig.traffic("h1.example", 443, "/");
    assert_eq!(rig.found_on(finding.id).len(), 100);
    // A second sync of the same finding: still all of them.
    rig.sync(&finding, &[]);
    assert_eq!(rig.found_on(finding.id).len(), 100);
}
