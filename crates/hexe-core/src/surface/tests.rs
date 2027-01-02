//! Surface tree tests: the join, severity placement, the status bar
//! allocation, the `Req` text and hostile inputs.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::net::IpAddr;
use std::time::{Duration, Instant, UNIX_EPOCH};

use super::*;
use crate::assets::{Hostname, HostnameSource, ImportId};

fn at(s: u64) -> std::time::SystemTime {
    UNIX_EPOCH + Duration::from_secs(s)
}

fn host(id: i64, ip: &str, names: &[(&str, HostnameSource, bool)]) -> Host {
    Host {
        id: HostId(id),
        addresses: ip.parse::<IpAddr>().ok().into_iter().collect(),
        mac: None,
        hostnames: names
            .iter()
            .map(|(n, s, v)| Hostname {
                name: (*n).to_owned(),
                source: *s,
                validated: *v,
            })
            .collect(),
        os: None,
        os_accuracy: None,
        os_cpe: Vec::new(),
        state: "up".to_owned(),
        scripts: Vec::new(),
        first_seen: at(0),
        last_seen: at(60),
        last_import: Some(ImportId(1)),
        notes: String::new(),
    }
}

fn service(id: i64, host: i64, port: u16, state: &str, name: &str) -> Service {
    Service {
        source: None,
        id: ServiceId(id),
        host_id: HostId(host),
        proto: Proto::Tcp,
        port,
        state: state.to_owned(),
        name: Some(name.to_owned()),
        product: None,
        version: None,
        extrainfo: None,
        ostype: None,
        tunnel: None,
        cpe: Vec::new(),
        scripts: Vec::new(),
        first_seen: at(0),
        last_seen: at(60),
        last_import: Some(ImportId(1)),
        seen_in_last_import: true,
    }
}

fn origin(s: Scheme, h: &str, p: u16) -> Origin {
    Origin::new(s, h, p)
}

/// Mock 9's hosts: a scanned web host joined with its traffic by a
/// validated name, a scanned SMB host, and a traffic-only CDN.
fn mock() -> SurfaceTree {
    let hosts = vec![
        host(
            1,
            "192.0.2.10",
            &[("shop.acme.test", HostnameSource::Cert, true)],
        ),
        host(
            2,
            "192.0.2.20",
            &[("fs01.corp.acme.test", HostnameSource::Scan, true)],
        ),
    ];
    let services = vec![
        service(1, 1, 22, "open", "ssh"),
        service(2, 1, 80, "open", "http"),
        service(3, 1, 443, "open", "https"),
        service(4, 1, 8080, "open", "http"),
        service(5, 2, 445, "open", "microsoft-ds"),
        service(6, 2, 139, "closed", "netbios-ssn"),
        service(7, 2, 3389, "filtered", "ms-wbt-server"),
    ];
    let origins = [
        origin(Scheme::Https, "cdn.acme.test", 443),
        origin(Scheme::Https, "shop.acme.test", 443),
    ];
    SurfaceTree::join(origins.iter(), &hosts, &services)
}

#[test]
fn traffic_joins_asset_hosts_by_validated_name_and_stays_alone_otherwise() {
    let t = mock();
    let labels: Vec<&str> = t.hosts.iter().map(|h| h.label.as_str()).collect();
    assert_eq!(
        labels,
        ["shop.acme.test", "fs01.corp.acme.test", "cdn.acme.test"]
    );
    let shop = &t.hosts[0];
    assert_eq!(shop.addresses, ["192.0.2.10"]);
    assert_eq!(shop.traffic, ["shop.acme.test"]);
    let ports: Vec<u16> = shop.services.iter().map(|s| s.port).collect();
    assert_eq!(ports, [22, 80, 443, 8080]);
    let https = shop.service(443).unwrap();
    assert!(https.http && !https.synthesised());
    assert_eq!(https.origins.len(), 1);
    // 8080 was scanned but never browsed: still HTTP, no origin.
    let alt = shop.service(8080).unwrap();
    assert!(alt.http && alt.origins.is_empty());
    // Closed ports are hidden, filtered ones stay.
    let fs = &t.hosts[1];
    let ports: Vec<u16> = fs.services.iter().map(|s| s.port).collect();
    assert_eq!(ports, [445, 3389]);
    assert!(fs.service(3389).unwrap().filtered());
    // The CDN is traffic-only: one synthesised service from the scheme.
    let cdn = &t.hosts[2];
    assert!(cdn.asset.is_none());
    assert_eq!(cdn.services.len(), 1);
    assert!(cdn.services[0].synthesised());
    assert_eq!(cdn.services[0].name.as_deref(), Some("https"));
    assert_eq!(t.host_of("SHOP.acme.test"), Some(0));
    assert_eq!(t.host_of("192.0.2.10"), Some(0));
}

/// QA-2205: an IPv6 literal from traffic joins the scanned address whatever
/// its spelling (upper case, zeros written out, brackets).
#[test]
fn an_ipv6_literal_joins_its_scanned_address_in_any_spelling() {
    let hosts = vec![host(1, "2001:db8::1", &[])];
    let services = vec![service(1, 1, 443, "open", "https")];
    let o = origin(Scheme::Https, "2001:DB8:0:0::1", 443);
    let t = SurfaceTree::join([&o], &hosts, &services);
    assert_eq!(t.hosts.len(), 1, "{:?}", t.hosts);
    assert_eq!(t.hosts[0].services[0].origins.len(), 1);
    assert_eq!(t.host_of("[2001:db8::1]"), Some(0));
    assert_eq!(t.host_of("2001:db8:0::1"), Some(0));
    // An unknown name still joins nothing.
    assert_eq!(t.host_of("db8.example"), None);
}

/// QA-2207: the label is the tools' spelling: an invalid better-ranked name
/// makes the tools use the address, so the label is the address too (the
/// valid certificate name still joins its traffic).
#[test]
fn the_label_is_the_tools_spelling() {
    let hosts = vec![host(
        1,
        "192.0.2.30",
        &[
            ("bad name!", HostnameSource::User, false),
            ("shop.acme.test", HostnameSource::Cert, true),
        ],
    )];
    let o = origin(Scheme::Https, "shop.acme.test", 443);
    let t = SurfaceTree::join([&o], &hosts, &[]);
    assert_eq!(t.hosts.len(), 1);
    assert_eq!(t.hosts[0].label, "192.0.2.30");
    assert_eq!(
        Some(t.hosts[0].label.clone()),
        crate::actions::target_spelling(&hosts[0])
    );
}

#[test]
fn an_unvalidated_name_never_joins_or_labels() {
    let hosts = vec![host(
        1,
        "192.0.2.10",
        &[("evil.test", HostnameSource::Ptr, false)],
    )];
    let origins = [origin(Scheme::Http, "evil.test", 80)];
    let t = SurfaceTree::join(origins.iter(), &hosts, &[]);
    assert_eq!(t.hosts.len(), 2, "the traffic host stays its own host");
    assert_eq!(t.hosts[0].label, "192.0.2.10");
    assert_eq!(t.hosts[1].label, "evil.test");
}

#[test]
fn http_and_https_on_one_port_are_one_service() {
    let origins = [
        origin(Scheme::Http, "a.test", 8443),
        origin(Scheme::Https, "a.test", 8443),
    ];
    let t = SurfaceTree::join(origins.iter(), &[], &[]);
    assert_eq!(t.hosts.len(), 1);
    let s = &t.hosts[0].services;
    assert_eq!(s.len(), 1);
    assert_eq!(s[0].origins.len(), 2);
    assert_eq!(s[0].origins[0].scheme, Scheme::Https, "https first");
}

#[test]
fn severities_sit_on_the_owner_and_roll_up_to_every_ancestor() {
    let mut t = mock();
    t.place(&[
        FindingOwner::at(Severity::High, "shop.acme.test", 443, "/api/v1/cart?x=1"),
        FindingOwner::at(Severity::Medium, "SHOP.acme.test", 443, "/api/v1/export"),
        FindingOwner::on_host(Severity::High, "192.0.2.20"),
        // A port the host does not have: the finding sits on the host.
        FindingOwner::at(Severity::Low, "192.0.2.20", 9999, "/x"),
        // A host the tree does not have: skipped.
        FindingOwner::on_host(Severity::Critical, "nowhere.test"),
    ]);
    assert_eq!(t.placed(), 4);
    let k = |host, port: Option<u16>, path: Option<&str>| SevKey {
        host,
        port,
        path: path.map(str::to_owned),
    };
    assert_eq!(
        t.own_severity(&k(0, Some(443), Some("/api/v1/cart"))),
        Some(Severity::High)
    );
    assert_eq!(t.own_severity(&k(0, Some(443), Some("/api/v1"))), None);
    assert_eq!(
        t.severity_below(&k(0, Some(443), Some("/api/v1"))),
        Some(Severity::High)
    );
    assert_eq!(
        t.severity_below(&k(0, Some(443), Some("/api"))),
        Some(Severity::High)
    );
    assert_eq!(
        t.severity_below(&k(0, Some(443), None)),
        Some(Severity::High)
    );
    assert_eq!(t.severity_below(&k(0, None, None)), Some(Severity::High));
    assert_eq!(t.own_severity(&k(1, None, None)), Some(Severity::High));
    assert_eq!(t.severity_below(&k(2, None, None)), None);
}

#[test]
fn status_cells_follow_the_spec_examples() {
    // Mock 9: shop 16/1/5/1 of 23 → 3·1·1·1; cart 3/0/1/0 → 4·2.
    assert_eq!(status_cells([16, 1, 5, 1]), Some([0, 0, 0, 1, 2, 3]));
    assert_eq!(status_cells([3, 0, 1, 0]), Some([0, 0, 0, 0, 2, 2]));
    assert_eq!(status_cells([0, 0, 0, 1]), Some([3; 6]));
    assert_eq!(status_cells([5, 0, 0, 0]), Some([0; 6]));
    assert_eq!(status_cells([0; 4]), None);
    // Every present class keeps a cell, however small.
    assert_eq!(status_cells([1_000_000, 1, 1, 1]), Some([0, 0, 0, 1, 2, 3]));
    for a in 0..12u64 {
        for b in 0..5 {
            for c in 0..5 {
                for d in 0..5 {
                    let counts = [a, b, c, d];
                    let Some(cells) = status_cells(counts) else {
                        assert_eq!(a + b + c + d, 0);
                        continue;
                    };
                    for (class, n) in counts.iter().enumerate() {
                        let has = cells.iter().any(|x| usize::from(*x) == class);
                        assert_eq!(has, *n > 0, "{counts:?} → {cells:?}");
                    }
                    assert!(cells.windows(2).all(|w| w[0] <= w[1]), "ordered");
                }
            }
        }
    }
    assert_eq!(bar_counts([1, 2, 3, 4, 5, 6]), [9, 3, 4, 5]);
    assert_eq!(worst_class([5, 0, 1, 0]), Some(4));
    assert_eq!(worst_class([5, 0, 0, 0]), None);
    assert_eq!(worst_class([0, 0, 0, u64::MAX]), Some(5));
}

#[test]
fn req_text_fits_four_cells() {
    assert_eq!(req_text(0), "0");
    assert_eq!(req_text(999), "999");
    assert_eq!(req_text(1234), "1234");
    assert_eq!(req_text(12_345), "12k");
    assert_eq!(req_text(999_999), "999k");
    assert_eq!(req_text(1_000_000), "1.0M");
    assert_eq!(req_text(9_999_999), "9.9M");
    assert_eq!(req_text(u64::MAX), "10M+");
    for n in [0, 9, 999, 9_999, 10_000, 999_999, 1_234_567, u64::MAX] {
        assert!(req_text(n).chars().count() <= 4, "{n}");
    }
    assert_eq!(req_width(999), 3);
    assert_eq!(req_width(1_000), 4);
}

#[test]
fn discovered_urls_parse_or_are_skipped() {
    let d = DiscoveredNode::from_url("https://shop.acme.test/debug?x", Some(403), "ffuf").unwrap();
    assert_eq!(d.origin, origin(Scheme::Https, "shop.acme.test", 443));
    assert_eq!(d.path, "/debug");
    let root = DiscoveredNode::from_url("http://a.test:8080/", None, "ffuf import").unwrap();
    assert_eq!(root.path, "");
    assert!(DiscoveredNode::from_url("ftp://a.test/", None, "x").is_none());
    assert!(DiscoveredNode::from_url("http://a.test/\u{202e}x", None, "x").is_none());
    assert!(DiscoveredNode::from_url("", None, "x").is_none());
    let long = DiscoveredNode::from_url("http://a.test/", None, &"s".repeat(500)).unwrap();
    assert_eq!(long.source.chars().count(), MAX_SOURCE_CHARS);
}

/// The work [`SurfaceTree::join`] counts for `n` distinct traffic origins and
/// no asset hosts — the path a quadratic `join` regression would live on.
fn join_origins_work(n: u32) -> u64 {
    let origins: Vec<Origin> = (0..n)
        .map(|i| origin(Scheme::Https, &format!("h{i}.test"), 443))
        .collect();
    let _ = take_work();
    let _ = SurfaceTree::join(origins.iter(), &[], &[]);
    take_work()
}

/// Hostile scale: 100k traffic origins and 60k asset hosts join, and
/// `MAX_OWNERS * 2` owners place, in O(input) work and stop at the host and
/// owner caps.
///
/// # Why this counts work, not wall time (regression note)
///
/// This test used to assert `elapsed < 5s`. A wall-clock bound can never be
/// stable here: cargo runs this test concurrently with its sibling tests in
/// the same binary across every core, so on a busy box (CI runs several
/// `cargo test` processes at once) a perfectly linear `join`/`place` still
/// misses any time budget — the clock measures the machine's load, not the
/// algorithm. Instead we count the real work `join`/`place` do (host, service
/// and origin visits, name resolutions, dedup comparisons and ancestor-walk
/// steps, via the `thread_local` `WORK` meter, read with [`take_work`]) and
/// assert the count stays within a constant factor of O(input). A
/// `thread_local` means sibling tests on other cores never touch this count,
/// so the check is identical under any load.
///
/// A failure here is a **complexity regression, not a slow box**: a quadratic
/// `join` (e.g. a per-origin linear scan over the host list, work ≈
/// origins × hosts) or an uncapped `place` / ancestor walk overshoots the
/// bounds below by orders of magnitude, while the normal near-linear cost
/// passes every run regardless of load.
#[test]
fn a_hundred_thousand_hosts_join_quickly_and_are_capped() {
    let origins: Vec<Origin> = (0..100_000u32)
        .map(|i| origin(Scheme::Https, &format!("h{i}.test"), 443))
        .collect();
    let hosts: Vec<Host> = (0..60_000i64)
        .map(|i| {
            host(
                i,
                &format!("10.{}.{}.{}", (i >> 16) & 255, (i >> 8) & 255, i & 255),
                &[],
            )
        })
        .collect();
    let owners: Vec<FindingOwner> = (0..MAX_OWNERS * 2)
        .map(|i| {
            FindingOwner::at(
                Severity::Low,
                &format!("h{i}.test"),
                443,
                &format!("/{}", "a/".repeat(200)),
            )
        })
        .collect();

    // Not the real check — only a catastrophic-hang guard (see below).
    let backstop = Instant::now();
    let _ = take_work();
    let mut t = SurfaceTree::join(origins.iter(), &hosts, &[]);
    let join_work = take_work();
    t.place(&owners);
    let place_work = take_work();

    // --- Cap correctness (unchanged; structural, never timing-based). ---
    assert_eq!(t.hosts.len(), MAX_HOSTS);
    assert!(t.is_truncated());
    assert_eq!(t.placed(), MAX_OWNERS.min(40_000));

    // --- Work is linear in the input, not quadratic (load-independent). ---
    // `join` visits each host (plus its ~1 address) and each origin a small,
    // fixed number of times (one resolution, one dedup step, one service
    // insert). Measured ≈ 1.6·n. A quadratic `join` (per-origin scan over the
    // host list) would be ≈ origins × hosts ≈ 10^10, i.e. ~10^5 · n, so the
    // factor-8 bound is a wide margin that a regression cannot slip under.
    let n_join = (origins.len() + hosts.len()) as u64;
    assert!(
        join_work <= 8 * n_join,
        "join work {join_work} > 8·{n_join}"
    );

    // `place` runs at most MAX_OWNERS owners, each walking at most
    // MAX_OWNER_DEPTH ancestors — a hard constant ceiling. Dropping the owner
    // cap (every one of the 2·MAX_OWNERS owners here resolves, so work ~2×) or
    // the depth clamp (path depth ~200 here, so work ~3×) is the real `place`
    // regression and overshoots this ceiling.
    let place_ceiling = MAX_OWNERS as u64 * (MAX_OWNER_DEPTH as u64 + 16);
    assert!(
        place_work <= place_ceiling,
        "place work {place_work} > {place_ceiling}"
    );

    // Catastrophic-hang backstop ONLY — generous, in seconds, and explicitly
    // NOT the complexity guard (the work bounds above are). It just stops a
    // genuinely wedged build from tying up a loaded box; its slack makes it
    // immune to the load that broke the old 5 s bound.
    assert!(
        backstop.elapsed() < Duration::from_secs(60),
        "catastrophic hang: {:?}",
        backstop.elapsed()
    );

    // --- Scaling check: 4× the input costs ~4× the work, never ~16×. ---
    // A *count* ratio, so it is immune to machine load and to sibling tests
    // (unlike an elapsed-time ratio). Linear work quadruples; a quadratic
    // `join` (per-origin host scan) would multiply by ~16.
    let w_n = join_origins_work(10_000);
    let w_4n = join_origins_work(40_000);
    assert!(
        w_4n <= 6 * w_n,
        "join work scaled {w_n} -> {w_4n} at 4× input (ratio {:.1}); O(n) is ~4×, quadratic ~16×",
        w_4n as f64 / w_n as f64
    );
}

/// QA-2212: a validated name two scanned hosts share is marked on both, and
/// its traffic still joins the first (never a second, silent pick).
#[test]
fn a_shared_validated_name_is_marked_on_both_hosts() {
    let hosts = vec![
        host(
            1,
            "192.0.2.10",
            &[("app.acme.test", HostnameSource::Cert, true)],
        ),
        host(
            2,
            "192.0.2.11",
            &[("app.acme.test", HostnameSource::Cert, true)],
        ),
        host(
            3,
            "192.0.2.12",
            &[("solo.acme.test", HostnameSource::Cert, true)],
        ),
    ];
    let o = origin(Scheme::Https, "app.acme.test", 443);
    let t = SurfaceTree::join([&o], &hosts, &[]);
    let shared: Vec<&[String]> = t.hosts.iter().map(|h| h.shared_names.as_slice()).collect();
    assert_eq!(shared[0], ["app.acme.test".to_owned()]);
    assert_eq!(shared[1], ["app.acme.test".to_owned()]);
    assert!(shared[2].is_empty());
    assert_eq!(t.host_of("app.acme.test"), Some(0));
    assert_eq!(t.hosts[0].traffic, ["app.acme.test".to_owned()]);
}

/// QA-2228: HTTP over nmap's `ssl` tunnel reads `https` (and joins the
/// `https` origin on its port); another tunnelled service reads `ssl/…`.
#[test]
fn a_tls_tunnelled_http_service_reads_https() {
    let h = host(1, "127.0.0.1", &[]);
    let mut web = service(1, 1, 18443, "open", "http");
    web.tunnel = Some(crate::assets::Tunnel::Ssl);
    let mut imap = service(2, 1, 993, "open", "imap");
    imap.tunnel = Some(crate::assets::Tunnel::Ssl);
    let o = origin(Scheme::Https, "127.0.0.1", 18443);
    let tree = SurfaceTree::join([&o], &[h], &[web, imap]);
    let names: Vec<_> = tree.hosts[0]
        .services
        .iter()
        .map(|s| (s.port, s.name.clone().unwrap_or_default(), s.origins.len()))
        .collect();
    assert_eq!(
        names,
        [
            (993, "ssl/imap".to_owned(), 0),
            (18443, "https".to_owned(), 1)
        ]
    );
}

// ---- methods (EG5, `entity-graph.md` P2) --------------------------------------

fn names(rows: &[MethodRow]) -> Vec<&str> {
    rows.iter().map(|r| r.method.as_str()).collect()
}

#[test]
fn methods_count_apart_in_the_map_order() {
    let mut m = MethodStats::default();
    for (i, (method, status)) in [
        ("DELETE", 200),
        ("PUT", 200),
        ("GET", 200),
        ("PROPFIND", 207),
        ("GET", 404),
        ("OPTIONS", 204),
        ("ACL", 200),
        ("HEAD", 200),
        ("PATCH", 500),
        ("POST", 302),
    ]
    .into_iter()
    .enumerate()
    {
        m.count(method, Some(status), HistoryId(i as i64 + 1));
    }
    let rows = method_rows(&m, false, &[]);
    // The documented order: the standard seven, then the rest by bytes.
    assert_eq!(
        names(&rows),
        ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS", "ACL", "PROPFIND"]
    );
    let get = m.get("GET").unwrap();
    assert_eq!(get.requests, 2);
    assert_eq!(get.status_counts, [0, 1, 0, 1, 0, 0]);
    assert_eq!(get.newest, Some(HistoryId(5)));
    assert_eq!(m.get("PATCH").unwrap().status_counts, [0, 0, 0, 0, 1, 0]);
    // Case is kept: `get` is not `GET`.
    m.count("get", None, HistoryId(20));
    assert_eq!(m.get("get").unwrap().status_counts, [0, 0, 0, 0, 0, 1]);
    assert_eq!(m.get("GET").unwrap().requests, 2);
}

#[test]
fn a_hostile_method_is_bucketed_and_the_count_is_capped() {
    let mut m = MethodStats::default();
    // Not a token, too long, control characters: all `OTHER`.
    for (i, bad) in [
        "GE T",
        "A_VERY_LONG_METHOD_NAME",
        "GET\u{1b}[2J",
        "",
        "PO\u{202e}ST",
    ]
    .into_iter()
    .enumerate()
    {
        m.count(bad, Some(200), HistoryId(i as i64));
    }
    assert_eq!(m.len(), 1);
    assert_eq!(m.get("OTHER").unwrap().requests, 5);
    // Past the cap new methods count under `OTHER`.
    let mut m = MethodStats::default();
    for i in 0..40 {
        m.count(&format!("M{i:02}"), Some(200), HistoryId(i));
    }
    assert_eq!(m.len(), MAX_METHODS + 1);
    let other = m.get("OTHER").unwrap();
    assert_eq!(other.requests, 40 - MAX_METHODS as u64);
    // A standard method is always kept apart, even past the cap.
    let mut full = m.clone();
    full.count("DELETE", Some(200), HistoryId(99));
    assert_eq!(full.get("DELETE").unwrap().requests, 1);
    assert_eq!(method_rows(&full, false, &[])[0].method.as_str(), "DELETE");
    // Merging two full sets keeps the cap.
    let mut a = m.clone();
    let mut b = MethodStats::default();
    for i in 0..40 {
        b.count(&format!("X{i:02}"), Some(200), HistoryId(100 + i));
    }
    a.merge(&b);
    assert_eq!(a.len(), MAX_METHODS + 1);
    let total: u64 = a.iter().map(|c| c.requests).sum();
    assert_eq!(total, 80);
}

/// EG5: a method row carries what the Map's chips read: its 404s and its
/// static-asset rows; "all" needs at least one row, never an unseen one.
#[test]
fn method_rows_know_when_every_row_is_a_404_or_static() {
    let mut m = MethodStats::default();
    m.count_row("GET", Some(404), HistoryId(1), false);
    m.count_row("GET", Some(404), HistoryId(2), true);
    m.count_row("PUT", Some(200), HistoryId(3), true);
    m.count_row("PUT", Some(404), HistoryId(4), true);
    m.count("DELETE", None, HistoryId(5));
    let get = m.get("GET").unwrap();
    assert_eq!((get.not_found, get.static_rows), (2, 1));
    let mut b = MethodStats::default();
    b.count_row("GET", Some(200), HistoryId(6), false);
    let mut merged = m.clone();
    merged.merge(&b);
    assert_eq!(merged.get("GET").unwrap().not_found, 2);
    let rows = method_rows(&m, true, &[]);
    let by = |n: &str| rows.iter().find(|r| r.method.as_str() == n).unwrap();
    assert!(by("GET").all_not_found() && !by("GET").all_static());
    assert!(by("PUT").all_static() && !by("PUT").all_not_found());
    assert!(!by("DELETE").all_not_found() && !by("DELETE").all_static());
    // The merged GET has a 200: no longer all 404.
    let rows = method_rows(&merged, false, &[]);
    assert!(!rows[0].all_not_found());
    // An unseen row has no rows for a chip to read.
    let unseen = method_rows(&MethodStats::default(), true, &[]);
    assert!(unseen[0].unseen() && !unseen[0].all_not_found() && !unseen[0].all_static());
}

#[test]
fn a_discovered_path_adds_an_unseen_get_only_when_no_request_used_it() {
    let mut m = MethodStats::default();
    m.count("POST", Some(201), HistoryId(1));
    let rows = method_rows(&m, true, &[]);
    assert_eq!(names(&rows), ["GET", "POST"]);
    assert!(rows[0].unseen() && !rows[1].unseen());
    // GET requested: the discovered entry is that row, not a second one.
    m.count("GET", Some(200), HistoryId(2));
    let rows = method_rows(&m, true, &[]);
    assert_eq!(names(&rows), ["GET", "POST"]);
    assert!(rows.iter().all(|r| !r.unseen()));
    // Nothing requested, found by a tool: one unseen row (not expandable).
    let rows = method_rows(&MethodStats::default(), true, &[]);
    assert_eq!(names(&rows), ["GET"]);
    assert!(method_rows(&MethodStats::default(), false, &[]).is_empty());
}

#[test]
fn a_finding_that_names_its_method_sits_on_that_method() {
    let mut t = mock();
    t.place(&[
        FindingOwner::at(Severity::Medium, "shop.acme.test", 443, "/api/v1/users/42")
            .with_method("PUT"),
        FindingOwner::at(Severity::Low, "shop.acme.test", 443, "/api/v1/users/42")
            .with_method("PUT"),
        FindingOwner::at(Severity::Info, "shop.acme.test", 443, "/api/v1/users/42"),
    ]);
    let k = SevKey {
        host: 0,
        port: Some(443),
        path: Some("/api/v1/users/42".to_owned()),
    };
    let m = |s: &str| Method::new(s.as_bytes());
    assert_eq!(t.method_severity(&k, &m("PUT")), Some(Severity::Medium));
    assert_eq!(t.method_severity(&k, &m("GET")), None);
    // The path keeps the worst of all of them.
    assert_eq!(t.own_severity(&k), Some(Severity::Medium));
}

/// A site map counts a path's own rows per method; a row clipped above its
/// path is not counted on a method.
#[test]
fn the_site_map_counts_own_rows_per_method() {
    use crate::history::{EntryTimings, HistoryOutcome, HistorySummary, ToolSource};
    use crate::sitemap::{ScopeView, SiteMap};
    let row = |id: i64, method: &str, url: &str, status: u16| HistorySummary {
        id: HistoryId(id),
        source: ToolSource::Proxy,
        exchange_id: None,
        started: at(id as u64),
        completed: None,
        timings: EntryTimings::default(),
        client_addr: None,
        scheme: Scheme::Https,
        host: "a.test".to_owned(),
        port: 443,
        method: method.to_owned(),
        url: url.to_owned(),
        http_version: None,
        status: Some(status),
        request_len: 1,
        response_len: None,
        mime: None,
        media_type: None,
        title: None,
        has_params: false,
        tls: true,
        outcome: HistoryOutcome::Completed,
        error: None,
        request_truncated: false,
        response_truncated: false,
        oversize: false,
        comment: None,
        highlight: None,
        uuid: None,
        parent_id: None,
        origin_ref: None,
        session_id: None,
        listener_port: None,
        rewritten_by: None,
        wire: Default::default(),
        tags: Vec::new(),
    };
    let view = ScopeView::new(std::sync::Arc::new(crate::scope::Scope::new()), true);
    let mut map = SiteMap::new();
    map.insert(&row(1, "GET", "/login", 200), &view);
    map.insert(&row(2, "POST", "/login?next=/", 302), &view);
    map.insert(&row(3, "POST", "/login", 401), &view);
    map.insert(&row(4, "GET", "/login/reset", 200), &view);
    let o = origin(Scheme::Https, "a.test", 443);
    let login = map.node(map.locate(&o, "/login").unwrap()).unwrap();
    let rows = method_rows(&login.stats.by_method, false, &[]);
    assert_eq!(names(&rows), ["GET", "POST"]);
    assert_eq!(rows[0].requests, Some(1), "the child's row is not its own");
    assert_eq!(rows[1].requests, Some(2));
    assert_eq!(rows[1].status_counts, [0, 0, 1, 1, 0, 0]);
    assert_eq!(rows[1].newest, Some(HistoryId(3)));
}

/// OPENAPI: a described method shows unseen until a request uses it; a
/// path only a description names has no `GET` it does not name.
#[test]
fn described_methods_are_unseen_rows() {
    let m = |s: &str| Method::new(s.as_bytes());
    let names = |rows: &[MethodRow]| -> Vec<(String, bool)> {
        rows.iter()
            .map(|r| (r.method.as_str().to_owned(), r.unseen()))
            .collect()
    };
    let rows = method_rows(&MethodStats::default(), false, &[m("PUT"), m("POST")]);
    assert_eq!(names(&rows), [("POST".into(), true), ("PUT".into(), true)]);
    let mut seen = MethodStats::default();
    seen.count("POST", Some(200), HistoryId(1));
    let rows = method_rows(&seen, true, &[m("PUT"), m("POST"), m("GET")]);
    assert_eq!(
        names(&rows),
        [
            ("GET".into(), true),
            ("POST".into(), false),
            ("PUT".into(), true)
        ]
    );
}
