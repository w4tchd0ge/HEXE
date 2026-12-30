//! Asset store tests: import, merge on re-import, duplicates, caps,
//! hostile input, XML/gnmap parity.
#![allow(clippy::unwrap_used, clippy::expect_used)] // test code: failures should be loud

use std::collections::BTreeSet;
use std::net::IpAddr;

use proptest::prelude::*;

use super::*;
use crate::tools::{parse_nmap_xml, NmapLimits};

const SCAN1_XML: &[u8] = include_bytes!("../../tests/fixtures/assets/scan1.xml");
const SCAN1_GNMAP: &[u8] = include_bytes!("../../tests/fixtures/assets/scan1.gnmap");
const SCAN2_XML: &[u8] = include_bytes!("../../tests/fixtures/assets/scan2.xml");

async fn store() -> AssetStore {
    AssetStore::open_in_memory(AssetOptions::default())
        .await
        .unwrap()
}

fn ip(s: &str) -> IpAddr {
    s.parse().unwrap()
}

fn host_by_ip<'h>(hosts: &'h [Host], addr: &str) -> &'h Host {
    hosts
        .iter()
        .find(|h| h.addresses.first() == Some(&ip(addr)))
        .unwrap_or_else(|| panic!("no host {addr}"))
}

fn service(services: &[Service], proto: Proto, port: u16) -> &Service {
    services
        .iter()
        .find(|s| s.proto == proto && s.port == port)
        .unwrap_or_else(|| panic!("no service {proto}/{port}"))
}

fn imported(o: ImportOutcome) -> ImportRecord {
    match o {
        ImportOutcome::Imported(r) => r,
        ImportOutcome::Duplicate(r) => panic!("unexpected duplicate of import {:?}", r.id),
    }
}

#[tokio::test]
async fn first_import_creates_hosts_and_services() {
    let s = store().await;
    let rec = imported(
        s.import_bytes("scan1.xml", SCAN1_XML.to_vec())
            .await
            .unwrap(),
    );
    assert_eq!(rec.file_name, "scan1.xml");
    assert_eq!(rec.format, ImportFormat::NmapXml);
    assert_eq!(rec.scanner_version.as_deref(), Some("7.94"));
    assert!(rec.nmap_args.as_deref().unwrap().contains("-oA scan1"));
    assert!(rec.started.is_some());
    assert_eq!(rec.sha256_hex().len(), 64);
    assert_eq!(
        rec.counts,
        ImportCounts {
            hosts_new: 3,
            hosts_updated: 0,
            hosts_skipped: 1, // 192.0.2.30 is down and unknown
            services_new: 7,
            services_updated: 0,
            services_seen: 7,
            hosts_down: 1,
            ..ImportCounts::default()
        }
    );

    let hosts = s.hosts().await.unwrap();
    assert_eq!(hosts.len(), 3);
    // Ordered by address, v4 before v6.
    assert_eq!(hosts[0].addresses, [ip("192.0.2.10")]);
    assert_eq!(hosts[2].addresses, [ip("2001:db8::5")]);
    let web = &hosts[0];
    assert_eq!(web.state, "up");
    assert_eq!(web.mac.as_deref(), Some("02:00:5E:10:00:0A"));
    assert_eq!(web.os.as_deref(), Some("Linux 5.0 - 6.2"));
    assert_eq!(web.os_accuracy, Some(96));
    assert_eq!(web.os_cpe, ["cpe:/o:linux:linux_kernel:5"]);
    assert_eq!(web.scripts[0].id, "clock-skew");
    assert_eq!(web.last_import, Some(rec.id));
    assert_eq!(
        web.hostnames,
        [
            Hostname {
                name: "www.example".into(),
                source: HostnameSource::User,
                validated: true,
            },
            Hostname {
                name: "-oX /tmp/x".into(),
                source: HostnameSource::Ptr,
                validated: false,
            },
        ]
    );
    assert_eq!(web.label(), "192.0.2.10");
    let mail = host_by_ip(&hosts, "192.0.2.20");
    assert_eq!(mail.hostnames.len(), 1);
    assert!(!mail.hostnames[0].validated);
    assert_eq!(mail.hostnames[0].name, ";rm -rf ~");

    let services = s.services(Some(web.id)).await.unwrap();
    assert_eq!(services.len(), 4);
    let ssh = service(&services, Proto::Tcp, 22);
    assert_eq!(ssh.name.as_deref(), Some("ssh"));
    assert_eq!(ssh.product.as_deref(), Some("OpenSSH"));
    assert_eq!(ssh.version.as_deref(), Some("9.6p1 Ubuntu 3ubuntu13"));
    assert_eq!(ssh.extrainfo.as_deref(), Some("Ubuntu Linux; protocol 2.0"));
    assert_eq!(ssh.ostype.as_deref(), Some("Linux"));
    assert_eq!(ssh.cpe.len(), 2);
    assert!(ssh.scripts[0].output.contains("ED25519"));
    let http = service(&services, Proto::Tcp, 80);
    // Stored exactly as reported (the UI escapes it).
    assert_eq!(http.scripts[0].output, "It works\x1b]52;c;aGk=\x07");
    assert_eq!(
        service(&services, Proto::Tcp, 443).tunnel,
        Some(Tunnel::Ssl)
    );
    assert_eq!(service(&services, Proto::Tcp, 8080).state, "closed");
    assert!(services.iter().all(|s| s.seen_in_last_import));
    let all = s.services(None).await.unwrap();
    assert_eq!(all.len(), 7);
    assert_eq!(
        service(&all, Proto::Udp, 53).product.as_deref(),
        Some("ISC BIND")
    );
    assert_eq!(s.host(web.id).await.unwrap().as_ref(), Some(web));
    assert_eq!(s.host(HostId(9_999)).await.unwrap(), None);
}

#[tokio::test]
async fn same_file_twice_is_a_no_op() {
    let s = store().await;
    let first = imported(
        s.import_bytes("scan1.xml", SCAN1_XML.to_vec())
            .await
            .unwrap(),
    );
    let hosts = s.hosts().await.unwrap();
    let services = s.services(None).await.unwrap();
    // Another name, same bytes: still the same scan.
    let again = s
        .import_bytes("copy.xml", SCAN1_XML.to_vec())
        .await
        .unwrap();
    assert_eq!(again, ImportOutcome::Duplicate(first.clone()));
    assert_eq!(again.record(), &first);
    assert_eq!(s.imports().await.unwrap(), [first]);
    assert_eq!(s.hosts().await.unwrap(), hosts);
    assert_eq!(s.services(None).await.unwrap(), services);
    let ssh = service(&services, Proto::Tcp, 22);
    assert_eq!(s.observations(ssh.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn reimport_merges_updates_and_keeps_history() {
    let s = store().await;
    let one = imported(
        s.import_bytes("scan1.xml", SCAN1_XML.to_vec())
            .await
            .unwrap(),
    );
    let two = imported(
        s.import_bytes("scan2.xml", SCAN2_XML.to_vec())
            .await
            .unwrap(),
    );
    assert_eq!(
        two.counts,
        ImportCounts {
            hosts_new: 2,        // 192.0.2.40, internal.example (no IP)
            hosts_updated: 1,    // 192.0.2.10
            hosts_skipped: 2,    // 192.0.2.30 (down, unknown), --script=evil (no key)
            services_new: 2,     // 8443, internal.example:21
            services_updated: 2, // 22 (version), 80 (closed)
            services_seen: 4,
            hosts_down: 1,
            hosts_unaddressed: 1, // --script=evil: no IP, no valid name
            ..ImportCounts::default()
        }
    );
    assert_eq!(s.imports().await.unwrap(), [one.clone(), two.clone()]);

    let hosts = s.hosts().await.unwrap();
    assert_eq!(hosts.len(), 5);
    let web = host_by_ip(&hosts, "192.0.2.10");
    assert_eq!(web.last_import, Some(two.id));
    // Nothing is forgotten: the PTR name from scan 1 stays, OS too.
    assert_eq!(web.hostnames.len(), 2);
    assert_eq!(web.os.as_deref(), Some("Linux 5.0 - 6.2"));
    assert_eq!(web.mac.as_deref(), Some("02:00:5E:10:00:0A"));
    assert!(web.last_seen > web.first_seen);

    let services = s.services(Some(web.id)).await.unwrap();
    assert_eq!(services.len(), 5);
    let ssh = service(&services, Proto::Tcp, 22);
    assert_eq!(ssh.version.as_deref(), Some("9.7p1"));
    assert_eq!(ssh.extrainfo.as_deref(), Some("protocol 2.0"));
    assert_eq!(ssh.cpe, ["cpe:/a:openbsd:openssh:9.7p1"]);
    // Not reported again: kept.
    assert_eq!(ssh.ostype.as_deref(), Some("Linux"));
    assert_eq!(ssh.scripts.len(), 1);
    assert!(ssh.seen_in_last_import);
    let http = service(&services, Proto::Tcp, 80);
    assert_eq!(http.state, "closed");
    assert_eq!(http.product.as_deref(), Some("Apache httpd"));
    assert!(http.seen_in_last_import);
    for gone in [443, 8080] {
        let s = service(&services, Proto::Tcp, gone);
        assert!(!s.seen_in_last_import, "{gone}");
        assert_eq!(s.last_import, Some(one.id));
    }
    let alt = service(&services, Proto::Tcp, 8443);
    assert_eq!(alt.tunnel, Some(Tunnel::Ssl));
    assert_eq!(alt.first_seen, alt.last_seen);

    let obs = s.observations(ssh.id).await.unwrap();
    assert_eq!(obs.len(), 2);
    assert_eq!(obs[0].import_id, one.id);
    assert_eq!(obs[0].version.as_deref(), Some("9.6p1 Ubuntu 3ubuntu13"));
    assert_eq!(obs[1].import_id, two.id);
    assert_eq!(obs[1].version.as_deref(), Some("9.7p1"));
    let gone = service(&services, Proto::Tcp, 443);
    assert_eq!(s.observations(gone.id).await.unwrap().len(), 1);

    // A host scan 2 did not list keeps its services as seen.
    let mail = host_by_ip(&hosts, "192.0.2.20");
    assert!(s
        .services(Some(mail.id))
        .await
        .unwrap()
        .iter()
        .all(|s| s.seen_in_last_import));
    // An escape sequence in a PTR name is kept but never validated.
    let new = host_by_ip(&hosts, "192.0.2.40");
    assert_eq!(new.hostnames[0].name, "a\x1b]52;c;aGk=\x07");
    assert!(!new.hostnames[0].validated);
    // A host without an IP is keyed by its validated name.
    let internal = hosts.last().unwrap();
    assert!(internal.addresses.is_empty());
    assert_eq!(internal.label(), "internal.example");
    assert_eq!(internal.hostnames.iter().filter(|h| h.validated).count(), 1);
    assert_eq!(s.services(Some(internal.id)).await.unwrap().len(), 1);
}

#[tokio::test]
async fn down_host_updates_a_known_host_only() {
    let s = store().await;
    let up = br#"<nmaprun><host><status state="up"/><address addr="192.0.2.9"/><ports><port protocol="tcp" portid="22"><state state="open"/></port></ports></host></nmaprun>"#;
    let down = br#"<nmaprun><host><status state="down"/><address addr="192.0.2.9"/></host><host><status state="down"/><address addr="192.0.2.8"/></host></nmaprun>"#;
    imported(s.import_bytes("up.xml", up.to_vec()).await.unwrap());
    let rec = imported(s.import_bytes("down.xml", down.to_vec()).await.unwrap());
    assert_eq!(rec.counts.hosts_updated, 1);
    assert_eq!(rec.counts.hosts_skipped, 1);
    let hosts = s.hosts().await.unwrap();
    assert_eq!(hosts.len(), 1);
    assert_eq!(hosts[0].state, "down");
    let services = s.services(None).await.unwrap();
    assert!(!services[0].seen_in_last_import);
}

/// What both formats can express: addresses and (proto, port, state, name, tunnel).
fn shape(
    hosts: &[Host],
    services: &[Service],
) -> BTreeSet<(String, String, u16, String, Option<String>, bool)> {
    services
        .iter()
        .map(|s| {
            let host = hosts.iter().find(|h| h.id == s.host_id).unwrap();
            (
                host.label(),
                s.proto.to_string(),
                s.port,
                s.state.clone(),
                s.name.clone(),
                s.tunnel.is_some(),
            )
        })
        .collect()
}

#[tokio::test]
async fn gnmap_matches_xml_of_the_same_scan() {
    let xml = store().await;
    let gnmap = store().await;
    let a = imported(
        xml.import_bytes("scan1.xml", SCAN1_XML.to_vec())
            .await
            .unwrap(),
    );
    let b = imported(
        gnmap
            .import_bytes("scan1.gnmap", SCAN1_GNMAP.to_vec())
            .await
            .unwrap(),
    );
    assert_eq!(b.format, ImportFormat::Gnmap);
    assert_eq!(a.counts, b.counts);
    assert_eq!(b.scanner_version.as_deref(), Some("7.94"));
    assert_eq!(a.nmap_args, b.nmap_args);
    let (xh, gh) = (xml.hosts().await.unwrap(), gnmap.hosts().await.unwrap());
    let addrs = |h: &[Host]| h.iter().map(|h| h.addresses.clone()).collect::<Vec<_>>();
    assert_eq!(addrs(&xh), addrs(&gh));
    let (xs, gs) = (
        xml.services(None).await.unwrap(),
        gnmap.services(None).await.unwrap(),
    );
    assert_eq!(shape(&xh, &xs), shape(&gh, &gs));
    assert_eq!(xs.len(), 7);
    // Grepable output's single version text lands in `product`.
    let ssh = service(&gs, Proto::Tcp, 22);
    assert_eq!(
        ssh.product.as_deref(),
        Some("OpenSSH 9.6p1 Ubuntu 3ubuntu13 (Ubuntu Linux; protocol 2.0)")
    );
    // The gnmap name is validated like any other.
    let web = host_by_ip(&gh, "192.0.2.10");
    assert_eq!(web.hostnames[0].source, HostnameSource::Scan);
    assert!(web.hostnames[0].validated);
    let mail = host_by_ip(&gh, "192.0.2.20");
    assert!(!mail.hostnames[0].validated);
}

#[tokio::test]
async fn gnmap_after_xml_only_fills_gaps() {
    let s = store().await;
    imported(
        s.import_bytes("scan1.xml", SCAN1_XML.to_vec())
            .await
            .unwrap(),
    );
    let rec = imported(
        s.import_bytes("scan1.gnmap", SCAN1_GNMAP.to_vec())
            .await
            .unwrap(),
    );
    assert_eq!(rec.counts.services_updated, 0);
    assert_eq!(rec.counts.services_new, 0);
    let services = s.services(None).await.unwrap();
    assert_eq!(
        service(&services, Proto::Tcp, 22).product.as_deref(),
        Some("OpenSSH")
    );
    assert_eq!(s.imports().await.unwrap().len(), 2);
    let hosts = s.hosts().await.unwrap();
    let web = host_by_ip(&hosts, "192.0.2.10");
    assert_eq!(web.os_accuracy, Some(96));
    assert_eq!(web.os_cpe.len(), 1);
}

async fn assert_empty(s: &AssetStore) {
    assert!(s.imports().await.unwrap().is_empty());
    assert!(s.hosts().await.unwrap().is_empty());
    assert!(s.services(None).await.unwrap().is_empty());
}

#[tokio::test]
async fn malformed_files_import_nothing() {
    let s = store().await;
    let half = &SCAN1_XML[..SCAN1_XML.len() / 2];
    let err = s.import_bytes("half.xml", half.to_vec()).await.unwrap_err();
    assert!(matches!(err, AssetsError::Parse(_)), "{err}");
    assert!(err.to_string().contains("nothing was imported"));
    let err = s
        .import_bytes("x.txt", b"hello world".to_vec())
        .await
        .unwrap_err();
    assert!(matches!(err, AssetsError::UnknownFormat));
    let mut bad = SCAN1_GNMAP.to_vec();
    bad.extend_from_slice(b"Host: 192.0.2.99 ()\tPorts: 1/open/tcp\n");
    assert!(matches!(
        s.import_bytes("bad.gnmap", bad).await,
        Err(AssetsError::Parse(_))
    ));
    assert_empty(&s).await;
    // A failed file can be imported once fixed (no sha recorded).
    imported(s.import_bytes("ok.xml", SCAN1_XML.to_vec()).await.unwrap());
}

#[tokio::test]
async fn caps_refuse_whole_files() {
    let s = AssetStore::open_in_memory(AssetOptions {
        limits: NmapLimits {
            max_hosts: 2,
            ..NmapLimits::default()
        },
        max_file: 64 * 1024,
        ..AssetOptions::default()
    })
    .await
    .unwrap();
    // scan1 has four hosts.
    assert!(matches!(
        s.import_bytes("scan1.xml", SCAN1_XML.to_vec()).await,
        Err(AssetsError::Parse(m)) if m.contains("more than 2 hosts")
    ));
    assert!(matches!(
        s.import_bytes("big.xml", vec![b' '; 64 * 1024 + 1]).await,
        Err(AssetsError::TooLarge { .. })
    ));
    let ports = r#"<port protocol="tcp" portid="1"/>"#.repeat(3);
    let s2 = AssetStore::open_in_memory(AssetOptions {
        limits: NmapLimits {
            max_ports_per_host: 2,
            ..NmapLimits::default()
        },
        ..AssetOptions::default()
    })
    .await
    .unwrap();
    let doc = format!(
        "<nmaprun><host><address addr=\"192.0.2.1\"/><ports>{ports}</ports></host></nmaprun>"
    );
    assert!(matches!(
        s2.import_bytes("p.xml", doc.into_bytes()).await,
        Err(AssetsError::Parse(_))
    ));
    assert_empty(&s).await;
    assert_empty(&s2).await;
}

#[tokio::test]
async fn hostile_xml_is_refused() {
    let s = store().await;
    let laughs = br#"<?xml version="1.0"?>
<!DOCTYPE lolz [
 <!ENTITY lol "lol">
 <!ENTITY lol2 "&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;">
 <!ENTITY lol3 "&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;">
 <!ENTITY lol9 "&lol3;&lol3;&lol3;&lol3;&lol3;&lol3;&lol3;&lol3;&lol3;&lol3;">
]>
<nmaprun args="&lol9;"><host><address addr="192.0.2.1"/></host></nmaprun>"#;
    assert!(matches!(
        s.import_bytes("lol.xml", laughs.to_vec()).await,
        Err(AssetsError::Parse(_))
    ));
    let deep = format!(
        "<nmaprun><host><address addr=\"192.0.2.1\"/>{}{}</host></nmaprun>",
        "<x>".repeat(100_000),
        "</x>".repeat(100_000)
    );
    assert!(matches!(
        s.import_bytes("deep.xml", deep.into_bytes()).await,
        Err(AssetsError::Parse(m)) if m.contains("nested deeper")
    ));
    assert_empty(&s).await;
}

#[tokio::test]
async fn script_output_over_the_cap_is_cut() {
    let s = store().await;
    let big = "A".repeat(crate::tools::MAX_SCRIPT_OUTPUT * 2);
    let doc = format!(
        r#"<nmaprun><host><address addr="192.0.2.1"/><ports><port protocol="tcp" portid="80"><state state="open"/><script id="http-title" output="{big}"/></port></ports></host></nmaprun>"#
    );
    imported(s.import_bytes("s.xml", doc.into_bytes()).await.unwrap());
    let services = s.services(None).await.unwrap();
    let script = &services[0].scripts[0];
    assert!(script.truncated);
    assert_eq!(script.output.len(), crate::tools::MAX_SCRIPT_OUTPUT);
}

#[tokio::test]
async fn odd_ports_and_protocols_are_skipped() {
    let s = store().await;
    let doc = br#"<nmaprun><host><address addr="192.0.2.1"/><ports>
        <port protocol="tcp" portid="0"><state state="open"/></port>
        <port protocol="ip" portid="6"><state state="open"/></port>
        <port protocol="SCTP" portid="38412"><state state="open"/></port>
        </ports></host></nmaprun>"#;
    let rec = imported(s.import_bytes("o.xml", doc.to_vec()).await.unwrap());
    assert_eq!(rec.counts.services_new, 1);
    assert_eq!(s.services(None).await.unwrap()[0].proto, Proto::Sctp);
}

fn scratch() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

#[tokio::test]
async fn file_store_is_private_persistent_and_owned() {
    let dir = scratch();
    let path = dir.path().join(DB_FILE);
    let s = AssetStore::open(&path, AssetOptions::default())
        .await
        .unwrap();
    assert_eq!(s.path(), Some(path.as_path()));
    let scan = dir.path().join("scan1.xml");
    std::fs::write(&scan, SCAN1_XML).unwrap();
    let rec = imported(s.import_file(&scan).await.unwrap());
    assert_eq!(rec.file_name, "scan1.xml");
    drop(s);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
    let s = AssetStore::open(&path, AssetOptions::default())
        .await
        .unwrap();
    assert_eq!(s.imports().await.unwrap(), [rec]);
    assert_eq!(s.hosts().await.unwrap().len(), 3);
    assert!(matches!(
        s.import_file(&scan).await.unwrap(),
        ImportOutcome::Duplicate(_)
    ));
    drop(s);

    // Another application's database is refused, not migrated.
    let foreign = dir.path().join("foreign.sqlite");
    {
        let c = rusqlite::Connection::open(&foreign).unwrap();
        c.execute_batch("CREATE TABLE t (x); PRAGMA application_id = 42;")
            .unwrap();
    }
    assert!(matches!(
        AssetStore::open(&foreign, AssetOptions::default()).await,
        Err(AssetsError::Foreign { .. })
    ));
    // A findings database is not an assets database.
    let findings = dir.path().join(crate::findings::DB_FILE);
    crate::findings::FindingsStore::open(&findings, crate::findings::StoreOptions::default())
        .await
        .unwrap();
    assert!(matches!(
        AssetStore::open(&findings, AssetOptions::default()).await,
        Err(AssetsError::Foreign { .. })
    ));
}

#[tokio::test]
async fn import_file_errors() {
    let dir = scratch();
    let s = store().await;
    assert!(matches!(
        s.import_file(dir.path().join("missing.xml")).await,
        Err(AssetsError::NotFound(_))
    ));
    assert!(matches!(
        s.import_file(dir.path()).await,
        Err(AssetsError::NotAFile(_))
    ));
    // Over 256 MiB is refused from the size alone (sparse file, never read).
    let huge = dir.path().join("huge.xml");
    let f = std::fs::File::create(&huge).unwrap();
    f.set_len(MAX_IMPORT_BYTES + 1).unwrap();
    drop(f);
    assert!(matches!(
        s.import_file(&huge).await,
        Err(AssetsError::TooLarge { size, max }) if size == MAX_IMPORT_BYTES + 1 && max == MAX_IMPORT_BYTES
    ));
    assert_empty(&s).await;
}

#[test]
fn format_detection() {
    assert_eq!(detect_format(SCAN1_XML), Some(ImportFormat::NmapXml));
    assert_eq!(detect_format(SCAN1_GNMAP), Some(ImportFormat::Gnmap));
    assert_eq!(
        detect_format(b"\xEF\xBB\xBF\n  <nmaprun/>"),
        Some(ImportFormat::NmapXml)
    );
    assert_eq!(
        detect_format(b"Host: 1.2.3.4 ()"),
        Some(ImportFormat::Gnmap)
    );
    assert_eq!(detect_format(b""), None);
    assert_eq!(detect_format(b"   "), None);
    assert_eq!(detect_format(b"{\"json\":1}"), None);
}

#[test]
fn fixtures_parse_directly() {
    let run = parse_nmap_xml(SCAN1_XML).unwrap();
    assert_eq!(run.hosts.len(), 4);
    let run = parse_gnmap(SCAN1_GNMAP).unwrap();
    assert_eq!(run.hosts.len(), 4);
}

// ---- never panic ----------------------------------------------------------------

fn scanish() -> impl Strategy<Value = String> {
    let atom = prop_oneof![
        Just("<nmaprun start=\"1\" args=\"a\">".to_owned()),
        Just("</nmaprun>".to_owned()),
        Just("<host starttime=\"-9\">".to_owned()),
        Just("</host>".to_owned()),
        Just("<ports>".to_owned()),
        Just("</ports>".to_owned()),
        Just("<port protocol=\"tcp\" portid=\"80\">".to_owned()),
        Just("<port protocol=\"udp\" portid=\"0\">".to_owned()),
        Just("</port>".to_owned()),
        Just("<service name=\"http\" tunnel=\"ssl\"><cpe>c</cpe></service>".to_owned()),
        Just("<cpe>x".to_owned()),
        Just("</cpe>".to_owned()),
        Just("<state state=\"open\"/>".to_owned()),
        Just("<status state=\"down\"/>".to_owned()),
        Just("<address addr=\"::1\" addrtype=\"ipv6\"/>".to_owned()),
        Just("<address addr=\"192.0.2.1\"/>".to_owned()),
        Just("<hostnames><hostname name=\"a.example\" type=\"PTR\"/></hostnames>".to_owned()),
        Just("<hostnames><hostname name=\"-x y\"/></hostnames>".to_owned()),
        Just("<os><osmatch name=\"L\" accuracy=\"300\"><osclass><cpe>o</cpe></osclass></osmatch></os>".to_owned()),
        Just("<hostscript><script id=\"s\" output=\"o\"/></hostscript>".to_owned()),
        Just("<script id=\"x\" output=\"&lt;\"><elem>1</elem></script>".to_owned()),
        Just("<!DOCTYPE nmaprun>".to_owned()),
        Just("<![CDATA[x]]>".to_owned()),
        Just("&amp;&bogus;".to_owned()),
        Just("Host: 192.0.2.1 (a)\tStatus: Up\n".to_owned()),
        Just("Host: ::1 ()\tPorts: 22/open/tcp//ssh//v/, \n".to_owned()),
        Just("# Nmap 7 scan initiated x as: y\n".to_owned()),
        "[^<>]{0,6}".prop_map(|s| s),
    ];
    proptest::collection::vec(atom, 0..40).prop_map(|v| v.concat())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, ..ProptestConfig::default() })]

    #[test]
    fn parsers_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..512)) {
        let _ = parse_nmap_xml(&bytes);
        let _ = parse_gnmap(&bytes);
        let _ = detect_format(&bytes);
    }

    #[test]
    fn imports_never_panic(doc in scanish()) {
        let _ = parse_nmap_xml(doc.as_bytes());
        let _ = parse_gnmap(doc.as_bytes());
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let s = store().await;
            if s.import_bytes("p", doc.clone().into_bytes()).await.is_ok() {
                let hosts = s.hosts().await.unwrap();
                let services = s.services(None).await.unwrap();
                for svc in &services {
                    prop_assert!(hosts.iter().any(|h| h.id == svc.host_id));
                    prop_assert!(svc.port != 0);
                }
            }
            Ok(())
        })?;
    }
}

// ---- QA S1 review: merge order, identity, names, storage ------------------------

/// A one-host XML scan at Unix time `t` listing `ports` (`(port, state, product)`).
fn scan_at(t: i64, addr: &str, ports: &[(u16, &str, &str)]) -> Vec<u8> {
    let ports: String = ports
        .iter()
        .map(|(p, state, product)| {
            format!(
                r#"<port protocol="tcp" portid="{p}"><state state="{state}"/><service name="x" product="{product}"/></port>"#
            )
        })
        .collect();
    format!(
        r#"<nmaprun start="{t}"><host starttime="{t}" endtime="{t}"><status state="up"/><address addr="{addr}"/><ports>{ports}</ports></host></nmaprun>"#
    )
    .into_bytes()
}

/// What a user sees of a host's services: (port, state, product, seen in last import).
async fn view(s: &AssetStore) -> Vec<(u16, String, Option<String>, bool)> {
    s.services(None)
        .await
        .unwrap()
        .into_iter()
        .map(|v| (v.port, v.state, v.product, v.seen_in_last_import))
        .collect()
}

#[tokio::test]
async fn an_older_scan_imported_later_does_not_win() {
    let monday = scan_at(
        1_000,
        "192.0.2.5",
        &[(22, "open", "old"), (80, "open", "web")],
    );
    let tuesday = scan_at(
        2_000,
        "192.0.2.5",
        &[(22, "closed", "new"), (443, "open", "tls")],
    );
    let in_order = store().await;
    imported(in_order.import_bytes("mon", monday.clone()).await.unwrap());
    let t = imported(in_order.import_bytes("tue", tuesday.clone()).await.unwrap());
    let reversed = store().await;
    imported(reversed.import_bytes("tue", tuesday).await.unwrap());
    let m = imported(reversed.import_bytes("mon", monday).await.unwrap());
    // Whatever the import order, Tuesday's scan is the latest word.
    let want = vec![
        (22, "closed".to_owned(), Some("new".to_owned()), true),
        (80, "open".to_owned(), Some("web".to_owned()), false),
        (443, "open".to_owned(), Some("tls".to_owned()), true),
    ];
    assert_eq!(view(&in_order).await, want);
    assert_eq!(view(&reversed).await, want);
    let host = &reversed.hosts().await.unwrap()[0];
    assert_ne!(host.last_import, Some(m.id));
    assert_eq!(
        host.first_seen,
        std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000)
    );
    assert_eq!(
        host.last_seen,
        std::time::UNIX_EPOCH + std::time::Duration::from_secs(2_000)
    );
    // The older scan still left its observations.
    let ssh = service(&reversed.services(None).await.unwrap(), Proto::Tcp, 22).clone();
    assert_eq!(reversed.observations(ssh.id).await.unwrap().len(), 2);
    let ssh = service(&in_order.services(None).await.unwrap(), Proto::Tcp, 22).clone();
    assert_eq!(
        in_order.observations(ssh.id).await.unwrap()[1].import_id,
        t.id
    );
}

#[tokio::test]
async fn an_older_down_report_does_not_mark_a_host_down() {
    let s = store().await;
    imported(
        s.import_bytes("up", scan_at(2_000, "192.0.2.9", &[(22, "open", "ssh")]))
            .await
            .unwrap(),
    );
    let down = br#"<nmaprun start="1000"><host starttime="1000" endtime="1000"><status state="down"/><address addr="192.0.2.9"/></host></nmaprun>"#;
    let rec = imported(s.import_bytes("down", down.to_vec()).await.unwrap());
    assert_eq!(rec.counts.hosts_skipped, 1);
    assert_eq!(s.hosts().await.unwrap()[0].state, "up");
    assert!(s.services(None).await.unwrap()[0].seen_in_last_import);
}

#[tokio::test]
async fn seen_in_last_import_is_per_host() {
    let s = store().await;
    let both = br#"<nmaprun start="1000">
        <host><address addr="192.0.2.1"/><ports><port protocol="tcp" portid="22"><state state="open"/></port><port protocol="tcp" portid="80"><state state="open"/></port></ports></host>
        <host><address addr="192.0.2.2"/><ports><port protocol="tcp" portid="22"><state state="open"/></port></ports></host>
        </nmaprun>"#;
    imported(s.import_bytes("both", both.to_vec()).await.unwrap());
    // A later scan of only the first host, only port 22.
    imported(
        s.import_bytes("one", scan_at(2_000, "192.0.2.1", &[(22, "open", "")]))
            .await
            .unwrap(),
    );
    let hosts = s.hosts().await.unwrap();
    let one = host_by_ip(&hosts, "192.0.2.1");
    let two = host_by_ip(&hosts, "192.0.2.2");
    let seen = |svcs: Vec<Service>| -> Vec<(u16, bool)> {
        svcs.iter()
            .map(|s| (s.port, s.seen_in_last_import))
            .collect()
    };
    assert_eq!(
        seen(s.services(Some(one.id)).await.unwrap()),
        [(22, true), (80, false)]
    );
    assert_eq!(seen(s.services(Some(two.id)).await.unwrap()), [(22, true)]);
}

#[tokio::test]
async fn ipv4_mapped_and_owned_addresses_find_the_same_host() {
    let s = store().await;
    imported(
        s.import_bytes("v4", scan_at(1_000, "192.0.2.7", &[(22, "open", "")]))
            .await
            .unwrap(),
    );
    imported(
        s.import_bytes(
            "mapped",
            scan_at(2_000, "::ffff:192.0.2.7", &[(80, "open", "")]),
        )
        .await
        .unwrap(),
    );
    let hosts = s.hosts().await.unwrap();
    assert_eq!(hosts.len(), 1);
    assert_eq!(hosts[0].addresses, [ip("192.0.2.7")]);
    assert_eq!(s.services(None).await.unwrap().len(), 2);

    // A second address of a known host leads back to it.
    let s = store().await;
    let dual = br#"<nmaprun start="1000"><host><address addr="192.0.2.8"/><address addr="2001:db8::8" addrtype="ipv6"/><ports><port protocol="tcp" portid="22"><state state="open"/></port></ports></host></nmaprun>"#;
    imported(s.import_bytes("dual", dual.to_vec()).await.unwrap());
    imported(
        s.import_bytes("v6", scan_at(2_000, "2001:DB8:0::8", &[(443, "open", "")]))
            .await
            .unwrap(),
    );
    let hosts = s.hosts().await.unwrap();
    assert_eq!(hosts.len(), 1, "{hosts:?}");
    assert_eq!(hosts[0].addresses.len(), 2);
    assert_eq!(s.services(None).await.unwrap().len(), 2);
}

#[tokio::test]
async fn untyped_names_do_not_duplicate_typed_ones() {
    // XML (typed names) then grepable (untyped): one row per name.
    let s = store().await;
    imported(s.import_bytes("x", SCAN1_XML.to_vec()).await.unwrap());
    imported(s.import_bytes("g", SCAN1_GNMAP.to_vec()).await.unwrap());
    let xml_only = store().await;
    imported(
        xml_only
            .import_bytes("x", SCAN1_XML.to_vec())
            .await
            .unwrap(),
    );
    let names = |hosts: Vec<Host>| -> Vec<Vec<(String, HostnameSource)>> {
        hosts
            .into_iter()
            .map(|h| {
                h.hostnames
                    .into_iter()
                    .map(|n| (n.name, n.source))
                    .collect()
            })
            .collect()
    };
    assert_eq!(
        names(s.hosts().await.unwrap()),
        names(xml_only.hosts().await.unwrap())
    );
    // Grepable first, XML second: the typed name replaces the untyped row.
    let s = store().await;
    imported(s.import_bytes("g", SCAN1_GNMAP.to_vec()).await.unwrap());
    imported(s.import_bytes("x", SCAN1_XML.to_vec()).await.unwrap());
    assert_eq!(
        names(s.hosts().await.unwrap()),
        names(xml_only.hosts().await.unwrap())
    );
}

#[tokio::test]
async fn hostile_text_is_stored_verbatim() {
    let s = store().await;
    let doc = "<nmaprun><host><address addr=\"192.0.2.3\"/><hostnames><hostname name=\"x&#x1b;[2J\0y\" type=\"PTR\"/></hostnames><ports><port protocol=\"tcp\" portid=\"80\"><state state=\"open\"/><service name=\"http\" product=\"a\0b&#x9b;c\"/><script id=\"t\" output=\"&#x1b;]52;c;eA==&#x7;\"/></port></ports></host></nmaprun>";
    imported(s.import_bytes("h", doc.as_bytes().to_vec()).await.unwrap());
    let host = &s.hosts().await.unwrap()[0];
    assert_eq!(host.hostnames[0].name, "x\x1b[2J\0y");
    assert!(!host.hostnames[0].validated);
    let svc = &s.services(None).await.unwrap()[0];
    assert_eq!(svc.product.as_deref(), Some("a\0b\u{9b}c"));
    assert_eq!(svc.scripts[0].output, "\x1b]52;c;eA==\x07");
}

#[tokio::test]
async fn parse_errors_never_carry_raw_control_characters() {
    let s = store().await;
    for doc in [
        &b"<nmaprun></nmaprun\x1b]52;c;eA==\x07>"[..],
        b"<nmaprun><a></b\x1b[31m></nmaprun>",
        b"<nmaprun args=\"&\x1b[2J;\"/>",
    ] {
        let err = s.import_bytes("e", doc.to_vec()).await.unwrap_err();
        let text = err.to_string();
        assert!(matches!(err, AssetsError::Parse(_)), "{text}");
        assert!(!text.chars().any(char::is_control), "{text:?}");
    }
}

/// Undoes migrations v5 (S7: SMB results) and v4 (S5: result times) on
/// an open connection.
/// Takes a current file back to v7 (L8's ffuf import columns).
fn undo_v8(c: &rusqlite::Connection) {
    // v13 (OPENAPI): the operations of API descriptions.
    c.execute_batch("DROP TABLE api_operations;").unwrap();
    // v12 (MAP-SRC): the remote tree.
    c.execute_batch(
        "DROP TABLE rt_downloads; DROP TABLE rt_nodes; DROP TABLE rt_listings;
         DROP TABLE rt_access; DROP TABLE rt_roots;",
    )
    .unwrap();
    // v11 (playtest F4): the job links of hosts.
    c.execute_batch("DROP INDEX job_hosts_host; DROP TABLE job_hosts;")
        .unwrap();
    // v10 (playtest J1): the removal rules.
    c.execute_batch("DROP INDEX map_removed_at; DROP TABLE map_removed;")
        .unwrap();
    for col in [
        "urls_kept",
        "urls_services",
        "urls_invalid",
        "urls_skipped",
        "urls_capped",
        "origins_skipped",
    ] {
        c.execute_batch(&format!("ALTER TABLE imports DROP COLUMN {col};"))
            .unwrap();
    }
    c.execute_batch(
        "ALTER TABLE jobs DROP COLUMN urls_foreign_hosts;
         ALTER TABLE discovered_urls DROP COLUMN import;
         ALTER TABLE services DROP COLUMN source;",
    )
    .unwrap();
}

/// Takes a current file back to v5 (L4's import and URL counts, L1's job
/// imports).
fn undo_v6(c: &rusqlite::Connection) {
    undo_v8(c);
    c.execute_batch("ALTER TABLE jobs DROP COLUMN asset_import;")
        .unwrap();
    for col in [
        "hosts_down",
        "hosts_unaddressed",
        "hosts_zoned",
        "ports_skipped",
    ] {
        c.execute_batch(&format!("ALTER TABLE imports DROP COLUMN {col};"))
            .unwrap();
    }
    for col in ["urls_kept", "urls_invalid", "urls_foreign", "urls_capped"] {
        c.execute_batch(&format!("ALTER TABLE jobs DROP COLUMN {col};"))
            .unwrap();
    }
}

fn undo_v4(c: &rusqlite::Connection) {
    undo_v6(c);
    c.execute_batch("DROP INDEX smb_results_service; DROP TABLE smb_results;")
        .unwrap();
    c.execute_batch(
        "DROP INDEX discovered_urls_job;
         ALTER TABLE discovered_urls DROP COLUMN first_seen_us;
         ALTER TABLE discovered_urls DROP COLUMN last_seen_us;
         ALTER TABLE tls_results DROP COLUMN at_us;",
    )
    .unwrap();
}

#[tokio::test]
async fn v1_files_migrate_and_newer_files_are_refused() {
    let dir = scratch();
    let path = dir.path().join(DB_FILE);
    let s = AssetStore::open(&path, AssetOptions::default())
        .await
        .unwrap();
    imported(
        s.import_bytes("tue", scan_at(2_000, "192.0.2.5", &[(22, "open", "new")]))
            .await
            .unwrap(),
    );
    drop(s);
    // Turn the file back into a v1 database (no last_scan_us, no v3 job
    // columns).
    {
        let c = rusqlite::Connection::open(&path).unwrap();
        undo_v4(&c);
        c.execute_batch("ALTER TABLE hosts DROP COLUMN last_scan_us; DROP INDEX jobs_state;")
            .unwrap();
        for col in [
            "label",
            "tool",
            "target",
            "hosts",
            "state",
            "running_us",
            "signal",
            "timed_out",
            "error",
            "results",
            "output_codec",
            "transcript",
            "transcript_len",
            "transcript_codec",
            "spec",
        ] {
            c.execute_batch(&format!("ALTER TABLE jobs DROP COLUMN {col};"))
                .unwrap();
        }
        c.execute_batch("PRAGMA user_version = 1;").unwrap();
    }
    let s = AssetStore::open(&path, AssetOptions::default())
        .await
        .unwrap();
    // Migrated: an older scan still does not win (last_seen stands in).
    imported(
        s.import_bytes("mon", scan_at(1_000, "192.0.2.5", &[(22, "closed", "old")]))
            .await
            .unwrap(),
    );
    assert_eq!(
        view(&s).await,
        [(22, "open".to_owned(), Some("new".to_owned()), true)]
    );
    drop(s);
    {
        let c = rusqlite::Connection::open(&path).unwrap();
        let v: i64 = c
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(v, 13);
        c.execute_batch("PRAGMA user_version = 99;").unwrap();
    }
    assert!(matches!(
        AssetStore::open(&path, AssetOptions::default()).await,
        Err(AssetsError::Foreign { .. })
    ));
}

/// QA (S4): a v2 file that already holds a `jobs` row in the S1 schema
/// migrates to v3; the old row lists (state `done`, no hosts), its raw
/// output reads back, it is not re-runnable and is not marked interrupted.
#[tokio::test]
async fn v2_files_with_job_rows_migrate_to_v3() {
    let dir = scratch();
    let path = dir.path().join(DB_FILE);
    drop(
        AssetStore::open(&path, AssetOptions::default())
            .await
            .unwrap(),
    );
    {
        let c = rusqlite::Connection::open(&path).unwrap();
        undo_v4(&c);
        c.execute_batch("DROP INDEX jobs_state;").unwrap();
        for col in [
            "label",
            "tool",
            "target",
            "hosts",
            "state",
            "running_us",
            "signal",
            "timed_out",
            "error",
            "results",
            "output_codec",
            "transcript",
            "transcript_len",
            "transcript_codec",
            "spec",
        ] {
            c.execute_batch(&format!("ALTER TABLE jobs DROP COLUMN {col};"))
                .unwrap();
        }
        c.execute_batch(
            "INSERT INTO jobs (action_id, action_version, argv_redacted, display_command,
                 started_us, ended_us, exit_code, scope_decision, output, output_len)
             VALUES ('nmap', 1, '[\"nmap\",\"10.0.0.1\"]', 'nmap 10.0.0.1', 1000, 2000, 0,
                 'allowed', X'3c6e6d617072756e2f3e', 10);
             PRAGMA user_version = 2;",
        )
        .unwrap();
    }
    let s = AssetStore::open(&path, AssetOptions::default())
        .await
        .unwrap();
    assert_eq!(s.interrupt_jobs(5000).await.unwrap(), 0);
    let rows = s.jobs(10).await.unwrap();
    assert_eq!(rows.len(), 1);
    let r = &rows[0];
    assert_eq!(r.state, crate::jobs::JobState::Done);
    assert!(r.hosts.is_empty() && !r.rerunnable);
    assert_eq!(r.display_command, "nmap 10.0.0.1");
    let rec = s.job(r.id, 1 << 20).await.unwrap().unwrap();
    assert_eq!(rec.output, b"<nmaprun/>");
    assert!(rec.transcript.is_empty() && rec.spec.is_none());
    drop(s);
    let c = rusqlite::Connection::open(&path).unwrap();
    let v: i64 = c
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(v, 13);
}

/// L4: a v5 file (imports without the skip counts) migrates to v6; its
/// imports read back with zero skips, and a new import records them.
#[tokio::test]
async fn v5_files_migrate_to_v6_with_skip_counts() {
    let dir = scratch();
    let path = dir.path().join(DB_FILE);
    let s = AssetStore::open(&path, AssetOptions::default())
        .await
        .unwrap();
    let one = imported(
        s.import_bytes("scan1.xml", SCAN1_XML.to_vec())
            .await
            .unwrap(),
    );
    drop(s);
    {
        let c = rusqlite::Connection::open(&path).unwrap();
        undo_v6(&c);
        c.execute_batch("PRAGMA user_version = 5;").unwrap();
    }
    let s = AssetStore::open(&path, AssetOptions::default())
        .await
        .unwrap();
    let back = s.imports().await.unwrap();
    assert_eq!(back.len(), 1);
    assert_eq!(back[0].counts.hosts_down, 0, "unknown before v6");
    assert_eq!(back[0].counts.hosts_new, one.counts.hosts_new);
    let two = imported(
        s.import_bytes("scan2.xml", SCAN2_XML.to_vec())
            .await
            .unwrap(),
    );
    assert_eq!(two.counts.hosts_down, 1);
    assert_eq!(two.counts.hosts_unaddressed, 1);
}

#[tokio::test]
async fn file_store_permissions_and_symlinks() {
    let dir = scratch();
    let path = dir.path().join(DB_FILE);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // An existing, too-open (empty) file is tightened.
        std::fs::write(&path, b"").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        drop(
            AssetStore::open(&path, AssetOptions::default())
                .await
                .unwrap(),
        );
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        // A symlink in place of the database is refused.
        let link = dir.path().join("link.sqlite");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(matches!(
            AssetStore::open(&link, AssetOptions::default()).await,
            Err(AssetsError::Io { .. })
        ));
    }
    let _ = path;
}

#[tokio::test]
async fn many_hosts_import_in_one_go() {
    // 500 hosts x 20 ports keeps the debug-build suite quick; the
    // 10k x 20 figure in the S1 review came from the ignored test below.
    big_import(500, 20).await;
}

#[tokio::test]
#[ignore = "perf: 10k hosts x 20 ports (run with --ignored)"]
async fn perf_10k_hosts_20_ports() {
    big_import(10_000, 20).await;
}

async fn big_import(hosts: u32, ports: u16) {
    use std::fmt::Write as _;
    let mut doc = String::from(r#"<nmaprun start="1000">"#);
    for h in 0..hosts {
        let _ = write!(
            doc,
            r#"<host><status state="up"/><address addr="10.{}.{}.{}"/><hostnames><hostname name="h{h}.example" type="PTR"/></hostnames><ports>"#,
            h >> 16,
            (h >> 8) & 0xff,
            h & 0xff
        );
        for p in 1..=ports {
            let _ = write!(
                doc,
                r#"<port protocol="tcp" portid="{p}"><state state="open"/><service name="svc" product="prod" version="1.{p}"/><script id="banner" output="hello {p}"/></port>"#
            );
        }
        doc.push_str("</ports></host>");
    }
    doc.push_str("</nmaprun>");
    let s = store().await;
    let started = std::time::Instant::now();
    let rec = imported(s.import_bytes("big", doc.into_bytes()).await.unwrap());
    let took = started.elapsed();
    eprintln!("imported {hosts} hosts x {ports} ports in {took:?}");
    assert_eq!(rec.counts.hosts_new, hosts);
    assert_eq!(rec.counts.services_new, hosts * u32::from(ports));
    assert_eq!(
        s.services(None).await.unwrap().len(),
        (hosts * u32::from(ports)) as usize
    );
}

// ---- QA S1 review: properties -------------------------------------------------

fn hostile() -> impl Strategy<Value = String> {
    prop_oneof![
        Just("<address addr=\"::ffff:192.0.2.1\" addrtype=\"ipv6\"/>".to_owned()),
        Just("<address addr=\"fe80::1%eth0\" addrtype=\"ipv6\"/>".to_owned()),
        Just("<address addr=\"010.0.0.1\"/>".to_owned()),
        Just("<hostnames><hostname name=\"127.0.0.0x1\"/></hostnames>".to_owned()),
        Just("<hostnames><hostname name=\"-oX.example\"/></hostnames>".to_owned()),
        Just("<hostnames><hostname name=\"A.Example.\" type=\"user\"/></hostnames>".to_owned()),
        Just("<hostnames><hostname name=\"&#x1b;]52;c;x&#x7;\"/></hostnames>".to_owned()),
        Just("<port protocol=\"tcp\" portid=\"+80\"><state state=\"open\"/></port>".to_owned()),
        Just("<port protocol=\"tcp\" portid=\" 080\"><state state=\"open\"/></port>".to_owned()),
        Just("<host starttime=\"9223372036854775807\">".to_owned()),
        Just("<host endtime=\"-9223372036854775808\">".to_owned()),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, ..ProptestConfig::default() })]

    /// Whatever a scan holds, what the store calls validated or an address
    /// passes the validators again and is in canonical form.
    #[test]
    fn stored_identifiers_are_canonical(
        parts in proptest::collection::vec(prop_oneof![scanish(), hostile()], 0..30)
    ) {
        let doc = parts.concat();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let s = store().await;
            if s.import_bytes("p", doc.clone().into_bytes()).await.is_err() {
                return Ok(());
            }
            for h in s.hosts().await.unwrap() {
                for a in &h.addresses {
                    prop_assert_eq!(validate::ip(&a.to_string()), Ok(*a));
                }
                for n in h.hostnames.iter().filter(|n| n.validated) {
                    prop_assert_eq!(validate::hostname(&n.name), Ok(n.name.clone()));
                }
            }
            // Importing the same bytes again changes nothing.
            prop_assert!(matches!(
                s.import_bytes("p", doc.into_bytes()).await,
                Ok(ImportOutcome::Duplicate(_))
            ));
            Ok(())
        })?;
    }

    /// Accepted values are safe as argv elements and canonical.
    #[test]
    fn validators_accept_only_canonical_safe_text(s in "[ -~\u{80}-\u{10ffff}]{0,24}|[0-9a-fA-FxX.:%-]{0,24}") {
        if let Ok(name) = validate::hostname(&s) {
            prop_assert!(!name.starts_with('-'));
            prop_assert!(name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.'));
            prop_assert!(name.split('.').all(|l| !l.is_empty() && !l.starts_with('-') && !l.ends_with('-')));
            prop_assert!(name.parse::<IpAddr>().is_err());
            prop_assert_eq!(validate::hostname(&name), Ok(name.clone()));
        }
        if let Ok(addr) = validate::ip(&s) {
            prop_assert!(!s.starts_with('-'));
            prop_assert!(!s.contains(['%', ' ', '[']));
            prop_assert_eq!(validate::ip(&addr.to_string()), Ok(addr));
        }
        if let Ok(p) = validate::port_str(&s) {
            prop_assert_eq!(p.to_string(), s);
        }
    }
}
