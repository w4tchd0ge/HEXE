//! `Tech`: header parsing (hostile values included), the scan mirror, the
//! union merge and the cap.

use std::num::NonZeroU16;

use super::*;
use crate::assets::Proto;
use crate::graph::world::systems::Scheduler;
use crate::graph::world::{EntityKey, HostKey, PivotRegistry};

fn head(headers: &[&str]) -> Vec<u8> {
    let mut out = b"HTTP/1.1 200 OK\r\n".to_vec();
    for header in headers {
        out.extend_from_slice(header.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b"\r\n<html>Server: body/9.9</html>");
    out
}

/// `name[/version]@evidence` of each item.
fn spell(items: &[TechItem]) -> Vec<String> {
    items
        .iter()
        .map(|i| {
            let source = match i.evidence {
                Evidence::Scan => "scan",
                Evidence::ServerHeader => "server",
                Evidence::PoweredByHeader => "powered",
            };
            match &i.version {
                Some(v) => format!("{}/{v}@{source}", i.name),
                None => format!("{}@{source}", i.name),
            }
        })
        .collect()
}

fn sniff(headers: &[&str]) -> Vec<String> {
    spell(&sniff_headers(&head(headers)))
}

#[test]
fn server_and_powered_by_headers_are_read() {
    assert_eq!(
        sniff(&["Content-Type: text/html", "Server: nginx/1.24.0"]),
        ["nginx/1.24.0@server"]
    );
    // Several products, a comment, no version, odd spacing and case.
    assert_eq!(
        sniff(&["sErVeR:   Apache/2.4.57 (Debian; x86_64) OpenSSL/3.0.11  mod_wsgi"]),
        [
            "Apache/2.4.57@server",
            "OpenSSL/3.0.11@server",
            "mod_wsgi@server"
        ]
    );
    assert_eq!(
        sniff(&["X-Powered-By: PHP/8.2.7, ASP.NET", "X-POWERED-BY: Express"]),
        ["PHP/8.2.7@powered", "ASP.NET@powered", "Express@powered"]
    );
    // The version is everything after the first `/`.
    assert_eq!(sniff(&["Server: a/b/c"]), ["a/b/c@server"]);
    assert_eq!(sniff_headers(&head(&["Server: a/b/c"]))[0].name, "a");
    // Nothing to read.
    assert!(sniff(&["Content-Type: text/html", "X-Server: no/1"]).is_empty());
    assert!(sniff(&["Server:", "Server:   ", "Server: /1.0", "Server: ()"]).is_empty());
    assert!(sniff_headers(b"").is_empty());
    assert!(sniff_headers(b"HTTP/1.1 200 OK").is_empty());
    assert!(sniff_headers(b"\r\n\r\n").is_empty());
    // The body is never read, and a head without CRLF works.
    assert_eq!(
        spell(&sniff_headers(b"HTTP/1.0 200 OK\nServer: lighttpd/1.4\n\nServer: x/1")),
        ["lighttpd/1.4@server"]
    );
}

#[test]
fn hostile_header_values_are_bounded_and_cleaned() {
    // Control, bidi and zero-width characters are kept raw (QA-EG5-3):
    // display escaping is the reader's job, so an ESC must reach it.
    let items = sniff_headers(&head(&["Server: ng\x1b[31minx\x07/1.\x00 0\u{7f}"]));
    assert_eq!(
        spell(&items),
        ["ng\x1b[31minx\x07/1.\x00@server", "0\u{7f}@server"]
    );
    let items = sniff_headers(&head(&["Server: nginx/1.24.0\x1b[2J\u{202e}evil"]));
    assert_eq!(items[0].name, "nginx");
    assert_eq!(items[0].version.as_deref(), Some("1.24.0\x1b[2J\u{202e}evil"));
    // A cut never splits a character, also next to control bytes.
    let long = format!("Server: a/\x1b{}", "\u{202e}".repeat(100));
    let items = sniff_headers(&head(&[&long]));
    let version = items[0].version.as_deref().unwrap_or_default();
    assert!(version.len() <= MAX_TEXT && version.starts_with('\x1b'));

    // A 10 KiB value: only its start is looked at, and a name is cut at
    // 128 bytes on a character boundary.
    let long = format!("Server: {}/1", "é".repeat(5 * 1024));
    let items = sniff_headers(&head(&[&long]));
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].name, "é".repeat(64));
    assert_eq!(items[0].name.len(), MAX_TEXT);
    assert_eq!(items[0].version, None);
    let long_version = format!("Server: a/{}", "9".repeat(10 * 1024));
    let items = sniff_headers(&head(&[&long_version]));
    assert_eq!(items[0].version.as_ref().map(String::len), Some(MAX_TEXT));

    // 1,000 products in one header: a bounded number is read, and a port
    // keeps eight.
    let many: Vec<String> = (0..1000).map(|i| format!("p{i:04}/{i}")).collect();
    let items = sniff_headers(&head(&[&format!("Server: {}", many.join(" "))]));
    assert!(items.len() <= 16, "{}", items.len());
    assert_eq!(Tech::new(items).items.len(), MAX_ITEMS);
    // 1,000 header lines: a bounded number is looked at.
    let lines: Vec<String> = (0..1000).map(|i| format!("Server: q{i:04}")).collect();
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    assert!(sniff_headers(&head(&refs)).len() <= 16 * 128);
    assert_eq!(Tech::new(sniff_headers(&head(&refs))).items.len(), MAX_ITEMS);

    // Not UTF-8: stored with replacement characters, never a panic.
    let mut raw = b"HTTP/1.1 200 OK\r\nServer: caf\xe9/\xff\xfe1\r\nX-Powered-By: \xc3\r\n\r\n".to_vec();
    let items = sniff_headers(&raw);
    assert_eq!(spell(&items), ["caf\u{fffd}/\u{fffd}\u{fffd}1@server", "\u{fffd}@powered"]);
    // Unbalanced and nested comments, lone separators, a missing colon.
    raw = head(&["Server: a (b (c) d/1) e/2 ) (f/3", "Server", ": x/1", "Server: ,;,"]);
    assert_eq!(spell(&sniff_headers(&raw)), ["a@server", "e/2@server"]);
    // Every byte value, in every position of a short value.
    for byte in 0..=255u8 {
        let mut raw = b"HTTP/1.1 200 OK\r\nServer: ab".to_vec();
        raw.extend_from_slice(&[byte, b'/', byte, b'c', byte]);
        raw.extend_from_slice(b"\r\n\r\n");
        for item in sniff_headers(&raw) {
            assert!(!item.name.is_empty() && item.name.len() <= MAX_TEXT);
            assert!(item.version.as_ref().map_or(0, String::len) <= MAX_TEXT);
        }
    }
}

#[test]
fn merge_is_a_union_by_name_and_version_with_a_cap() {
    let item = |name: &str, version: Option<&str>, evidence| TechItem {
        name: name.to_owned(),
        version: version.map(str::to_owned),
        evidence,
    };
    let mut tech = Tech::new(vec![
        item("nginx", Some("1.24.0"), Evidence::ServerHeader),
        item("PHP", None, Evidence::PoweredByHeader),
    ]);
    tech.merge(Tech::new(vec![
        // The same product and version from the scan: one item, and the
        // scan (the stronger source) is what it says.
        item("nginx", Some("1.24.0"), Evidence::Scan),
        // Another version of it is another item.
        item("nginx", Some("1.25.1"), Evidence::ServerHeader),
        item("PHP", None, Evidence::PoweredByHeader),
    ]));
    assert_eq!(
        spell(&tech.items),
        ["PHP@powered", "nginx/1.24.0@scan", "nginx/1.25.1@server"]
    );
    // Merging what is already there changes nothing (a silent `set`).
    let before = tech.clone();
    tech.merge(before.clone());
    assert_eq!(tech, before);

    // The cap keeps the smallest items, so the order of arrival does not
    // matter.
    let all: Vec<TechItem> = (0..20)
        .map(|i| item(&format!("p{i:02}"), None, Evidence::ServerHeader))
        .collect();
    let mut forward = Tech::default();
    for i in &all {
        forward.merge(Tech::new(vec![i.clone()]));
    }
    let mut backward = Tech::default();
    for i in all.iter().rev() {
        backward.merge(Tech::new(vec![i.clone()]));
    }
    assert_eq!(forward, backward);
    assert_eq!(forward.items.len(), MAX_ITEMS);
    assert_eq!(forward.items[0].name, "p00");
    assert_eq!(forward.items[7].name, "p07");
}

struct Rig {
    world: World,
    scheduler: Scheduler,
}

impl Rig {
    fn new() -> Self {
        Self {
            world: World::new(),
            scheduler: Scheduler::builtin(),
        }
    }

    fn traffic(&mut self, host: &str, port: u16, response_head: &[u8]) {
        let commands = self.scheduler.ingest(&Ingest {
            host,
            port,
            source: "proxy",
            at_ms: 1,
            request: b"GET / HTTP/1.1\r\n\r\n",
            response_head,
        });
        let settled = self.scheduler.apply(&mut self.world, commands);
        assert!(settled.report.failures.is_empty());
        assert!(settled.log.rejected().is_empty());
    }

    fn port(&self, host: &str, port: u16) -> EntityId {
        let host = self
            .world
            .lookup(&EntityKey::Host(HostKey::parse(host).unwrap()))
            .unwrap();
        self.world
            .lookup(&EntityKey::port(host, Proto::Tcp, port).unwrap())
            .unwrap()
    }

    fn tech(&self, host: &str, port: u16) -> Vec<String> {
        self.world
            .get::<Tech>(self.port(host, port))
            .map(|t| spell(&t.items))
            .unwrap_or_default()
    }
}

#[test]
fn traffic_sets_tech_on_the_port_and_a_scan_s_service_is_mirrored() {
    let mut rig = Rig::new();
    rig.traffic("shop.example", 443, &head(&["Server: nginx/1.24.0"]));
    rig.traffic("shop.example", 443, &head(&["X-Powered-By: PHP/8.2.7"]));
    rig.traffic("shop.example", 8080, &head(&["Server: Jetty"]));
    rig.traffic("shop.example", 80, &head(&["Content-Type: text/plain"]));
    rig.traffic("shop.example", 80, b"");
    assert_eq!(
        rig.tech("shop.example", 443),
        ["PHP/8.2.7@powered", "nginx/1.24.0@server"]
    );
    assert_eq!(rig.tech("shop.example", 8080), ["Jetty@server"]);
    // Only ports carry it: not the host, not an endpoint.
    assert_eq!(rig.world.iter::<Tech>().count(), 2);
    assert!(rig.world.get::<Tech>(rig.port("shop.example", 80)).is_none());
    // The same header again is silent: nothing changes but `Seen`.
    let before = rig.world.get::<Tech>(rig.port("shop.example", 443)).cloned();
    rig.traffic("shop.example", 443, &head(&["Server: nginx/1.24.0"]));
    assert_eq!(rig.world.get::<Tech>(rig.port("shop.example", 443)).cloned(), before);

    // A scan reports the service: the system mirrors product and version.
    let port = rig.port("shop.example", 443);
    let ssh = {
        let mut c = Commands::new();
        c.set(
            port,
            Service {
                name: Some("https".to_owned()),
                product: Some("nginx".to_owned()),
                version: Some("1.24.0".to_owned()),
                ..Service::default()
            },
        );
        let host = rig
            .world
            .lookup(&EntityKey::Host(HostKey::parse("shop.example").unwrap()))
            .unwrap();
        let ssh = c.port(host, Proto::Tcp, NonZeroU16::new(22).unwrap());
        c.set(
            ssh,
            Service {
                name: Some("ssh".to_owned()),
                product: Some("OpenSSH\x1b[2J".to_owned()),
                version: None,
                ..Service::default()
            },
        );
        // A service without a product names no technology.
        let dns = c.port(host, Proto::Udp, NonZeroU16::new(53).unwrap());
        c.set(
            dns,
            Service {
                name: Some("domain".to_owned()),
                ..Service::default()
            },
        );
        let settled = rig.scheduler.apply(&mut rig.world, c);
        assert_eq!(settled.report.rounds, 1, "nobody listens to `Tech`");
        settled.log.entity(ssh).unwrap()
    };
    assert_eq!(
        rig.tech("shop.example", 443),
        ["PHP/8.2.7@powered", "nginx/1.24.0@scan"]
    );
    assert_eq!(
        spell(&rig.world.get::<Tech>(ssh).unwrap().items),
        ["OpenSSH\x1b[2J@scan"]
    );
    assert_eq!(rig.world.iter::<Tech>().count(), 3);

    // Its pivot provider offers the port's traffic.
    let pivots: &PivotRegistry = rig.scheduler.registry().pivots();
    let rows = rig.world.pivots(pivots, port);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].label, "→ requests to this port");
    let PivotAction::FilterHistory(filter) = &rows[0].action else {
        panic!("{rows:?}");
    };
    assert_eq!(filter.host.as_deref(), Some("shop.example"));
    assert_eq!(filter.port, Some(443));
    // An entity without `Tech` gets none.
    let host = rig
        .world
        .lookup(&EntityKey::Host(HostKey::parse("shop.example").unwrap()))
        .unwrap();
    assert!(rig.world.pivots(pivots, host).is_empty());
}

#[test]
fn a_port_keeps_at_most_eight_items_whatever_arrives() {
    let mut rig = Rig::new();
    for i in 0..40 {
        rig.traffic(
            "shop.example",
            443,
            &head(&[&format!("Server: srv{i:02}/1 extra{i:02}")]),
        );
    }
    let tech = rig.tech("shop.example", 443);
    assert_eq!(tech.len(), MAX_ITEMS);
    assert_eq!(tech[0], "extra00@server");
    // An unusable target makes nothing.
    rig.traffic("not a host", 443, &head(&["Server: nginx"]));
    rig.traffic("shop.example", 0, &head(&["Server: nginx"]));
    assert_eq!(rig.world.iter::<Tech>().count(), 1);
}
