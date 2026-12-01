//! L1/L4 asset store tests: imports that explain themselves (what was
//! dropped, wrong files, cut files), job imports and script merging.
#![allow(clippy::unwrap_used, clippy::expect_used)] // test code: failures should be loud

use super::*;
use crate::jobs::JobId;

const SCAN1_XML: &[u8] = include_bytes!("../../tests/fixtures/assets/scan1.xml");

async fn store() -> AssetStore {
    AssetStore::open_in_memory(AssetOptions::default())
        .await
        .unwrap()
}

fn imported(o: ImportOutcome) -> ImportRecord {
    match o {
        ImportOutcome::Imported(r) => r,
        ImportOutcome::Duplicate(r) => panic!("unexpected duplicate of import {:?}", r.id),
    }
}

fn doc(hosts: &str) -> Vec<u8> {
    format!(r#"<?xml version="1.0"?><nmaprun args="nmap x" start="100">{hosts}</nmaprun>"#)
        .into_bytes()
}

/// QA-190 (a): a scan with only down hosts, or none, says `0 hosts up`.
#[tokio::test]
async fn down_and_empty_scans_count_no_host_up() {
    let s = store().await;
    let down = doc(r#"<host><status state="down"/><address addr="192.0.2.1"/></host>"#);
    let r = imported(s.import_bytes("down.xml", down).await.unwrap());
    assert_eq!(r.counts.hosts_down, 1);
    assert_eq!(r.counts.hosts_up(), 0);
    let r = imported(s.import_bytes("empty.xml", doc("")).await.unwrap());
    assert_eq!(r.counts.hosts_up(), 0);
    assert!(!r.counts.dropped_any());
}

/// QA-190 (b)-(d): hosts without a usable address, bad ports and scoped
/// IPv6 hosts are counted, and the rest still imports.
#[tokio::test]
async fn skipped_hosts_and_ports_are_counted() {
    let s = store().await;
    let bytes = doc(concat!(
        r#"<host><status state="up"/><ports><port protocol="tcp" portid="22"><state state="open"/></port></ports></host>"#,
        r#"<host><status state="up"/><address addr="not an ip"/></host>"#,
        r#"<host><status state="up"/><address addr="fe80::1%eth0" addrtype="ipv6"/><address addr="02:00:00:00:00:01" addrtype="mac"/></host>"#,
        r#"<host><status state="up"/><address addr="192.0.2.7"/><ports>"#,
        r#"<port protocol="tcp" portid="22"><state state="open"/></port>"#,
        r#"<port protocol="tcp" portid="99999"><state state="open"/></port>"#,
        r#"<port protocol="tcp" portid="abc"><state state="open"/></port>"#,
        r#"<port protocol="tcp" portid="0"><state state="open"/></port>"#,
        r#"<port protocol="icmp" portid="7"><state state="open"/></port>"#,
        r#"</ports></host>"#,
    ));
    let r = imported(s.import_bytes("odd.xml", bytes).await.unwrap());
    let c = r.counts;
    assert_eq!((c.hosts_new, c.services_new), (1, 1));
    assert_eq!(c.hosts_unaddressed, 2, "no address, `not an ip`");
    assert_eq!(c.hosts_zoned, 1, "fe80::1%eth0");
    assert_eq!(c.ports_skipped, 4, "99999, abc, 0, icmp");
    assert!(c.dropped_any());
    // Stored: the Imports list reads the same counts back.
    assert_eq!(s.imports().await.unwrap()[0].counts, c);
}

/// QA-191: wrong files are named, with what to import instead.
#[tokio::test]
async fn wrong_files_say_what_they_are() {
    let s = store().await;
    let cases: [(&[u8], &str); 5] = [
        (
            b"# Nmap 7.94 scan initiated x as: nmap -oN y 192.0.2.1\nNmap scan report for 192.0.2.1\nHost is up.\n",
            "this is nmap's normal output · import the .xml (-oX/-oA)",
        ),
        (b"{\"a\":1}", "this is a JSON file"),
        (b"", "the file is empty"),
        (b"\x7fELF\x02\x01\x01\0\0\0", "this is not a text file"),
        (b"hello", "not a scan file"),
    ];
    for (bytes, want) in cases {
        let e = s.import_bytes("f", bytes.to_vec()).await.unwrap_err();
        assert!(e.to_string().starts_with(want), "{e}");
    }
    assert!(s.imports().await.unwrap().is_empty());
}

/// QA-191: a UTF-16 XML (PowerShell `>`) imports; its hash is the
/// file's, so the same file again is a duplicate.
#[tokio::test]
async fn utf16_xml_imports() {
    let s = store().await;
    let text = String::from_utf8(SCAN1_XML.to_vec()).unwrap();
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    let r = imported(s.import_bytes("ps.xml", bytes.clone()).await.unwrap());
    assert_eq!(r.counts.hosts_new, 3);
    assert!(matches!(
        s.import_bytes("ps.xml", bytes).await.unwrap(),
        ImportOutcome::Duplicate(_)
    ));
}

/// QA-184: a scan cut short says so (both at a tag and mid-tag); sizes
/// are in MiB; OS errors are plain words.
#[tokio::test]
async fn refusals_explain_themselves() {
    let s = store().await;
    for cut in [SCAN1_XML.len() / 2, SCAN1_XML.len() - 3] {
        let e = s
            .import_bytes("cut.xml", SCAN1_XML[..cut].to_vec())
            .await
            .unwrap_err();
        let text = e.to_string();
        assert!(text.starts_with("the scan file ends early · "), "{text}");
        assert!(text.ends_with("nothing was imported"), "{text}");
    }
    let e = AssetsError::TooLarge {
        size: 419_431_857,
        max: MAX_IMPORT_BYTES,
    };
    assert_eq!(
        e.to_string(),
        "scan file is too large · 400.0 MiB (the limit is 256 MiB)"
    );
    let e = s.import_file("/nonexistent/x.xml").await.unwrap_err();
    assert_eq!(e.to_string(), "no such file · /nonexistent/x.xml");
    let io = AssetsError::Io {
        path: "/x/y.xml".into(),
        source: std::io::Error::from(std::io::ErrorKind::PermissionDenied),
    };
    assert_eq!(io.to_string(), "permission denied · /x/y.xml");
}

/// L1: a job's output imports as `job #N nmap` with the job's command
/// line; the same bytes again are a no-op.
#[tokio::test]
async fn job_output_imports_under_the_job_name() {
    let s = store().await;
    let r = imported(
        s.import_job_output(
            JobId(7),
            "nmap -sV 192.0.2.10".to_owned(),
            SCAN1_XML.to_vec(),
        )
        .await
        .unwrap(),
    );
    assert_eq!(r.file_name, "job #7 nmap");
    assert_eq!(r.nmap_args.as_deref(), Some("nmap -sV 192.0.2.10"));
    assert_eq!(r.counts.hosts_new, 3);
    let again = s
        .import_job_output(
            JobId(8),
            "nmap -sV 192.0.2.10".to_owned(),
            SCAN1_XML.to_vec(),
        )
        .await
        .unwrap();
    assert!(matches!(again, ImportOutcome::Duplicate(ref d) if d.id == r.id));
    // An empty command keeps the scan's own.
    let other = SCAN1_XML
        .iter()
        .copied()
        .chain(*b"\n<!-- x -->")
        .collect::<Vec<u8>>();
    let r = imported(
        s.import_job_output(JobId(9), String::new(), other)
            .await
            .unwrap(),
    );
    assert!(r.nmap_args.unwrap().contains("-oA scan1"));
}

/// L1: an NSE run's scripts merge into what the service has (by id),
/// a port-table name does not replace a probed one and `ssl` is kept.
#[tokio::test]
async fn nse_runs_merge_scripts_and_keep_the_tunnel() {
    let s = store().await;
    imported(
        s.import_bytes("scan1.xml", SCAN1_XML.to_vec())
            .await
            .unwrap(),
    );
    let nse = doc(concat!(
        r#"<host starttime="1893456000"><status state="up"/><address addr="192.0.2.10"/><ports>"#,
        r#"<port protocol="tcp" portid="22"><state state="open"/><service name="ssh" method="table" conf="3"/>"#,
        r#"<script id="ssh2-enum-algos" output="kex"/><script id="ssh-hostkey" output="new key"/></port>"#,
        r#"<port protocol="tcp" portid="443"><state state="open"/><service name="https" method="table" conf="3"/>"#,
        r#"<script id="ssl-cert" output="CN=x"/></port>"#,
        r#"</ports><hostscript><script id="smb-os" output="y"/></hostscript></host>"#,
    ));
    imported(
        s.import_job_output(JobId(1), "nmap --script x".into(), nse)
            .await
            .unwrap(),
    );
    let host = s
        .hosts()
        .await
        .unwrap()
        .into_iter()
        .find(|h| h.label() == "192.0.2.10")
        .unwrap();
    let svcs = s.services(Some(host.id)).await.unwrap();
    let ssh = svcs.iter().find(|v| v.port == 22).unwrap();
    let ids: Vec<&str> = ssh.scripts.iter().map(|x| x.id.as_str()).collect();
    assert_eq!(ids, ["ssh-hostkey", "ssh2-enum-algos"]);
    assert_eq!(ssh.scripts[0].output, "new key", "the newer run wins");
    assert_eq!(ssh.product.as_deref(), Some("OpenSSH"), "no -sV: kept");
    let tls = svcs.iter().find(|v| v.port == 443).unwrap();
    assert_eq!(tls.name.as_deref(), Some("http"), "a table name never wins");
    assert_eq!(tls.tunnel, Some(Tunnel::Ssl));
    assert_eq!(tls.scripts.len(), 1);
    let hs: Vec<&str> = host.scripts.iter().map(|x| x.id.as_str()).collect();
    assert_eq!(hs, ["clock-skew", "smb-os"]);
}

/// QA-176: URLs sort naturally.
#[test]
fn urls_sort_naturally() {
    let mut v = vec!["/p10", "/p2", "/p1", "/p100", "/p02", "/a", "/p"];
    v.sort_by(|a, b| natural_cmp(a, b));
    assert_eq!(v, ["/a", "/p", "/p1", "/p2", "/p02", "/p10", "/p100"]);
    assert_eq!(
        natural_cmp("http://h/x9", "http://h/x10"),
        std::cmp::Ordering::Less
    );
    assert_eq!(natural_cmp("", ""), std::cmp::Ordering::Equal);
    // Huge digit runs never overflow.
    let a = format!("/{}", "9".repeat(400));
    let b = format!("/1{}", "0".repeat(400));
    assert_eq!(natural_cmp(&a, &b), std::cmp::Ordering::Less);
}

/// QA (L1): a file's own `args` carrying NSE credentials is stored
/// masked, like a job's command line.
#[tokio::test]
async fn file_import_masks_script_arg_secrets() {
    let s = store().await;
    let xml = br#"<?xml version="1.0"?><nmaprun args="nmap --script smb-enum-shares --script-args smbuser=admin,smbpass=Hunter2Zq 192.0.2.10" start="100"><host><status state="up"/><address addr="192.0.2.10"/></host></nmaprun>"#;
    let r = imported(s.import_bytes("s.xml", xml.to_vec()).await.unwrap());
    let args = r.nmap_args.unwrap();
    assert!(!args.contains("Hunter2Zq"), "{args}");
    assert!(args.contains("smbuser=admin,smbpass=«redacted»"), "{args}");
    let back = s.imports().await.unwrap();
    assert!(back
        .iter()
        .all(|i| !i.nmap_args.as_deref().unwrap_or("").contains("Hunter2Zq")));
}

/// QA-200: shell-quoted lists and key names outside the old deny-list
/// (`pwd`, `authpass`, `*.passvar`) are masked in `imports.nmap_args`.
#[tokio::test]
async fn file_import_masks_quoted_and_unlisted_secret_keys() {
    let s = store().await;
    let xml = br#"<?xml version="1.0"?><nmaprun args="nmap --script-args &apos;user=root,pwd=QAKnZ1,http-aspnet-debug.path=/x,authpass=QAKrZ2,http-form-brute.passvar=QApvZ3&apos; 192.0.2.10" start="100"><host><status state="up"/><address addr="192.0.2.10"/></host></nmaprun>"#;
    let r = imported(s.import_bytes("q.xml", xml.to_vec()).await.unwrap());
    let args = r.nmap_args.unwrap();
    for c in ["QAKnZ1", "QAKrZ2", "QApvZ3"] {
        assert!(!args.contains(c), "{args}");
    }
    assert!(args.contains("user=root,pwd=«redacted»"), "{args}");
    assert!(args.contains("http-aspnet-debug.path=/x"), "{args}");
}

/// QA (L1): a script-only run (no `<service>` at all) keeps the
/// service's name, product and tunnel; an older run only adds scripts it
/// does not know and never replaces the newer output.
#[tokio::test]
async fn script_only_and_older_runs_do_not_wipe_services() {
    let s = store().await;
    let base = doc(concat!(
        r#"<host starttime="2000"><status state="up"/><address addr="192.0.2.20"/><ports>"#,
        r#"<port protocol="tcp" portid="443"><state state="open"/>"#,
        r#"<service name="http" product="nginx" version="1.25" tunnel="ssl" method="probed" conf="10"/>"#,
        r#"<script id="http-title" output="new title"/></port></ports></host>"#,
    ));
    imported(s.import_bytes("base.xml", base).await.unwrap());
    let script_only = doc(concat!(
        r#"<host starttime="3000"><status state="up"/><address addr="192.0.2.20"/><ports>"#,
        r#"<port protocol="tcp" portid="443"><state state="open"/>"#,
        r#"<script id="ssl-enum-ciphers" output="TLSv1.2"/></port></ports></host>"#,
    ));
    imported(
        s.import_job_output(
            JobId(3),
            "nmap --script ssl-enum-ciphers".into(),
            script_only,
        )
        .await
        .unwrap(),
    );
    // Older than both: fills nothing it knows, adds an unknown script.
    let older = doc(concat!(
        r#"<host starttime="1000"><status state="up"/><address addr="192.0.2.20"/><ports>"#,
        r#"<port protocol="tcp" portid="443"><state state="open"/>"#,
        r#"<service name="https" method="table" conf="3"/>"#,
        r#"<script id="http-title" output="old title"/><script id="http-headers" output="h"/></port></ports></host>"#,
    ));
    imported(s.import_bytes("older.xml", older).await.unwrap());
    let svc = s
        .services(None)
        .await
        .unwrap()
        .into_iter()
        .find(|v| v.port == 443)
        .unwrap();
    assert_eq!(svc.name.as_deref(), Some("http"));
    assert_eq!(svc.product.as_deref(), Some("nginx"));
    assert_eq!(svc.version.as_deref(), Some("1.25"));
    assert_eq!(svc.tunnel, Some(Tunnel::Ssl));
    let ids: Vec<(&str, &str)> = svc
        .scripts
        .iter()
        .map(|x| (x.id.as_str(), x.output.as_str()))
        .collect();
    assert_eq!(
        ids,
        [
            ("http-title", "new title"),
            ("ssl-enum-ciphers", "TLSv1.2"),
            ("http-headers", "h")
        ]
    );
}

/// QA (L1): distinct script ids from many imports stay capped per
/// service (each import is capped by the parser, the merge was not).
#[tokio::test]
async fn merged_scripts_stay_capped() {
    let s = store().await;
    for round in 0..3 {
        let scripts: String = (0..200)
            .map(|i| format!(r#"<script id="s{round}-{i}" output="x"/>"#))
            .collect();
        let xml = doc(&format!(
            r#"<host starttime="{}"><status state="up"/><address addr="192.0.2.30"/><ports><port protocol="tcp" portid="80"><state state="open"/>{scripts}</port></ports></host>"#,
            1000 + round
        ));
        imported(s.import_bytes(format!("r{round}.xml"), xml).await.unwrap());
    }
    let svc = s.services(None).await.unwrap().pop().unwrap();
    assert_eq!(svc.scripts.len(), super::store::MAX_MERGED_SCRIPTS);
}

/// QA (L1): jobs finishing at once import into the same host without a
/// busy error or a lost update.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_job_imports_into_one_host() {
    let s = store().await;
    let tasks: Vec<_> = (0..8u16)
        .map(|i| {
            let s = s.clone();
            let bytes = doc(&format!(
                r#"<host starttime="{}"><status state="up"/><address addr="192.0.2.40"/><ports><port protocol="tcp" portid="{}"><state state="open"/><service name="x" method="probed"/><script id="sc{i}" output="o"/></port></ports></host>"#,
                100 + u32::from(i),
                1000 + i
            ));
            tokio::spawn(async move {
                s.import_job_output(JobId(i64::from(i)), format!("nmap -p {i}"), bytes)
                    .await
            })
        })
        .collect();
    for t in tasks {
        imported(t.await.unwrap().unwrap());
    }
    assert_eq!(s.hosts().await.unwrap().len(), 1);
    assert_eq!(s.services(None).await.unwrap().len(), 8);
    assert_eq!(s.imports().await.unwrap().len(), 8);
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(256))]

    /// QA (L4): sniffing, UTF-16 decoding and format detection never
    /// panic, whatever the bytes (odd lengths, lone surrogates, BOMs).
    #[test]
    fn sniff_and_decode_never_panic(
        bytes in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..512),
        lead in proptest::sample::select(vec![
            &b""[..], b"\xFF\xFE", b"\xFE\xFF", b"\xEF\xBB\xBF", b"<\0", b"\0<", b"\xFF\xFE\0\0",
        ]),
    ) {
        let mut all = lead.to_vec();
        all.extend(&bytes);
        let _ = super::sniff::sniff(&all);
        let _ = detect_format(&all);
        for be in [false, true] {
            if let Some(t) = super::sniff::decode_utf16(&all, be) {
                let bom = '\u{feff}';
                proptest::prop_assert!(!t.starts_with(bom));
            } else {
                proptest::prop_assert!(all.len() % 2 == 1);
            }
        }
    }

    /// QA (L4): `natural_cmp` is a total order (Rust's sort may panic on
    /// one that is not), so the URL list can never panic on sorting.
    #[test]
    fn natural_cmp_is_a_total_order(
        a in "[a/0-9]{0,8}", b in "[a/0-9]{0,8}", c in "[a/0-9]{0,8}",
        mut v in proptest::collection::vec("[ab/0-9]{0,6}", 0..40),
    ) {
        use std::cmp::Ordering::*;
        proptest::prop_assert_eq!(natural_cmp(&a, &b), natural_cmp(&b, &a).reverse());
        proptest::prop_assert_eq!(natural_cmp(&a, &b) == Equal, a == b);
        if natural_cmp(&a, &b) != Greater && natural_cmp(&b, &c) != Greater {
            proptest::prop_assert!(natural_cmp(&a, &c) != Greater);
        }
        v.sort_by(|x, y| natural_cmp(x, y));
        proptest::prop_assert!(v.windows(2).all(|w| natural_cmp(&w[0], &w[1]) != Greater));
    }
}
