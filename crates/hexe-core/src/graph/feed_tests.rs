//! Tests for the feed functions: pure, no stores.

use std::net::IpAddr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::assets::{Host, HostId, Hostname, HostnameSource, Proto, Service, ServiceId};
use crate::findings::{
    Asset, Finding as StoredFinding, FindingDraft, FindingId, FindingPlace, Severity,
};
use crate::graph::world::components as comp;
use crate::graph::world::{
    Dir, EndpointPath, EntityId, EntityKey, GraphChange, HostKey, Method, ParamLocation, ParamName,
    RelKind, World,
};
use crate::graph::CredRef;
use crate::history::HistoryId;

use super::*;

fn at(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

fn name(text: &str, validated: bool) -> Hostname {
    Hostname {
        name: text.to_owned(),
        source: HostnameSource::Scan,
        validated,
    }
}

fn host(row: i64, addresses: &[&str], names: Vec<Hostname>) -> Host {
    Host {
        id: HostId(row),
        addresses: addresses
            .iter()
            .map(|a| a.parse::<IpAddr>().unwrap())
            .collect(),
        mac: None,
        hostnames: names,
        os: Some("Linux 5.x".to_owned()),
        os_accuracy: Some(96),
        os_cpe: vec!["cpe:/o:linux:linux_kernel:5".to_owned()],
        state: "up".to_owned(),
        scripts: Vec::new(),
        first_seen: at(1_000),
        last_seen: at(2_000),
        last_import: None,
        notes: String::new(),
    }
}

fn service(row: i64, host: i64, port: u16, svc: &str) -> Service {
    Service {
        id: ServiceId(row),
        host_id: HostId(host),
        proto: Proto::Tcp,
        port,
        state: "open".to_owned(),
        name: Some(svc.to_owned()),
        product: Some("nginx".to_owned()),
        version: Some("1.24.0".to_owned()),
        extrainfo: None,
        ostype: None,
        tunnel: None,
        cpe: Vec::new(),
        scripts: Vec::new(),
        first_seen: at(1_000),
        last_seen: at(2_000),
        last_import: None,
        seen_in_last_import: true,
        source: None,
    }
}

fn traffic(host: &str, port: u16, at_ms: i64, request: &str) -> Exchange {
    Exchange {
        host: host.to_owned(),
        port,
        source: "proxy".to_owned(),
        at_ms,
        request: request.as_bytes().to_vec(),
    }
}

fn sync_assets(world: &mut World, hosts: &[Host], services: &[Service]) -> AssetFeed {
    let mut plan = assets(world, hosts, services, &[]);
    let commands = std::mem::take(&mut plan.commands);
    let log = world.apply(commands);
    assert!(log.rejected().is_empty(), "{:?}", log.rejected());
    plan
}

fn host_by(world: &World, key: &str) -> Option<EntityId> {
    world.lookup(&EntityKey::Host(HostKey::parse(key).unwrap()))
}

fn hosts_in(world: &World) -> usize {
    world.iter::<comp::Host>().count()
}

#[test]
fn an_exchange_makes_host_port_endpoint_and_params_with_seen_and_provenance() {
    let mut world = World::new();
    let request = "POST /api/../api/login?next=%2Fhome&id=7 HTTP/1.1\r\n\
                   Host: other.example\r\nCookie: sid=abc; theme=dark\r\n\
                   Content-Type: application/x-www-form-urlencoded\r\n\
                   Content-Length: 17\r\n\r\nuser=alice&pw=x1y";
    let log = world.apply(exchange(traffic("Shop.Example.", 8443, 5_000, request)));
    assert!(log.rejected().is_empty(), "{:?}", log.rejected());

    // The host is the connection target (normalised), never the Host header.
    let host = host_by(&world, "shop.example").expect("host");
    assert!(host_by(&world, "other.example").is_none());
    assert_eq!(
        world.get::<comp::Seen>(host),
        Some(&comp::Seen::once(5_000))
    );
    let from = world.get::<comp::Provenance>(host).expect("provenance");
    assert_eq!(from.sources[0].source, "proxy");
    let names = &world.get::<comp::Host>(host).unwrap().names;
    assert_eq!(
        (names[0].name.as_str(), names[0].validated),
        ("shop.example", false)
    );

    let port = world
        .lookup(&EntityKey::port(host, Proto::Tcp, 8443).unwrap())
        .expect("port");
    assert_eq!(world.get::<comp::Port>(port).unwrap().state, None);

    // Method as sent, path normalised, query dropped.
    let endpoint = world
        .lookup(&EntityKey::Endpoint {
            port,
            method: Method::new(b"POST"),
            path: EndpointPath::new(b"/api/login").unwrap(),
        })
        .expect("endpoint");
    assert_eq!(world.get::<comp::Seen>(endpoint).unwrap().count, 1);
    for (location, param) in [
        (ParamLocation::Query, "next"),
        (ParamLocation::Query, "id"),
        (ParamLocation::Form, "user"),
        (ParamLocation::Form, "pw"),
    ] {
        let id = world
            .lookup(&EntityKey::Param {
                endpoint,
                location,
                name: ParamName::new(location, param.as_bytes()).unwrap(),
            })
            .unwrap_or_else(|| panic!("{location:?} {param}"));
        assert_eq!(world.get::<comp::Seen>(id).unwrap().count, 1);
        assert!(world.has::<comp::Provenance>(id));
    }

    // Cookies hang under the port's root endpoint, not under the path.
    let root = world
        .lookup(&EntityKey::Endpoint {
            port,
            method: Method::any(),
            path: EndpointPath::root(),
        })
        .expect("cookie root");
    for cookie in ["sid", "theme"] {
        let key = EntityKey::Param {
            endpoint: root,
            location: ParamLocation::Cookie,
            name: ParamName::new(ParamLocation::Cookie, cookie.as_bytes()).unwrap(),
        };
        let id = world
            .lookup(&key)
            .unwrap_or_else(|| panic!("cookie {cookie}"));
        assert_eq!(
            world.get::<comp::Param>(id).unwrap().location,
            ParamLocation::Cookie
        );
        assert!(world
            .lookup(&EntityKey::Param {
                endpoint,
                location: ParamLocation::Cookie,
                name: ParamName::new(ParamLocation::Cookie, cookie.as_bytes()).unwrap(),
            })
            .is_none());
    }
}

#[test]
fn json_params_are_keyed_by_path_and_a_repeat_only_moves_seen() {
    let mut world = World::new();
    let body = r#"{"user":{"name":"a"},"tags":["x","y"]}"#;
    let request = format!(
        "POST /api HTTP/1.1\r\nHost: h.test\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    world.apply(exchange(traffic("h.test", 80, 1_000, &request)));
    let entities = world.len();
    let json: Vec<String> = world
        .iter::<comp::Param>()
        .filter(|(_, p)| p.location == ParamLocation::Json)
        .map(|(_, p)| p.name.escaped())
        .collect();
    assert!(!json.is_empty(), "json params are found");
    // The two array items are one parameter (indices folded).
    assert_eq!(
        json.iter().filter(|n| n.contains("tags")).count(),
        1,
        "{json:?}"
    );

    // The same exchange again: no new entity, the counts add up.
    world.apply(exchange(traffic("h.test", 80, 9_000, &request)));
    assert_eq!(world.len(), entities);
    let host = host_by(&world, "h.test").unwrap();
    assert_eq!(
        world.get::<comp::Seen>(host),
        Some(&comp::Seen {
            first: 1_000,
            last: 9_000,
            count: 2
        })
    );
}

#[test]
fn a_part_without_a_key_is_left_out_with_what_hangs_under_it() {
    let mut world = World::new();
    // A host the scope would not accept: nothing at all.
    world.apply(exchange(traffic(
        "not a host",
        80,
        1,
        "GET / HTTP/1.1\r\n\r\n",
    )));
    assert!(world.is_empty());
    // Port 0: the host, nothing under it.
    world.apply(exchange(traffic(
        "h.test",
        0,
        1,
        "GET /a?x=1 HTTP/1.1\r\n\r\n",
    )));
    assert_eq!(world.len(), 1);
    // No request line: host and port, no endpoint.
    world.apply(exchange(traffic("h.test", 80, 1, "\r\n\r\n")));
    assert_eq!(world.iter::<comp::Endpoint>().count(), 0);
    assert_eq!(world.iter::<comp::Port>().count(), 1);
}

#[test]
fn scan_then_traffic_is_one_host_with_data_from_both() {
    let mut world = World::new();
    let hosts = [host(1, &["192.0.2.10"], vec![name("shop.example", true)])];
    let services = [service(1, 1, 443, "https")];
    let plan = sync_assets(&mut world, &hosts, &services);
    assert!(!plan.rebuild);
    assert!(assets_mirrored(&world, &hosts, &services));
    world.apply(exchange(traffic(
        "shop.example",
        443,
        7_000,
        "GET /cart?item=1 HTTP/1.1\r\nHost: shop.example\r\n\r\n",
    )));

    assert_eq!(hosts_in(&world), 1, "one host entity");
    let by_name = host_by(&world, "shop.example").unwrap();
    assert_eq!(Some(by_name), host_by(&world, "192.0.2.10"));
    // Scan data.
    let data = world.get::<comp::Host>(by_name).unwrap();
    assert_eq!(
        data.addresses,
        vec!["192.0.2.10".parse::<IpAddr>().unwrap()]
    );
    assert!(data
        .names
        .iter()
        .any(|n| n.name == "shop.example" && n.validated));
    assert_eq!(world.get::<comp::Os>(by_name).unwrap().accuracy, Some(96));
    // Traffic data on the same entity.
    assert_eq!(world.get::<comp::Seen>(by_name).unwrap().count, 1);
    let sources: Vec<&str> = world
        .get::<comp::Provenance>(by_name)
        .unwrap()
        .sources
        .iter()
        .map(|s| s.source.as_str())
        .collect();
    assert_eq!(sources, vec![NMAP, "proxy"]);
    // One port: the scanned service, also seen in traffic; traffic never
    // erased the scan's fields.
    assert_eq!(world.iter::<comp::Port>().count(), 1);
    let (port, data) = world.iter::<comp::Port>().next().unwrap();
    assert_eq!(data.state.as_deref(), Some("open"));
    assert_eq!(
        world.get::<comp::Service>(port).unwrap().product.as_deref(),
        Some("nginx")
    );
    assert_eq!(world.get::<comp::Seen>(port).unwrap().count, 1);
}

#[test]
fn traffic_then_scan_merges_into_the_same_world() {
    let hosts = [host(1, &["192.0.2.10"], vec![name("shop.example", true)])];
    let services = [service(1, 1, 443, "https")];
    let request = "GET /cart?item=1 HTTP/1.1\r\nHost: shop.example\r\n\r\n";

    let mut scan_first = World::new();
    sync_assets(&mut scan_first, &hosts, &services);
    scan_first.apply(exchange(traffic("shop.example", 443, 7_000, request)));

    let mut traffic_first = World::new();
    traffic_first.apply(exchange(traffic("shop.example", 443, 7_000, request)));
    let by_name = host_by(&traffic_first, "shop.example").unwrap();
    let mut plan = assets(&traffic_first, &hosts, &services, &[]);
    let log = traffic_first.apply(std::mem::take(&mut plan.commands));
    assert!(log.rejected().is_empty(), "{:?}", log.rejected());
    let scanned = host_by(&traffic_first, "192.0.2.10").unwrap();
    assert!(
        log.changes().contains(&GraphChange::EntityMerged {
            from: by_name,
            into: scanned
        }),
        "{:?}",
        log.changes()
    );

    assert_eq!(hosts_in(&traffic_first), 1);
    assert_eq!(traffic_first.iter::<comp::Port>().count(), 1);
    assert!(assets_mirrored(&traffic_first, &hosts, &services));
    // Whatever the order, the same world.
    assert_eq!(fingerprint(&traffic_first), fingerprint(&scan_first));
    let (_, port) = traffic_first.iter::<comp::Port>().next().unwrap();
    assert_eq!(
        port.state.as_deref(),
        Some("open"),
        "the scan's state is kept"
    );
}

/// Decision 6 as amended (user, 2026-11-27; spec question 7 = yes): a
/// recorded name joins its host whether or not it passed the strict syntax
/// check, and whatever its source, in both orders. (EG2 pinned the opposite
/// as `an_unvalidated_name_does_not_merge`.)
#[test]
fn an_unvalidated_recorded_name_joins_its_host_in_both_orders() {
    for (spelled, source) in [
        ("evil.example", HostnameSource::Ptr),
        ("web_01.corp.test", HostnameSource::Scan),
        ("cert.example", HostnameSource::Cert),
    ] {
        let mut recorded = name(spelled, false);
        recorded.source = source;
        let hosts = [host(1, &["192.0.2.10"], vec![recorded])];
        let mut worlds = Vec::new();
        for scan_first in [true, false] {
            let mut world = World::new();
            let request = format!("GET / HTTP/1.1\r\nHost: {spelled}\r\n\r\n");
            if scan_first {
                sync_assets(&mut world, &hosts, &[]);
            }
            world.apply(exchange(traffic(spelled, 80, 1, &request)));
            if !scan_first {
                sync_assets(&mut world, &hosts, &[]);
            }
            assert_eq!(hosts_in(&world), 1, "{spelled}, scan first: {scan_first}");
            assert_eq!(host_by(&world, spelled), host_by(&world, "192.0.2.10"));
            let scanned = host_by(&world, "192.0.2.10").unwrap();
            let mirror = world.get::<comp::AssetHost>(scanned).unwrap();
            assert_eq!(mirror.names, vec![spelled]);
            // The name keeps the source the scan gave it, in either order.
            let data = world.get::<comp::Host>(scanned).unwrap();
            let entry = data.names.iter().find(|n| n.name == spelled).unwrap();
            assert_eq!(entry.source, source.as_str(), "scan first: {scan_first}");
            worlds.push(fingerprint(&world));
        }
        assert_eq!(worlds[0], worlds[1], "{spelled}: same world in both orders");
    }
}

/// A recorded name the scope's host normaliser refuses gets no key: it
/// stays a name of the scanned host only.
#[test]
fn a_recorded_name_the_scope_refuses_is_no_key() {
    let mut world = World::new();
    let hosts = [host(1, &["192.0.2.10"], vec![name("bad name!", false)])];
    sync_assets(&mut world, &hosts, &[]);
    let id = host_by(&world, "192.0.2.10").unwrap();
    assert_eq!(world.keys_of(id).len(), 1);
}

#[test]
fn a_multi_address_host_answers_to_every_address_and_validated_name() {
    let mut world = World::new();
    let hosts = [host(
        1,
        &["192.0.2.10", "2001:db8::10"],
        vec![name("a.example", true), name("b.example", true)],
    )];
    sync_assets(&mut world, &hosts, &[]);
    let id = host_by(&world, "192.0.2.10").unwrap();
    for key in ["2001:db8::10", "[2001:db8::10]", "a.example", "B.Example"] {
        assert_eq!(host_by(&world, key), Some(id), "{key}");
    }
    assert_eq!(world.keys_of(id).len(), 4);
    // Syncing the same rows again changes nothing.
    let mut plan = assets(&world, &hosts, &[], &[]);
    let log = world.apply(std::mem::take(&mut plan.commands));
    assert!(!log.changed(), "{:?}", log.changes());
    assert!(!plan.rebuild);
}

#[test]
fn two_scanned_hosts_that_share_a_validated_name_stay_two() {
    let mut world = World::new();
    let hosts = [
        host(1, &["192.0.2.10"], vec![name("lb.example", true)]),
        host(2, &["192.0.2.11"], vec![name("lb.example", true)]),
    ];
    let services = [service(1, 1, 80, "http"), service(2, 2, 80, "http")];
    sync_assets(&mut world, &hosts, &services);
    assert_eq!(hosts_in(&world), 2);
    assert!(assets_mirrored(&world, &hosts, &services));
    // The first row keeps the name; a later sync does not move it.
    assert_eq!(host_by(&world, "lb.example"), host_by(&world, "192.0.2.10"));
    sync_assets(&mut world, &hosts, &services);
    assert_eq!(hosts_in(&world), 2);
    assert_eq!(host_by(&world, "lb.example"), host_by(&world, "192.0.2.10"));
}

#[test]
fn a_later_scan_updates_what_it_reports_and_keeps_the_rest() {
    let mut world = World::new();
    let hosts = [host(1, &["192.0.2.10"], Vec::new())];
    sync_assets(&mut world, &hosts, &[service(1, 1, 22, "ssh")]);
    let mut again = service(1, 1, 22, "ssh");
    again.state = "filtered".to_owned();
    again.product = None;
    again.version = Some("9.6".to_owned());
    sync_assets(&mut world, &hosts, &[again]);
    let (port, data) = world.iter::<comp::Port>().next().unwrap();
    assert_eq!(data.state.as_deref(), Some("filtered"));
    let svc = world.get::<comp::Service>(port).unwrap();
    assert_eq!(
        svc.product.as_deref(),
        Some("nginx"),
        "an absent field is kept"
    );
    assert_eq!(
        svc.version.as_deref(),
        Some("9.6"),
        "a reported one is updated"
    );
}

#[test]
fn asset_data_that_went_away_asks_for_a_rebuild() {
    let mut world = World::new();
    let before = [host(1, &["192.0.2.10"], vec![name("old.example", true)])];
    sync_assets(&mut world, &before, &[service(1, 1, 80, "http")]);
    // The validated name is gone.
    let after = [host(1, &["192.0.2.10"], Vec::new())];
    assert!(assets(&world, &after, &[service(1, 1, 80, "http")], &[]).rebuild);
    // A service row is gone.
    assert!(assets(&world, &before, &[], &[]).rebuild);
    // A host row is gone.
    assert!(assets(&world, &[], &[], &[]).rebuild);
    // Nothing went away.
    assert!(!assets(&world, &before, &[service(1, 1, 80, "http")], &[]).rebuild);
}

#[test]
fn a_discovered_url_is_an_endpoint_under_the_scanned_host() {
    let mut world = World::new();
    let hosts = [host(1, &["192.0.2.10"], vec![name("shop.example", true)])];
    let url = DiscoveredNode::from_url("https://shop.example/admin/?x=1", Some(403), "ffuf")
        .expect("a valid URL");
    let mut plan = assets(&world, &hosts, &[], &[url]);
    world.apply(std::mem::take(&mut plan.commands));
    assert_eq!(hosts_in(&world), 1);
    let (id, found) = world.iter::<comp::Discovered>().next().expect("discovered");
    assert_eq!((found.status, found.source.as_str()), (Some(403), "ffuf"));
    assert_eq!(
        world.get::<comp::Endpoint>(id).unwrap().path.as_str(),
        "/admin/"
    );
    let host = world.ancestors(id, &RelKind::Contains).pop();
    assert_eq!(host, host_by(&world, "192.0.2.10"));
}

/// OPENAPI: a described path is one endpoint per method it names, and no
/// `GET` it does not name; what a tool found keeps the tool's word.
#[test]
fn described_methods_are_endpoints_of_their_own() {
    let node = |source: &str, status, methods: &[&str]| {
        let mut n =
            DiscoveredNode::from_url("https://shop.example/users/{id}", status, source).unwrap();
        n.described = methods.iter().map(|m| Method::new(m.as_bytes())).collect();
        n
    };
    let found = |n: DiscoveredNode| {
        let mut world = World::new();
        let mut plan = assets(&world, &[], &[], &[n]);
        world.apply(std::mem::take(&mut plan.commands));
        let mut out: Vec<(String, String)> = world
            .iter::<comp::Discovered>()
            .map(|(id, d)| {
                let e = world.get::<comp::Endpoint>(id).unwrap();
                (e.method.as_str().to_owned(), d.source.clone())
            })
            .collect();
        out.sort();
        out
    };
    let api = crate::assets::API_SOURCE;
    let row = |m: &str, s: &str| (m.to_owned(), s.to_owned());
    assert_eq!(
        found(node(api, None, &["PUT", "DELETE"])),
        [row("DELETE", api), row("PUT", api)]
    );
    assert_eq!(
        found(node("ffuf", Some(200), &["GET", "PUT"])),
        [row("GET", "ffuf"), row("PUT", api)]
    );
}

/// A plan cut into buffers gives the same world as the one-buffer plan,
/// whatever the buffer size: on an empty world, on one traffic reached
/// first (the merge) and on a second sync over rows the world already
/// mirrors. Every buffer stands on its own (nothing is refused), and the
/// mirror check holds only once the last buffer is in.
#[test]
fn a_chunked_asset_plan_gives_the_same_world_as_the_whole_plan() {
    let mut hosts = vec![
        host(
            1,
            &["192.0.2.10", "2001:db8::10"],
            vec![name("shop.example", true), name("ptr.isp.example", false)],
        ),
        // Shares a validated name with row 1: stays its own host.
        host(2, &["192.0.2.11"], vec![name("shop.example", true)]),
        host(3, &["192.0.2.12"], vec![name("api.example", true)]),
        // No address: its validated name is its first key.
        host(4, &[], vec![name("named.example", true)]),
        // Nothing usable: no entity.
        host(5, &[], vec![]),
    ];
    let mut services = Vec::new();
    for (i, h) in (1..=5i64).enumerate() {
        for (j, port) in [22u16, 80, 443, 8443].into_iter().enumerate() {
            let row = i64::try_from(i * 4 + j).unwrap() + 1;
            services.push(service(row, h, port, "svc"));
        }
    }
    // A zero port is skipped.
    services.push(service(99, 1, 0, "none"));
    let urls: Vec<DiscoveredNode> = [
        "https://shop.example/admin/",
        "http://192.0.2.12/backup.zip",
        "https://elsewhere.example:8443/x",
    ]
    .iter()
    .filter_map(|u| DiscoveredNode::from_url(u, Some(200), "ffuf"))
    .collect();
    assert_eq!(urls.len(), 3);
    let request = "GET /cart?item=1 HTTP/1.1\r\nHost: api.example\r\n\r\n";

    for traffic_first in [false, true] {
        let seed = || {
            let mut world = World::new();
            if traffic_first {
                world.apply(exchange(traffic("api.example", 443, 7_000, request)));
            }
            world
        };
        let mut whole = seed();
        let mut plan = assets(&whole, &hosts, &services, &urls);
        assert!(!plan.rebuild);
        let total = plan.commands.len();
        whole.apply(std::mem::take(&mut plan.commands));

        for chunk in [1usize, 2, 7, 50, usize::MAX] {
            let mut world = seed();
            let plan = assets_chunked(&world, &hosts, &services, &urls, chunk);
            assert!(!plan.rebuild);
            if chunk == 1 {
                // One unit per buffer: far more than one buffer.
                assert!(plan.chunks.len() > 20, "{}", plan.chunks.len());
            }
            if chunk == usize::MAX {
                assert_eq!(plan.chunks.len(), 1);
                assert_eq!(plan.chunks[0].len(), total, "the plan `assets` returns");
            }
            let last = plan.chunks.len() - 1;
            for (i, commands) in plan.chunks.into_iter().enumerate() {
                assert!(!commands.is_empty());
                if chunk > 1 && i < last {
                    assert!(
                        !assets_mirrored(&world, &hosts, &services),
                        "half-applied is not a mirror (chunk {chunk}, buffer {i})"
                    );
                }
                let log = world.apply(commands);
                assert!(log.rejected().is_empty(), "{:?}", log.rejected());
            }
            // Row 5 has no entity, so the exact mirror check fails for both
            // alike; without it and the services nothing was made for, the
            // mirror holds.
            assert_eq!(
                assets_mirrored(&world, &hosts, &services),
                assets_mirrored(&whole, &hosts, &services)
            );
            let made: Vec<Service> = services
                .iter()
                .filter(|s| s.host_id.0 != 5 && s.port != 0)
                .cloned()
                .collect();
            assert!(assets_mirrored(&world, &hosts[..4], &made));
            assert_eq!(
                fingerprint(&world),
                fingerprint(&whole),
                "chunk {chunk}, traffic first {traffic_first}"
            );

            // A second sync (the rows are known now) in buffers, with one
            // more service: still the same as the whole plan.
            let mut more = services.clone();
            more.push(service(200, 3, 9000, "late"));
            let mut whole_again = seed();
            let mut first = assets(&whole_again, &hosts, &services, &urls);
            whole_again.apply(std::mem::take(&mut first.commands));
            let mut second = assets(&whole_again, &hosts, &more, &urls);
            assert!(!second.rebuild);
            whole_again.apply(std::mem::take(&mut second.commands));
            let plan = assets_chunked(&world, &hosts, &more, &urls, chunk);
            assert!(!plan.rebuild);
            for commands in plan.chunks {
                let log = world.apply(commands);
                assert!(log.rejected().is_empty(), "{:?}", log.rejected());
            }
            assert_eq!(fingerprint(&world), fingerprint(&whole_again));
        }
    }
    // Asset data that went away is reported by the chunked plan too.
    let mut world = World::new();
    sync_assets(&mut world, &hosts, &services);
    hosts.remove(2);
    assert!(assets_chunked(&world, &hosts, &services, &[], 3).rebuild);
}

fn stored_finding(title: &str, assets: Vec<Asset>) -> StoredFinding {
    let mut draft = FindingDraft::titled(title);
    draft.assets = assets;
    draft.severity = Severity::High;
    StoredFinding {
        id: FindingId::generate().unwrap(),
        seq: 3,
        draft,
        evidence: Vec::new(),
        created_at: at(10),
        updated_at: at(10),
        version: 1,
    }
}

fn place_of(f: &StoredFinding, rows: Vec<i64>) -> FindingPlace {
    FindingPlace {
        id: f.id,
        seq: f.seq,
        title: f.draft.title.clone(),
        severity: f.draft.severity,
        host: f.draft.assets.first().map(|a| a.host.clone()),
        history: rows.first().copied().map(HistoryId),
        evidence: rows.iter().skip(1).copied().map(HistoryId).collect(),
    }
}

fn found_on(world: &World, id: FindingId) -> Vec<String> {
    let entity = world.lookup(&EntityKey::Finding(id)).expect("finding");
    let mut out: Vec<String> = world
        .neighbors(entity, &RelKind::FoundOn, Dir::Out)
        .iter()
        .map(|e| world.durable_key(*e).unwrap().to_string())
        .collect();
    out.sort();
    out
}

#[test]
fn a_finding_is_found_on_its_assets_and_the_endpoints_of_its_rows() {
    let mut world = World::new();
    let mut with_port = Asset::host("shop.example");
    with_port.port = Some(8443);
    let f = stored_finding("SQL injection", vec![Asset::host("192.0.2.10"), with_port]);
    let place = place_of(&f, vec![12, 15]);
    let rows = [
        row_place("shop.example", 443, b"GET /search?q=1 HTTP/1.1\r\n\r\n").unwrap(),
        row_place("shop.example", 443, b"POST /login HTTP/1.1\r\n\r\n").unwrap(),
    ];
    let commands = finding(&world, &f, Some(&place), &rows);
    let log = world.apply(commands);
    assert!(log.rejected().is_empty(), "{:?}", log.rejected());

    let entity = world.lookup(&EntityKey::Finding(f.id)).unwrap();
    let data = world.get::<comp::Finding>(entity).unwrap();
    assert_eq!((data.seq, data.title.as_str()), (3, "SQL injection"));
    assert_eq!(data.hosts, vec!["192.0.2.10", "shop.example"]);
    assert_eq!(
        found_on(&world, f.id),
        vec![
            "endpoint:name:shop.example/tcp/443/GET /search",
            "endpoint:name:shop.example/tcp/443/POST /login",
            "host:ip:192.0.2.10",
            "port:name:shop.example/tcp/8443",
        ]
    );

    // Updated: one asset and one row fewer. The stale relations go.
    let mut updated = f.clone();
    updated.draft.assets.truncate(1);
    let place = place_of(&updated, vec![12]);
    let commands = finding(&world, &updated, Some(&place), &rows[..1]);
    world.apply(commands);
    assert_eq!(
        found_on(&world, f.id),
        vec![
            "endpoint:name:shop.example/tcp/443/GET /search",
            "host:ip:192.0.2.10",
        ]
    );

    // A false positive sits nowhere (`owners` leaves it out): no place.
    let commands = finding(&world, &updated, None, &[]);
    world.apply(commands);
    assert!(found_on(&world, f.id).is_empty());

    // Deleted.
    let commands = finding_removed(&world, f.id);
    world.apply(commands);
    assert!(world.lookup(&EntityKey::Finding(f.id)).is_none());
    assert_eq!(world.iter::<comp::Finding>().count(), 0);
}

fn cred(key: &str, label: &str, hosts: &[&str]) -> CredRef {
    CredRef {
        key: key.to_owned(),
        label: label.to_owned(),
        hosts: hosts.iter().map(|h| (*h).to_owned()).collect(),
        detail: "password · CORP\\alice".to_owned(),
    }
}

#[test]
fn credentials_become_entities_that_authenticate_to_their_hosts() {
    let mut world = World::new();
    let hosts = [host(
        1,
        &["192.0.2.10"],
        vec![name("dc.corp.example", true)],
    )];
    sync_assets(&mut world, &hosts, &[]);
    let creds = [
        cred("c1", "alice@CORP", &["dc.corp.example", "*.corp.example"]),
        cred("c2", "svc", &["192.0.2.99"]),
    ];
    let commands = credentials(&world, &creds);
    world.apply(commands);
    assert!(credentials_mirrored(&world, &creds));

    let c1 = world.lookup(&EntityKey::credential("c1").unwrap()).unwrap();
    let data = world.get::<comp::Credential>(c1).unwrap();
    assert_eq!(
        (
            data.label.as_str(),
            data.kind.as_str(),
            data.user.as_deref()
        ),
        ("alice@CORP", "password", Some("CORP\\alice"))
    );
    // The validated name is the scanned host; the pattern names no host.
    assert_eq!(
        world.neighbors(c1, &RelKind::AuthenticatesTo, Dir::Out),
        &[host_by(&world, "192.0.2.10").unwrap()]
    );

    // The list changed: c1 lost its hint, c2 is gone.
    let creds = [cred("c1", "alice@CORP", &[])];
    let commands = credentials(&world, &creds);
    world.apply(commands);
    assert!(credentials_mirrored(&world, &creds));
    assert!(world
        .neighbors(c1, &RelKind::AuthenticatesTo, Dir::Out)
        .is_empty());
    assert!(world
        .lookup(&EntityKey::credential("c2").unwrap())
        .is_none());
    // A list in another order is not this list.
    assert!(!credentials_mirrored(&world, &[cred("zz", "other", &[])]));
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(256))]

    /// Hostile traffic never panics a feed function or the apply, and never
    /// makes more than one host and one port.
    #[test]
    fn hostile_exchanges_never_panic(
        host in "[ -~]{0,40}",
        port in proptest::prelude::any::<u16>(),
        request in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..600),
        prefix in proptest::sample::select(vec![
            "", "GET ", "POST /a?b=1&c HTTP/1.1\r\nCookie: a=1; =2;;\r\nContent-Type: application/json\r\n\r\n",
            "PUT /%%361/../x HTTP/1.1\r\nContent-Type: application/x-www-form-urlencoded\r\n\r\n",
            "GET /\\..\\x?%=%zz HTTP/1.1\r\nContent-Type: multipart/form-data; boundary=x\r\n\r\n--x\r\n",
        ]),
    ) {
        let mut bytes = prefix.as_bytes().to_vec();
        bytes.extend_from_slice(&request);
        let mut world = World::new();
        for target in [host.as_str(), "h.test"] {
            let x = Exchange {
                host: target.to_owned(),
                port,
                source: "proxy".to_owned(),
                at_ms: 1,
                request: bytes.clone(),
            };
            world.apply(exchange(x));
            let _ = row_place(target, port, &bytes);
        }
        proptest::prop_assert!(world.iter::<comp::Host>().count() <= 2);
        proptest::prop_assert!(world.iter::<comp::Port>().count() <= 2);
        let _ = fingerprint(&world);
    }
}

/// UX review 10: an asset row's provenance names what reported it, the
/// way the row's own `source` does (`ffuf import`), else `nmap`; never
/// the bare `scan`. A host takes the sources of its services.
#[test]
fn asset_provenance_names_the_import_that_reported_it() {
    let hosts = [
        host(1, &["192.0.2.10"], vec![name("shop.example", true)]),
        host(2, &["192.0.2.11"], Vec::new()),
    ];
    let mut ffuf = service(2, 2, 8080, "http");
    ffuf.source = Some("ffuf import".to_owned());
    let services = [service(1, 1, 443, "https"), ffuf];
    let mut world = World::new();
    sync_assets(&mut world, &hosts, &services);
    let sources = |id: EntityId| -> Vec<String> {
        world
            .get::<comp::Provenance>(id)
            .unwrap()
            .sources
            .iter()
            .map(|s| s.source.clone())
            .collect()
    };
    let nmap_host = host_by(&world, "192.0.2.10").unwrap();
    let ffuf_host = host_by(&world, "192.0.2.11").unwrap();
    assert_eq!(sources(nmap_host), ["nmap"]);
    assert_eq!(sources(ffuf_host), ["ffuf import"]);
    let port_of = |host: EntityId| {
        world
            .neighbors(host, &RelKind::Contains, Dir::Out)
            .first()
            .copied()
            .unwrap()
    };
    assert_eq!(sources(port_of(nmap_host)), ["nmap"]);
    assert_eq!(sources(port_of(ffuf_host)), ["ffuf import"]);
    assert!(is_asset_source("nmap") && is_asset_source("ffuf import"));
    assert!(!is_asset_source("proxy") && !is_asset_source("recast"));
}

/// QA-EG2-4: a port a scan reported closed is not an open port — the
/// host's pivot Enrich rows and the Graph view's port group never list it
/// (the Map hides closed ports, user decision 2026-11-20). A port with no
/// reported state still shows.
#[test]
fn a_closed_port_is_not_listed_as_open() {
    let hosts = [host(1, &["192.0.2.10"], vec![name("shop.example", true)])];
    let mut closed = service(1, 1, 22, "ssh");
    closed.state = "closed".to_owned();
    let mut filtered = service(2, 1, 81, "http");
    filtered.state = "filtered".to_owned();
    let services = [service(3, 1, 443, "https"), closed, filtered];
    let mut world = World::new();
    sync_assets(&mut world, &hosts, &services);
    let id = host_by(&world, "192.0.2.10").unwrap();
    let ports = comp::host::scanned_ports(&world, id);
    assert_eq!(
        ports.iter().map(|p| p.port).collect::<Vec<_>>(),
        [81, 443],
        "{ports:?}"
    );
}

/// QA-EG5-1: an endpoint's key below its host is the same before and after
/// a scan merges the traffic host into the scanned one (its durable key's
/// root changes from the name to the address).
#[test]
fn a_childs_key_below_its_host_survives_a_host_merge() {
    let hosts = [host(1, &["192.0.2.10"], vec![name("shop.example", true)])];
    let services = [service(1, 1, 443, "https")];
    let request = "GET /cart?item=1 HTTP/1.1\r\nHost: shop.example\r\n\r\n";
    let mut world = World::new();
    world.apply(exchange(traffic("shop.example", 443, 7_000, request)));
    let endpoint_key = |w: &World| {
        let (id, _) = w
            .iter::<comp::Endpoint>()
            .find(|(_, e)| e.path.as_str() == "/cart")
            .unwrap();
        w.durable_key(id).unwrap()
    };
    let before = endpoint_key(&world);
    sync_assets(&mut world, &hosts, &services);
    let after = endpoint_key(&world);
    assert_ne!(before, after, "the merge re-keys the endpoint");
    assert_ne!(before.root_host(), after.root_host());
    assert_eq!(before.below_host(), after.below_host());
    assert_eq!(
        after.below_host().map(|(_, t)| t),
        Some("/tcp/443/GET /cart".to_owned())
    );
}

/// The QA review note: `param:<name>` reads the world's by-name index, which
/// follows the keys (a merge re-points them, a despawn drops them).
#[test]
fn the_param_name_index_follows_the_keys() {
    let mut world = World::new();
    world.apply(exchange(traffic(
        "shop.example",
        443,
        1,
        "GET /a?id=1 HTTP/1.1\r\nHost: shop.example\r\nCookie: id=x\r\n\r\n",
    )));
    world.apply(exchange(traffic(
        "shop.example",
        443,
        2,
        "GET /b?id=2&other=3 HTTP/1.1\r\nHost: shop.example\r\n\r\n",
    )));
    let named = |w: &World, cookie: bool, n: &str| w.key_index().params_named(cookie, n).len();
    assert_eq!(named(&world, false, "id"), 2, "two endpoints");
    assert_eq!(named(&world, true, "id"), 1, "the cookie apart");
    assert_eq!(named(&world, false, "other"), 1);
    assert_eq!(named(&world, false, "missing"), 0);
    // A scan merge re-points every key: the index still finds them.
    let hosts = [host(1, &["192.0.2.10"], vec![name("shop.example", true)])];
    sync_assets(&mut world, &hosts, &[service(1, 1, 443, "https")]);
    let ids = world.key_index().params_named(false, "id");
    assert_eq!(ids.len(), 2);
    assert!(ids.iter().all(|id| world.get::<comp::Param>(*id).is_some()));
}

/// Playtest F4: a host a job filed (no scan imported it, no service says
/// what reported it) reads `job`, never `nmap`; an imported one keeps `nmap`.
#[test]
fn a_host_a_job_filed_reads_job_not_nmap() {
    let mut scanned = host(1, &["192.0.2.10"], Vec::new());
    scanned.last_import = Some(crate::assets::ImportId(1));
    let filed = host(2, &[], vec![name("www.acme.test", true)]);
    let mut world = World::new();
    sync_assets(&mut world, &[scanned, filed], &[]);
    let sources = |id: EntityId| -> Vec<String> {
        world
            .get::<comp::Provenance>(id)
            .unwrap()
            .sources
            .iter()
            .map(|s| s.source.clone())
            .collect()
    };
    assert_eq!(sources(host_by(&world, "192.0.2.10").unwrap()), ["nmap"]);
    assert_eq!(sources(host_by(&world, "www.acme.test").unwrap()), ["job"]);
    assert!(is_asset_source("job"));
}

// ---- browser observations (BX6) -------------------------------------------

fn observed(values: bool) -> Vec<crate::bridge::observations::OriginObs> {
    use crate::bridge::capture::{CookieObs, How, StorageObs};
    use crate::bridge::observations::{EndpointObs, OriginObs};
    let sha = "ab".repeat(32);
    vec![OriginObs {
        origin: "https://shop.example".to_owned(),
        captured_ms: 7_000,
        page: Some("/".to_owned()),
        values,
        cookies: vec![CookieObs {
            name: "sid".to_owned(),
            size: 6,
            sha256: sha.clone(),
            http_only: true,
            secure: true,
            value: values.then(|| "s3cr3t".to_owned()),
        }],
        local: vec![StorageObs {
            key: "token".to_owned(),
            size: 9,
            sha256: sha.clone(),
            jwt: true,
            value_omitted: false,
            value: values.then(|| "eyJ.x.y".to_owned()),
        }],
        session: Vec::new(),
        endpoints: vec![
            EndpointObs {
                path: "/api/orders".to_owned(),
                how: How::Fetch,
            },
            EndpointObs {
                path: "/".to_owned(),
                how: How::Page,
            },
        ],
    }]
}

/// G4: a captured cookie is the traffic cookie's node (same key), stamped
/// `browser` with its capture data; the storage sits on the port; each
/// endpoint is discovered by `browser`. A second sync changes nothing.
#[test]
fn browser_observations_land_on_the_traffic_keys() {
    let mut world = World::new();
    // Traffic first: the same cookie under the port's root endpoint.
    world.apply(exchange(Exchange {
        host: "shop.example".to_owned(),
        port: 443,
        source: "proxy".to_owned(),
        at_ms: 1_000,
        request: b"GET /cart HTTP/1.1\r\nHost: shop.example\r\nCookie: sid=1\r\n\r\n".to_vec(),
    }));
    let cookies_before: Vec<_> = world.iter::<comp::Param>().map(|(id, _)| id).collect();
    world.apply(browser(&observed(false)));
    let cookies: Vec<(EntityId, &comp::Param)> = world
        .iter::<comp::Param>()
        .filter(|(_, p)| p.location == ParamLocation::Cookie)
        .collect();
    assert_eq!(
        cookies.len(),
        1,
        "one node for traffic's and the browser's sid"
    );
    let (sid, _) = cookies[0];
    assert!(cookies_before.contains(&sid));
    let bc = world
        .get::<comp::BrowserCookie>(sid)
        .expect("browser cookie");
    assert!(bc.http_only && bc.secure);
    assert_eq!(
        (bc.size, bc.value.as_deref()),
        (6, None),
        "no value by default"
    );
    let sources: Vec<&str> = world
        .get::<comp::Provenance>(sid)
        .unwrap()
        .sources
        .iter()
        .map(|s| s.source.as_str())
        .collect();
    assert_eq!(sources, ["proxy", BROWSER]);
    assert_eq!(
        world.get::<comp::Seen>(sid).unwrap().count,
        1,
        "no Seen from the browser"
    );

    let (port, storage) = world.iter::<comp::ClientStorage>().next().expect("storage");
    assert_eq!(world.get::<comp::Port>(port).unwrap().number, 443);
    assert_eq!(storage.local[0].key, "token");
    assert!(storage.local[0].jwt);
    assert_eq!(storage.local[0].value, None);

    let found: Vec<(String, String)> = world
        .iter::<comp::Discovered>()
        .map(|(id, d)| {
            (
                world
                    .get::<comp::Endpoint>(id)
                    .unwrap()
                    .path
                    .as_str()
                    .to_owned(),
                d.source.clone(),
            )
        })
        .collect();
    assert!(found.contains(&("/api/orders".to_owned(), BROWSER.to_owned())));

    let once = fingerprint(&world);
    world.apply(browser(&observed(false)));
    assert_eq!(fingerprint(&world), once, "a re-sync is idempotent");
}

/// With values, the world keeps them (cut) for the masked card rows.
#[test]
fn browser_values_reach_the_world_only_when_captured() {
    let mut world = World::new();
    world.apply(browser(&observed(true)));
    let (_, bc) = world.iter::<comp::BrowserCookie>().next().unwrap();
    assert_eq!(bc.value.as_deref(), Some("s3cr3t"));
    let (_, st) = world.iter::<comp::ClientStorage>().next().unwrap();
    assert_eq!(st.local[0].value.as_deref(), Some("eyJ.x.y"));
    // A hostile origin in the store makes nothing.
    let mut bad = observed(true);
    bad[0].origin = "javascript:alert(1)".to_owned();
    let mut w = World::new();
    w.apply(browser(&bad));
    assert_eq!(w.iter::<comp::Port>().count(), 0);
}
