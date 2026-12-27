//! The remote tree end to end: nxc output → parser → job results → the
//! store in the engagement DB → the reads the Map draws from; and the
//! browse gate.
#![allow(clippy::unwrap_used, clippy::expect_used)] // test code: failures should be loud

use std::path::Path;

use proptest::prelude::*;

use super::browse::{
    self, Account, Confirmed, Env, Grants, Login, Needs, Place, Refusal, Request, What,
};
use super::store::{self, Filter};
use super::*;
use crate::assets::{
    AssetOptions, AssetStore, FinishedJob, Host, RemoveTarget, Service, ServiceId, StoredBlob,
};
use crate::creds::{CredKind, CredentialId, CredentialRef, Secret};
use crate::jobs::{JobId, JobState, JobSummary};
use crate::tools::{
    parse_nxc_smb, AlwaysAllow, AlwaysConfirm, Decision, Discovery, NxcDir, TargetPolicy, Tool,
};

const FIXTURE: &str = include_str!("../../tests/data/map-sources/fs01.nxc.txt");
const HOST: &str = "127.0.0.3";

/// A store with one host (127.0.0.3) and its SMB service.
async fn seeded() -> (AssetStore, Host, Service) {
    let s = AssetStore::open_in_memory(AssetOptions::default())
        .await
        .unwrap();
    let gnmap = b"# Nmap 7.94 scan initiated as: nmap -oG - 127.0.0.3\n\
        Host: 127.0.0.3 (fs01.corp.localhost)\tStatus: Up\n\
        Host: 127.0.0.3 (fs01.corp.localhost)\tPorts: 445/open/tcp//microsoft-ds///\n";
    s.import_bytes("fs01.gnmap", gnmap.to_vec()).await.unwrap();
    let host = s.hosts().await.unwrap().remove(0);
    let service = s
        .services(Some(host.id))
        .await
        .unwrap()
        .into_iter()
        .find(|x| x.port == 445)
        .unwrap();
    (s, host, service)
}

fn summary(service: &Service) -> JobSummary {
    JobSummary {
        id: JobId(0),
        action_id: browse::DIR_ACTION.to_owned(),
        action_version: 1,
        label: "nxc".to_owned(),
        tool: "nxc".to_owned(),
        target: HOST.to_owned(),
        hosts: vec![HOST.to_owned()],
        state: JobState::Queued,
        queued: std::time::SystemTime::now(),
        started: None,
        ended: None,
        exit_code: None,
        signal: None,
        timed_out: false,
        display_command: "nxc".to_owned(),
        scope_decision: Decision::Allowed,
        scope_override: None,
        results: 0,
        truncated: false,
        error: None,
        lines: 0,
        host_id: Some(service.host_id),
        service_id: Some(service.id),
        rerunnable: false,
        urls: None,
        import: None,
    }
}

/// Stores a finished job of `service` with `parsed`, as the job manager
/// does.
async fn finish(s: &AssetStore, service: &Service, parsed: Vec<Discovery>, at_us: i64) -> JobId {
    let id = s
        .insert_job(summary(service), Vec::new(), None)
        .await
        .unwrap();
    s.finish_job(
        id,
        FinishedJob {
            state: JobState::Done,
            ended_us: at_us,
            exit_code: Some(0),
            signal: None,
            timed_out: false,
            cancelled: false,
            error: None,
            output: StoredBlob::default(),
            transcript: StoredBlob::default(),
            parsed,
            truncated: false,
        },
    )
    .await
    .unwrap();
    id
}

/// The fixture's runs: `(header, output)`.
fn runs() -> Vec<(String, String)> {
    FIXTURE
        .split("#! run ")
        .skip(1)
        .map(|r| {
            let (head, body) = r.split_once('\n').unwrap();
            (head.to_owned(), body.to_owned())
        })
        .collect()
}

fn field<'a>(head: &'a str, key: &str) -> Option<&'a str> {
    // `dir=` is last and may hold spaces.
    if key == "dir" {
        return head.split_once(" dir=").map(|(_, d)| d);
    }
    head.split(' ')
        .find_map(|kv| kv.strip_prefix(key)?.strip_prefix('='))
}

/// Plays every run of the fixture into the store in time order, through
/// the real parsers and the job-result path.
async fn play(s: &AssetStore, service: &Service) {
    let mut all = runs();
    all.sort_by_key(|(h, _)| field(h, "at").unwrap().parse::<i64>().unwrap());
    for (head, body) in all {
        let at_us = field(&head, "at").unwrap().parse::<i64>().unwrap() * 1_000_000;
        let parsed = if head.starts_with("shares") {
            crate::tools::Nxc.into_discoveries(&crate::tools::ToolResult::Nxc(
                parse_nxc_smb(body.as_bytes()).unwrap(),
            ))
        } else {
            let dir = field(&head, "dir").unwrap();
            let tool = NxcDir {
                host: HOST.to_owned(),
                port: 445,
                share: field(&head, "share").unwrap().to_owned(),
                dir: if dir.is_empty() {
                    Vec::new()
                } else {
                    dir.split('\\').map(str::to_owned).collect()
                },
                identity: Some("corp.localhost\\svc_backup".to_owned()),
            };
            tool.into_discoveries(&tool.parse(body.as_bytes()).unwrap())
        };
        assert!(!parsed.is_empty(), "{head}");
        finish(s, service, parsed, at_us).await;
    }
}

fn names(nodes: &[Node]) -> Vec<&str> {
    nodes.iter().map(|n| n.name.as_str()).collect()
}

async fn child(s: &AssetStore, root: &Root, dir: &[&str]) -> Node {
    let dir: Vec<String> = dir.iter().map(|d| (*d).to_owned()).collect();
    let id = s.rtree_resolve(root.id, dir).await.unwrap().unwrap();
    s.rtree_node(id).await.unwrap().unwrap()
}

#[tokio::test]
async fn the_fixture_becomes_shares_folders_marks_and_flat_answers() {
    let (s, _host, service) = seeded().await;
    play(&s, &service).await;
    let roots = s.rtree_roots(Some(service.id)).await.unwrap();
    // The Type column of current nxc is read: names, access, type, remark.
    let got: Vec<(&str, bool, bool, Option<&str>)> = roots
        .iter()
        .map(|r| {
            let a = r.access.first().unwrap();
            (r.name.as_str(), a.read, a.write, r.share_type.as_deref())
        })
        .collect();
    assert_eq!(
        got,
        [
            ("ADMIN$", false, false, Some("DISK")),
            ("C$", false, false, Some("DISK")),
            ("Finance$", true, false, Some("DISK")),
            ("IPC$", true, false, Some("IPC")),
            ("IT", true, true, Some("DISK")),
            ("Public", true, true, Some("DISK")),
            ("Scans", true, false, Some("DISK")),
            ("wwwroot$", true, false, Some("DISK")),
        ]
    );
    let fin = roots.iter().find(|r| r.name == "Finance$").unwrap();
    assert_eq!(fin.remark.as_deref(), Some("Finance department"));
    assert_eq!(fin.access[0].identity, "corp.localhost\\svc_backup");

    // The share's top: folders first, then files; who listed it and when.
    let top = s.rtree_children(fin.top, 0, 100).await.unwrap();
    assert_eq!(
        names(&top),
        [
            "Backups",
            "Invoices",
            "Payroll",
            "Reports",
            "budget_2027_draft.xlsx",
            "desktop.ini"
        ]
    );
    let top_node = s.rtree_node(fin.top).await.unwrap().unwrap();
    let listed = top_node.listed.unwrap();
    assert_eq!(listed.tool, "nxc --dir");
    assert_eq!(
        listed.identity.as_deref(),
        Some("corp.localhost\\svc_backup")
    );
    assert_eq!(listed.outcome, Outcome::Complete);
    assert!(listed.job.is_some());

    // `Backups` was listed twice: the second run marks + − ~.
    let backups = child(&s, fin, &["Backups"]).await;
    let kids = s.rtree_children(backups.id, 0, 100).await.unwrap();
    let marks: Vec<(&str, Option<Change>)> =
        kids.iter().map(|n| (n.name.as_str(), n.change)).collect();
    assert_eq!(
        marks,
        [
            ("2025", None),
            ("2026", Some(Change::Changed)),
            ("ERP_2026-12-07.bak", Some(Change::Gone)),
            ("ERP_2026-12-14.bak", None),
            ("ERP_2026-12-21.bak", Some(Change::New)),
            ("finance-vault.kdbx", None),
            ("restore-notes.txt", Some(Change::Changed)),
        ]
    );
    let notes = kids.iter().find(|n| n.name == "restore-notes.txt").unwrap();
    assert_eq!((notes.was_size, notes.size), (Some(1228), Some(1935)));
    assert_eq!(
        kids.iter()
            .find(|n| n.name.ends_with(".kdbx"))
            .unwrap()
            .interest,
        Some(interest::Interest::Creds)
    );
    // First and last seen name the listing (tool, account, when).
    let first = notes.first_seen.as_ref().unwrap();
    let last = notes.last_seen.as_ref().unwrap();
    assert!(first.at_us < last.at_us);
    assert_eq!(last.tool, "nxc --dir");

    // A refused folder keeps its error and is not "empty".
    let payroll = child(&s, fin, &["Payroll"]).await;
    assert_eq!(payroll.denied.as_deref(), Some("STATUS_ACCESS_DENIED"));
    assert!(payroll.listed.is_none());

    // Flat answers, from the store only.
    let changed = s.rtree_flat(Filter::Changed(fin.id), 100).await.unwrap();
    assert!(changed.len() >= 4, "{}", changed.len());
    assert!(changed.iter().all(|h| h.node.change.is_some()));
    let gone = changed
        .iter()
        .find(|h| h.node.name == "ERP_2026-12-07.bak")
        .unwrap();
    assert_eq!(gone.dir, ["Backups"]);
    assert_eq!(gone.root_name, "Finance$");
    let interesting = s
        .rtree_flat(Filter::Interesting(fin.id), 100)
        .await
        .unwrap();
    assert!(interesting
        .iter()
        .any(|h| h.node.name == "finance-vault.kdbx"));
    assert_eq!(fin.interesting, interesting.len() as u64);
    let unopened = s.rtree_flat(Filter::NotOpened(fin.id), 100).await.unwrap();
    assert!(unopened.iter().all(|h| h.node.kind == EntryKind::Dir));
    assert_eq!(fin.unopened, unopened.len() as u64);
    assert_eq!(fin.changed, changed.len() as u64);

    // Find runs across every listed share and is case-blind.
    let hits = s
        .rtree_flat(Filter::Find("ERP_".into()), 100)
        .await
        .unwrap();
    assert!(hits.len() >= 5);
    assert!(hits
        .iter()
        .all(|h| h.node.name.to_lowercase().contains("erp_")));
    assert!(hits.iter().any(|h| h.dir == ["Backups", "2026"]));
    let none = s
        .rtree_flat(Filter::Find("100%_".into()), 100)
        .await
        .unwrap();
    assert!(none.is_empty());
    assert!(s
        .rtree_flat(Filter::Find(String::new()), 100)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn a_listing_for_another_host_or_port_is_not_filed() {
    let (s, _host, service) = seeded().await;
    let filed = |host: &str, port: u16| {
        Discovery::RemoteListing(Box::new(Filed {
            host: host.to_owned(),
            port,
            tree: RootKind::SmbShare,
            root: "S".to_owned(),
            listing: Listing {
                tool: "t".into(),
                entries: vec![entry("a", EntryKind::File, 1, 1)],
                ..Listing::default()
            },
        }))
    };
    finish(
        &s,
        &service,
        vec![filed("127.0.0.9", 445), filed(HOST, 139)],
        5,
    )
    .await;
    assert!(s.rtree_roots(None).await.unwrap().is_empty());
    finish(&s, &service, vec![filed(HOST, 445)], 6).await;
    assert_eq!(s.rtree_roots(None).await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_download_is_recorded_on_its_node_and_a_bad_one_is_refused() {
    let (s, _host, service) = seeded().await;
    play(&s, &service).await;
    let d = |path: &[&str], sha: &str| {
        Discovery::Download(Box::new(Downloaded {
            host: HOST.to_owned(),
            port: 445,
            tree: RootKind::SmbShare,
            root: "Finance$".to_owned(),
            path: path.iter().map(|p| (*p).to_owned()).collect(),
            identity: Some("corp.localhost\\svc_backup".to_owned()),
            sha256: sha.to_owned(),
            len: 39_102,
            file: "127.0.0.3/Finance$/Backups/finance-vault.kdbx".to_owned(),
        }))
    };
    let sha = "ab".repeat(32);
    finish(
        &s,
        &service,
        vec![
            d(&["Backups", "finance-vault.kdbx"], &sha),
            d(&["Backups", "..", "x"], &sha),
            d(&["Backups", "x"], "not a hash"),
        ],
        9_000_000_000_000,
    )
    .await;
    let roots = s.rtree_roots(Some(service.id)).await.unwrap();
    let fin = roots.iter().find(|r| r.name == "Finance$").unwrap();
    let node = child(&s, fin, &["Backups", "finance-vault.kdbx"]).await;
    let got = node.download.unwrap();
    assert_eq!((got.sha256.as_str(), got.len), (sha.as_str(), 39_102));
    let conn_count = s
        .rtree_flat(Filter::Find("finance-vault".into()), 10)
        .await
        .unwrap();
    assert_eq!(conn_count.len(), 1);
}

#[tokio::test]
async fn removing_the_service_takes_its_tree_and_undo_brings_it_back() {
    let (s, host, service) = seeded().await;
    play(&s, &service).await;
    let before = s.rtree_roots(None).await.unwrap();
    let nodes_before = s
        .rtree_flat(Filter::Find("e".into()), 2000)
        .await
        .unwrap()
        .len();
    assert!(nodes_before > 10);
    s.remove(
        vec![RemoveTarget::Host {
            asset: Some(host.id),
            names: vec![HOST.to_owned()],
        }],
        0,
    )
    .await
    .unwrap();
    assert!(s.rtree_roots(None).await.unwrap().is_empty());
    assert!(s
        .rtree_flat(Filter::Find("e".into()), 2000)
        .await
        .unwrap()
        .is_empty());
    s.restore_removed().await.unwrap().unwrap();
    assert_eq!(s.rtree_roots(None).await.unwrap(), before);
    assert_eq!(
        s.rtree_flat(Filter::Find("e".into()), 2000)
            .await
            .unwrap()
            .len(),
        nodes_before
    );
}

/// RT5: what is scanned and listed between a removal and its undo gets
/// the removed rows' ids; the undo brings everything back beside it.
#[tokio::test]
async fn undo_survives_what_was_filed_after_the_removal() {
    let (s, host, service) = seeded().await;
    play(&s, &service).await;
    let shape = |roots: Vec<Root>| -> Vec<(String, u64, u64, bool, usize)> {
        let of = |r: Root| (r.name, r.changed, r.interesting, r.listed, r.access.len());
        roots.into_iter().map(of).collect()
    };
    let before = shape(s.rtree_roots(None).await.unwrap());
    let find = || s.rtree_flat(Filter::Find("e".into()), 2000);
    let paths = |hits: Vec<Hit>| -> Vec<(String, Vec<String>, String)> {
        let mut v: Vec<_> = hits
            .into_iter()
            .map(|h| (h.root_name, h.dir, h.node.name))
            .collect();
        v.sort();
        v
    };
    let hits = paths(find().await.unwrap());
    let gone = RemoveTarget::Host {
        asset: Some(host.id),
        names: vec![HOST.to_owned()],
    };
    s.remove(vec![gone], 0).await.unwrap();

    let scan = b"# Nmap 7.94 scan initiated as: nmap -oG - 127.0.0.4\n\
        Host: 127.0.0.4 ()\tStatus: Up\n\
        Host: 127.0.0.4 ()\tPorts: 445/open/tcp//microsoft-ds///\n";
    s.import_bytes("b.gnmap", scan.to_vec()).await.unwrap();
    let other = s.services(None).await.unwrap().remove(0);
    assert_eq!(
        (other.host_id, other.id),
        (host.id, service.id),
        "ids reused"
    );
    let l = listing(
        &[],
        "a",
        Outcome::Complete,
        vec![entry("x", EntryKind::Dir, 1, 1)],
    );
    s.rtree_apply(other.id, RootKind::SmbShare, "IT".into(), l, None, 9)
        .await
        .unwrap()
        .unwrap();

    s.restore_removed().await.unwrap().unwrap();
    let hosts = s.hosts().await.unwrap();
    assert_eq!(hosts.len(), 2);
    let back = hosts
        .iter()
        .find(|h| h.addresses.iter().any(|a| a.to_string() == HOST))
        .unwrap();
    let svc = s.services(Some(back.id)).await.unwrap().remove(0);
    assert_eq!(shape(s.rtree_roots(Some(svc.id)).await.unwrap()), before);
    let mine: Vec<Hit> = find()
        .await
        .unwrap()
        .into_iter()
        .filter(|h| h.service == svc.id)
        .collect();
    assert_eq!(paths(mine), hits);
    assert_eq!(s.rtree_roots(Some(other.id)).await.unwrap()[0].name, "IT");
}

fn entry(name: &str, kind: EntryKind, size: u64, mtime: i64) -> Entry {
    Entry {
        name: name.to_owned(),
        kind,
        size: Some(size),
        mtime: Some(mtime),
    }
}

/// A bare connection with the remote tree's tables and one service.
fn conn() -> rusqlite::Connection {
    let c = rusqlite::Connection::open_in_memory().unwrap();
    c.pragma_update(None, "foreign_keys", "ON").unwrap();
    c.execute_batch(
        "CREATE TABLE services (id INTEGER PRIMARY KEY); INSERT INTO services VALUES (1);",
    )
    .unwrap();
    c.execute_batch(store::SCHEMA).unwrap();
    c
}

fn listing(dir: &[&str], who: &str, outcome: Outcome, entries: Vec<Entry>) -> Listing {
    Listing {
        dir: dir.iter().map(|d| (*d).to_owned()).collect(),
        tool: "t".to_owned(),
        identity: Some(who.to_owned()),
        outcome,
        error: (!outcome.listed()).then(|| "STATUS_ACCESS_DENIED".to_owned()),
        entries,
        refused: 0,
    }
}

fn kids(c: &rusqlite::Connection, root: RootId, dir: &[&str]) -> Vec<(String, Option<Change>)> {
    let dir: Vec<String> = dir.iter().map(|d| (*d).to_owned()).collect();
    let id = store::resolve(c, root, &dir).unwrap().unwrap();
    store::children(c, id, 0, 1000)
        .unwrap()
        .into_iter()
        .map(|n| (n.name, n.change))
        .collect()
}

#[test]
fn only_a_complete_listing_by_the_same_account_marks_and_gone_stays_one_relist() {
    let c = conn();
    let root = store::ensure_root(&c, ServiceId(1), RootKind::SmbShare, "S", 1)
        .unwrap()
        .unwrap();
    let f = |n: &str, size: u64| entry(n, EntryKind::File, size, 1);
    let all = vec![f("a", 1), f("b", 1), f("c", 1)];
    // First listing: nothing is marked.
    let d = store::apply(
        &c,
        root,
        &listing(&[], "alice", Outcome::Complete, all.clone()),
        None,
        None,
        10,
    )
    .unwrap();
    assert!(d.first);
    assert!(kids(&c, root, &[]).iter().all(|(_, m)| m.is_none()));
    // A partial listing without `c`: never gone; a new name is `+`.
    let d = store::apply(
        &c,
        root,
        &listing(&[], "alice", Outcome::Partial, vec![f("a", 1), f("n", 1)]),
        None,
        None,
        20,
    )
    .unwrap();
    assert_eq!((d.new, d.gone), (1, 0));
    // A denied listing keeps the children and says why on the folder.
    store::apply(
        &c,
        root,
        &listing(&[], "alice", Outcome::Denied, Vec::new()),
        None,
        None,
        30,
    )
    .unwrap();
    assert_eq!(kids(&c, root, &[]).len(), 4);
    let top = store::node(&c, store::resolve(&c, root, &[]).unwrap().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(top.denied.as_deref(), Some("STATUS_ACCESS_DENIED"));
    // Another account sees fewer entries: no mark, nothing gone.
    let d = store::apply(
        &c,
        root,
        &listing(&[], "bob", Outcome::Complete, vec![f("a", 1)]),
        None,
        None,
        40,
    )
    .unwrap();
    assert!(d.first);
    assert_eq!((d.new, d.gone, d.changed), (0, 0, 0));
    assert_eq!(kids(&c, root, &[]).len(), 4);
    // Bob again, now with a baseline: `a` changed. What only alice ever
    // saw is not gone for bob.
    let d = store::apply(
        &c,
        root,
        &listing(&[], "bob", Outcome::Complete, vec![f("a", 2)]),
        None,
        None,
        50,
    )
    .unwrap();
    assert_eq!((d.new, d.gone, d.changed), (0, 0, 1));
    assert_eq!(kids(&c, root, &[]).len(), 4);
    // Alice looks again and they are not there: gone, for her. (No `+` or
    // `~`: the folder's baseline is bob's now.)
    let d = store::apply(
        &c,
        root,
        &listing(&[], "alice", Outcome::Complete, vec![f("a", 2)]),
        None,
        None,
        55,
    )
    .unwrap();
    assert!(d.first);
    assert_eq!((d.new, d.gone, d.changed), (0, 3, 0));
    assert_eq!(
        kids(&c, root, &[]),
        [
            ("a".to_owned(), None),
            ("b".to_owned(), Some(Change::Gone)),
            ("c".to_owned(), Some(Change::Gone)),
            ("n".to_owned(), Some(Change::Gone)),
        ]
    );
    // The next re-list: the gone rows leave the view; `b` is back as `+`.
    let d = store::apply(
        &c,
        root,
        &listing(&[], "alice", Outcome::Complete, vec![f("a", 2), f("B", 1)]),
        None,
        None,
        60,
    )
    .unwrap();
    assert_eq!((d.new, d.gone, d.changed), (1, 0, 0));
    assert_eq!(
        kids(&c, root, &[]),
        [("a".to_owned(), None), ("B".to_owned(), Some(Change::New))]
    );
}

#[test]
fn a_listing_touches_only_its_own_folder_and_a_retyped_entry_drops_its_children() {
    let c = conn();
    let root = store::ensure_root(&c, ServiceId(1), RootKind::SmbShare, "S", 1)
        .unwrap()
        .unwrap();
    let d = |n: &str| entry(n, EntryKind::Dir, 0, 1);
    let f = |n: &str| entry(n, EntryKind::File, 1, 1);
    let l = |dir: &[&str], e: Vec<Entry>| listing(dir, "a", Outcome::Complete, e);
    store::apply(&c, root, &l(&[], vec![d("x"), d("y")]), None, None, 1).unwrap();
    store::apply(&c, root, &l(&["x"], vec![f("1"), f("2")]), None, None, 2).unwrap();
    store::apply(&c, root, &l(&["y"], vec![f("3")]), None, None, 3).unwrap();
    // A deep listing makes the folders in between, unopened.
    store::apply(
        &c,
        root,
        &l(&["y", "deep", "er"], vec![f("4")]),
        None,
        None,
        4,
    )
    .unwrap();
    let before_x = kids(&c, root, &["x"]);
    store::apply(&c, root, &l(&["y"], vec![f("3"), f("5")]), None, None, 5).unwrap();
    assert_eq!(kids(&c, root, &["x"]), before_x);
    // `deep` was only named by a deeper listing: the re-list of `y` did
    // not report it, so it is gone (struck), its record kept.
    assert_eq!(
        kids(&c, root, &["y"]),
        [
            ("deep".to_owned(), Some(Change::Gone)),
            ("3".to_owned(), None),
            ("5".to_owned(), Some(Change::New)),
        ]
    );
    assert_eq!(kids(&c, root, &["y", "deep", "er"]).len(), 1);
    // `x` became a file: `+`, and its children are dropped.
    let d2 = store::apply(&c, root, &l(&[], vec![f("x"), d("y")]), None, None, 6).unwrap();
    assert_eq!(d2.new, 1);
    assert!(kids(&c, root, &["x"]).is_empty());
    // Paths.
    let deep = store::resolve(
        &c,
        root,
        &["y".into(), "deep".into(), "er".into(), "4".into()],
    )
    .unwrap()
    .unwrap();
    assert_eq!(store::path(&c, deep).unwrap(), ["y", "deep", "er", "4"]);
}

/// RT4: only a complete listing may say that a name is of another kind
/// now, and even then nothing is deleted: the folder, what was listed
/// under it and its downloads come back when it does.
#[test]
fn a_changed_kind_deletes_nothing_and_needs_a_complete_listing() {
    let c = conn();
    let root = store::ensure_root(&c, ServiceId(1), RootKind::Ftp, "/", 1)
        .unwrap()
        .unwrap();
    let put = |dir: &[&str], o, e, at| {
        store::apply(&c, root, &listing(dir, "a", o, e), None, None, at).unwrap()
    };
    let folder = || vec![entry("Payroll", EntryKind::Dir, 0, 1)];
    let forged = || vec![entry("Payroll", EntryKind::File, 1, 1)];
    put(&[], Outcome::Complete, folder(), 1);
    let inside = vec![entry("may-password.xlsx", EntryKind::File, 1, 1)];
    put(&["Payroll"], Outcome::Complete, inside, 2);
    let got = Downloaded {
        host: HOST.into(),
        port: 21,
        tree: RootKind::Ftp,
        root: "/".into(),
        path: vec!["Payroll".into(), "may-password.xlsx".into()],
        identity: None,
        sha256: "ab".repeat(32),
        len: 1,
        file: "x".into(),
    };
    store::record_download(&c, ServiceId(1), &got, None, 3)
        .unwrap()
        .unwrap();
    let find = || store::flat(&c, &Filter::Find("may-password".into()), 10).unwrap();
    assert!(find()[0].node.download.is_some());

    let d = put(&[], Outcome::Partial, forged(), 4);
    assert_eq!((d.refused, d.new), (1, 0));
    assert_eq!(kids(&c, root, &["Payroll"]).len(), 1);

    // Complete: a file now. What was in the folder is kept, not shown.
    let d = put(&[], Outcome::Complete, forged(), 5);
    assert_eq!((d.refused, d.new), (0, 1));
    assert_eq!(kids(&c, root, &[]).len(), 1);
    assert!(kids(&c, root, &["Payroll"]).is_empty());
    assert!(find().is_empty());
    let r = store::root(&c, root).unwrap().unwrap();
    assert_eq!((r.interesting, r.unopened), (0, 0));

    // A folder again: everything is back, the download with it. As often
    // as it likes, without more rows.
    put(&[], Outcome::Complete, folder(), 6);
    assert_eq!(kids(&c, root, &["Payroll"]).len(), 1);
    assert!(find()[0].node.download.is_some());
    let rows = |c: &rusqlite::Connection| -> i64 {
        c.query_row("SELECT count(*) FROM rt_nodes", [], |r| r.get(0))
            .unwrap()
    };
    let n = rows(&c);
    put(&[], Outcome::Complete, forged(), 7);
    put(&[], Outcome::Complete, folder(), 8);
    assert_eq!(rows(&c), n);
}

/// RT10: a cut evidence path would name another file, or none.
#[test]
fn a_long_evidence_path_is_stored_whole() {
    let c = conn();
    let file = format!("127.0.0.3/S/{0}/{0}/{0}/a.txt", "d".repeat(110));
    let d = Downloaded {
        host: HOST.into(),
        port: 445,
        tree: RootKind::SmbShare,
        root: "S".into(),
        path: vec!["a.txt".into()],
        identity: None,
        sha256: "ab".repeat(32),
        len: 1,
        file: file.clone(),
    };
    store::record_download(&c, ServiceId(1), &d, None, 1)
        .unwrap()
        .unwrap();
    let got: String = c
        .query_row("SELECT file FROM rt_downloads", [], |r| r.get(0))
        .unwrap();
    assert_eq!(got, file);
}

/// RT12: a folder whose names change all the time never fills up.
#[test]
fn gone_entries_do_not_use_up_the_folder() {
    let c = conn();
    c.execute_batch("BEGIN").unwrap();
    let root = store::ensure_root(&c, ServiceId(1), RootKind::SmbShare, "S", 1)
        .unwrap()
        .unwrap();
    for round in 0..4i64 {
        let e = (0..10_000)
            .map(|i| entry(&format!("r{round}-{i}"), EntryKind::File, 1, 1))
            .collect();
        let l = listing(&[], "a", Outcome::Complete, e);
        let d = store::apply(&c, root, &l, None, None, round).unwrap();
        assert_eq!(d.refused, 0, "round {round}");
    }
}

/// RT13: a timing test, so run by hand (`--ignored`).
#[test]
#[ignore = "timing"]
fn a_full_folder_relists_in_linear_time() {
    let c = conn();
    c.execute_batch("BEGIN").unwrap();
    let root = store::ensure_root(&c, ServiceId(1), RootKind::SmbShare, "S", 1)
        .unwrap()
        .unwrap();
    let time = |n: usize, dir: &str| {
        let mut e: Vec<Entry> = (0..n)
            .map(|i| entry(&format!("{i:05}"), EntryKind::File, 1, 1))
            .collect();
        let first = listing(&[dir], "a", Outcome::Complete, e.clone());
        store::apply(&c, root, &first, None, None, 1).unwrap();
        e.reverse();
        let again = listing(&[dir], "a", Outcome::Complete, e);
        let start = std::time::Instant::now();
        store::apply(&c, root, &again, None, None, 2).unwrap();
        start.elapsed()
    };
    let (small, large) = (time(5_000, "small"), time(20_000, "large"));
    assert!(large < small * 8, "{small:?} -> {large:?}");
}

#[test]
fn hostile_listings_are_refused_whole_or_by_entry_and_caps_hold() {
    let c = conn();
    let root = store::ensure_root(&c, ServiceId(1), RootKind::SmbShare, "S", 1)
        .unwrap()
        .unwrap();
    // Root names: one segment or nothing.
    for bad in ["", "a/b", "a\\b", "..", "x\ny"] {
        assert!(
            store::ensure_root(&c, ServiceId(1), RootKind::SmbShare, bad, 1)
                .unwrap()
                .is_none()
        );
    }
    // The same share in another case is the same root.
    assert_eq!(
        store::ensure_root(&c, ServiceId(1), RootKind::SmbShare, "s", 2).unwrap(),
        Some(root)
    );
    let f = |n: &str| entry(n, EntryKind::File, 1, 1);
    // A directory that is no path, or too deep.
    for dir in [vec![".."], vec!["a/b"], vec!["a"; MAX_DEPTH + 1]] {
        let d = store::apply(
            &c,
            root,
            &listing(&dir, "a", Outcome::Complete, vec![f("x")]),
            None,
            None,
            1,
        )
        .unwrap();
        assert_eq!(d.refused, 1);
    }
    assert!(kids(&c, root, &[]).is_empty());
    // Bad entries are refused one by one, and then nothing is gone.
    store::apply(
        &c,
        root,
        &listing(&[], "a", Outcome::Complete, vec![f("keep"), f("other")]),
        None,
        None,
        2,
    )
    .unwrap();
    let d = store::apply(
        &c,
        root,
        &listing(
            &[],
            "a",
            Outcome::Complete,
            vec![f("keep"), f("../evil"), f("a\0b"), f("KEEP")],
        ),
        None,
        None,
        3,
    )
    .unwrap();
    assert_eq!((d.refused, d.gone), (3, 0));
    let outcome: String = c
        .query_row(
            "SELECT outcome FROM rt_listings ORDER BY id DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(outcome, "partial");
    // Long error text and identities are cut, control characters removed.
    let mut l = listing(&[], "a", Outcome::Error, Vec::new());
    l.error = Some(format!("x\u{1b}[2J{}", "e".repeat(5000)));
    store::apply(&c, root, &l, None, None, 4).unwrap();
    let denied: String = c
        .query_row(
            "SELECT denied FROM rt_nodes WHERE parent IS NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(denied.len() <= store::MAX_TEXT && !denied.contains('\u{1b}'));
}

#[test]
fn a_stale_folder_is_one_whose_time_moved_since_it_was_listed() {
    let c = conn();
    let root = store::ensure_root(&c, ServiceId(1), RootKind::SmbShare, "S", 1)
        .unwrap()
        .unwrap();
    let l = |dir: &[&str], e: Vec<Entry>| listing(dir, "a", Outcome::Complete, e);
    store::apply(
        &c,
        root,
        &l(&[], vec![entry("d", EntryKind::Dir, 0, 5)]),
        None,
        None,
        1,
    )
    .unwrap();
    store::apply(
        &c,
        root,
        &l(&["d"], vec![entry("f", EntryKind::File, 1, 1)]),
        None,
        None,
        2,
    )
    .unwrap();
    let get = || {
        let id = store::resolve(&c, root, &["d".to_owned()])
            .unwrap()
            .unwrap();
        store::node(&c, id).unwrap().unwrap()
    };
    assert!(!get().stale());
    store::apply(
        &c,
        root,
        &l(&[], vec![entry("d", EntryKind::Dir, 0, 6)]),
        None,
        None,
        3,
    )
    .unwrap();
    let d = get();
    assert!(d.stale());
    assert_eq!(d.children, 1);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Whatever a producer hands in, the store never errors, never shrinks,
    /// never lets a partial or failed listing mark anything gone, and
    /// leaves every other folder byte for byte alone.
    #[test]
    fn arbitrary_listings_keep_the_store_sound(
        listings in proptest::collection::vec(
            (
                proptest::collection::vec("[ab]|\\.\\.|a/b", 0..3),
                prop_oneof![Just("x"), Just("y")],
                prop_oneof![
                    3 => Just(Outcome::Complete),
                    1 => Just(Outcome::Partial),
                    1 => Just(Outcome::Denied),
                    1 => Just(Outcome::Error)
                ],
                proptest::collection::vec(
                    ("[a-cA-C]{1,2}|\\.\\.|x\\\\y|\\PC{0,6}", any::<bool>(), 0u64..3, 0i64..3),
                    0..6
                ),
                0u32..2,
            ),
            1..12
        ),
    ) {
        let c = conn();
        let root = store::ensure_root(&c, ServiceId(1), RootKind::SmbShare, "S", 1).unwrap().unwrap();
        let count = |c: &rusqlite::Connection| -> i64 {
            c.query_row("SELECT count(*) FROM rt_nodes", [], |r| r.get(0)).unwrap()
        };
        let gone = |c: &rusqlite::Connection| -> i64 {
            c.query_row("SELECT count(*) FROM rt_nodes WHERE change IN (2, 4)", [], |r| r.get(0)).unwrap()
        };
        // Everything outside the folder a listing names (and the folder's
        // own row, whose listing state changes).
        let others = |c: &rusqlite::Connection, dir: Option<i64>| -> Vec<String> {
            let mut stmt = c.prepare(
                "SELECT id || '|' || name || '|' || kind || '|' || coalesce(size, '') || '|'
                     || coalesce(mtime_s, '') || '|' || change || '|' || coalesce(listed, '')
                 FROM rt_nodes WHERE parent IS NOT ?1 AND id IS NOT ?1 ORDER BY id",
            ).unwrap();
            let rows = stmt.query_map([dir], |r| r.get::<_, String>(0)).unwrap();
            rows.collect::<rusqlite::Result<_>>().unwrap()
        };
        for (at, (dir, who, outcome, entries, refused)) in listings.into_iter().enumerate() {
            let l = Listing {
                dir,
                tool: "t".into(),
                identity: Some(who.to_owned()),
                outcome,
                error: None,
                entries: entries
                    .into_iter()
                    .map(|(name, is_dir, size, mtime)| Entry {
                        name,
                        kind: if is_dir { EntryKind::Dir } else { EntryKind::File },
                        size: Some(size),
                        mtime: Some(mtime),
                    })
                    .collect(),
                refused,
            };
            let (n, g) = (count(&c), gone(&c));
            let target = store::resolve(&c, root, &l.dir).unwrap().map(|n| n.0);
            let before = others(&c, target);
            // A file that became a folder (or back) sets what was under it
            // aside: rows elsewhere change, none goes.
            let retypes = target.is_some_and(|t| {
                l.entries.iter().any(|e| {
                    let kind: Option<i64> = c
                        .query_row(
                            "SELECT kind FROM rt_nodes WHERE parent = ? AND name_key = ?",
                            rusqlite::params![t, RootKind::SmbShare.fold(&e.name)],
                            |r| r.get(0),
                        )
                        .ok();
                    kind.is_some_and(|k| k != e.kind.code())
                })
            });
            let d = store::apply(&c, root, &l, None, None, at as i64).unwrap();
            // Whatever the listing says, no row is ever deleted.
            prop_assert!(count(&c) >= n);
            if retypes && l.outcome == Outcome::Complete && l.refused == 0 && d.refused == 0 {
                continue;
            }
            if l.outcome != Outcome::Complete || l.refused > 0 || d.refused > 0 {
                prop_assert_eq!(d.gone, 0);
                // Nothing new is gone. Fewer may be: an entry that was gone
                // and is in this listing is back, refused rows or not
                // (seed 53df7beb: `b` gone, then `..` refused beside `B`).
                prop_assert!(gone(&c) <= g, "{} gone, {g} before", gone(&c));
            }
            if let Some(t) = target {
                // The folder existed: nothing outside it moved.
                prop_assert_eq!(others(&c, Some(t)), before);
            }
            // The same listing again changes nothing.
            if l.outcome == Outcome::Complete && l.refused == 0 && d.refused == 0 {
                let again = store::apply(&c, root, &l, None, None, at as i64).unwrap();
                prop_assert_eq!((again.new, again.gone, again.changed), (0, 0, 0));
            }
            // Every stored name is one valid segment.
            let mut stmt = c.prepare("SELECT name FROM rt_nodes WHERE parent IS NOT NULL").unwrap();
            let rows = stmt.query_map([], |r| r.get::<_, String>(0)).unwrap();
            for name in rows {
                prop_assert!(valid_segment(&name.unwrap(), MAX_NAME));
            }
        }
    }
}

// ---- the browse gate ----

#[derive(Debug)]
struct Deny;
impl TargetPolicy for Deny {
    fn check(&self, _: &str) -> Decision {
        Decision::Denied
    }
}

fn cred(kind: CredKind) -> CredentialRef {
    CredentialRef {
        id: CredentialId::from_bytes([7; 16]),
        label: "backup".to_owned(),
        kind,
        username: "svc_backup".to_owned(),
        domain: "CORP".to_owned(),
        key_file: None,
        hosts: Vec::new(),
        has_secret: true,
        created: String::new(),
        updated: String::new(),
    }
}

fn list(dir: &[&str]) -> What {
    What::List {
        dir: dir.iter().map(|d| (*d).to_owned()).collect(),
    }
}

fn get(path: &[&str]) -> What {
    What::Get {
        path: path.iter().map(|d| (*d).to_owned()).collect(),
        evidence_root: "/project/evidence".into(),
        max_bytes: 100,
        size: None,
    }
}

#[tokio::test]
async fn the_argv_is_exact_and_names_are_single_elements() {
    let (_s, host, service) = seeded().await;
    let grants = Grants::default();
    let sources = super::source::SourceRegistry::default();
    let env = Env {
        policy: &AlwaysAllow,
        program: Path::new("/usr/bin/nxc"),
        grants: &grants,
        sources: &sources,
    };
    let c = cred(CredKind::Password);
    let req = |account, what| Request {
        host: &host,
        service: &service,
        kind: RootKind::SmbShare,
        share: "Finance$",
        account,
        what,
    };
    let p = browse::prepare(
        &req(Account::Credential(&c), list(&["Backups", "--put-file x"])),
        &env,
    )
    .unwrap();
    assert_eq!(
        p.display_command(),
        "TZ=UTC /usr/bin/nxc smb 127.0.0.3 --port 445 -d CORP -u svc_backup -p '«cred:backup»' '--share=Finance$' '--dir=Backups\\--put-file x'"
    );
    assert_eq!(p.identity(), "corp\\svc_backup");
    let mut g = Grants::default();
    let job = p
        .job_request(Confirmed::Yes, Some(Secret::new("hunter2")), &mut g)
        .unwrap();
    assert_eq!(
        job.spec.args,
        [
            "smb",
            "127.0.0.3",
            "--port",
            "445",
            "-d",
            "CORP",
            "-u",
            "svc_backup",
            "-p",
            "{creds.file}",
            "--share=Finance$",
            "--dir=Backups\\--put-file x"
        ]
    );
    assert!(job.spec.env.contains(&("TZ".to_owned(), "UTC".to_owned())));
    assert_eq!(job.meta.secrets.len(), 1);
    assert_eq!(job.meta.secrets[0].file_args, [9]);
    assert!(job.meta.private_home && job.meta.parser.is_some());
    assert_eq!(job.meta.hosts, ["127.0.0.3"]);
    assert_eq!(job.meta.service_id, Some(service.id));

    // Null session, the share's top.
    let p = browse::prepare(&req(Account::Null, list(&[])), &env).unwrap();
    let job = p.job_request(Confirmed::Yes, None, &mut g).unwrap();
    assert_eq!(
        job.spec.args,
        [
            "smb",
            "127.0.0.3",
            "--port",
            "445",
            "-u",
            "",
            "-p",
            "",
            "--share=Finance$",
            "--dir="
        ]
    );

    // A download: the file starts with `\`, the local name is HEXE's.
    let h = cred(CredKind::NtlmHash);
    let p = browse::prepare(
        &req(Account::Credential(&h), get(&["-x", "a b.kdbx"])),
        &env,
    )
    .unwrap();
    let job = p
        .job_request(
            Confirmed::Yes,
            Some(Secret::new("aad3b435b51404eeaad3b435b51404ee")),
            &mut g,
        )
        .unwrap();
    assert_eq!(
        job.spec.args.get(8..).unwrap(),
        [
            "-H",
            "{creds.file}",
            "--share=Finance$",
            "--get-file",
            "\\-x\\a b.kdbx",
            "download.bin"
        ]
    );
    let collect = job.meta.collect.unwrap();
    assert_eq!(collect.file, "download.bin");
    assert_eq!(collect.rel, Path::new("127.0.0.3/Finance$/-x/a b.kdbx"));
    assert_eq!(collect.max_bytes, 100);
    assert!(job.meta.parser.is_none());
}

#[tokio::test]
async fn hostile_names_and_unusable_credentials_are_refused_before_anything_runs() {
    let (_s, host, service) = seeded().await;
    let grants = Grants::default();
    let sources = super::source::SourceRegistry::default();
    let env = Env {
        policy: &AlwaysAllow,
        program: Path::new("nxc"),
        grants: &grants,
        sources: &sources,
    };
    let req = |share: &'static str, what| Request {
        host: &host,
        service: &service,
        kind: RootKind::SmbShare,
        share,
        account: Account::Guest,
        what,
    };
    for share in ["", "a\\b", "a/b", "..", "x\ny", "{output_file}"] {
        assert!(matches!(
            browse::prepare(&req(share, list(&[])), &env),
            Err(Refusal::BadShare(_))
        ));
    }
    for dir in [
        vec![".."],
        vec!["a\\b"],
        vec!["a\0"],
        vec!["{creds.file}"],
        vec!["x"; MAX_DEPTH + 2],
    ] {
        assert!(
            matches!(
                browse::prepare(&req("S", list(&dir)), &env),
                Err(Refusal::BadPath(_))
            ),
            "{dir:?}"
        );
    }
    assert!(matches!(
        browse::prepare(&req("S", get(&[])), &env),
        Err(Refusal::BadPath(_))
    ));
    for kind in [CredKind::Token, CredKind::KeyFile] {
        let c = cred(kind);
        let r = Request {
            account: Account::Credential(&c),
            ..req("S", list(&[]))
        };
        assert!(matches!(
            browse::prepare(&r, &env),
            Err(Refusal::Credential(_))
        ));
    }
    let mut c = cred(CredKind::Password);
    c.username = "-x".into();
    let r = Request {
        account: Account::Credential(&c),
        ..req("S", list(&[]))
    };
    assert!(matches!(
        browse::prepare(&r, &env),
        Err(Refusal::Credential(_))
    ));
    // A service of another host.
    let mut other = service.clone();
    other.host_id = crate::assets::HostId(host.id.0 + 1);
    let r = Request {
        service: &other,
        ..req("S", list(&[]))
    };
    assert_eq!(
        browse::prepare(&r, &env).unwrap_err(),
        Refusal::ServiceNotOnHost
    );
}

#[tokio::test]
async fn scope_comes_first_then_the_grant_and_a_download_always_asks() {
    let (_s, host, service) = seeded().await;
    let mut grants = Grants::default();
    let req = |share: &'static str, what| Request {
        host: &host,
        service: &service,
        kind: RootKind::SmbShare,
        share,
        account: Account::Guest,
        what,
    };
    let sources = super::source::SourceRegistry::default();
    let prep = |policy: &dyn TargetPolicy, grants: &Grants, r: &Request<'_>| {
        browse::prepare(
            r,
            &Env {
                policy,
                program: Path::new("nxc"),
                grants,
                sources: &sources,
            },
        )
    };
    // Excluded: refused, with or without a grant.
    let finance = Place {
        host: host.id,
        address: HOST.parse().unwrap(),
        port: 445,
        kind: RootKind::SmbShare,
        root: "Finance$".into(),
    };
    grants.grant(&finance, Login::Guest);
    assert!(matches!(
        prep(&Deny, &grants, &req("Finance$", list(&[]))),
        Err(Refusal::ScopeDenied { .. })
    ));
    // Not in scope: a per-run override every time, the grant does not help
    // and is not extended.
    let p = prep(&AlwaysConfirm, &grants, &req("Finance$", list(&[]))).unwrap();
    assert_eq!(p.needs(), Needs::ScopeOverride);
    let mut none = Grants::default();
    assert_eq!(
        p.clone()
            .job_request(Confirmed::No, None, &mut none)
            .unwrap_err(),
        Refusal::NotConfirmed(Needs::ScopeOverride)
    );
    let job = p.job_request(Confirmed::Yes, None, &mut none).unwrap();
    assert!(job.meta.scope.overridden.is_some() && job.meta.scope.permits());
    assert!(none.is_empty());
    grants.clear();

    // In scope, no grant: confirm once; then the share's folders are free.
    let p = prep(&AlwaysAllow, &grants, &req("Finance$", list(&[]))).unwrap();
    assert_eq!(p.needs(), Needs::Confirm);
    assert!(p
        .clone()
        .job_request(Confirmed::No, None, &mut grants)
        .is_err());
    assert!(grants.is_empty());
    p.job_request(Confirmed::Yes, None, &mut grants).unwrap();
    let p = prep(&AlwaysAllow, &grants, &req("FINANCE$", list(&["Backups"]))).unwrap();
    assert_eq!(p.needs(), Needs::Nothing);
    p.job_request(Confirmed::No, None, &mut grants).unwrap();
    // Another share, another account, a download: each asks.
    assert_eq!(
        prep(&AlwaysAllow, &grants, &req("IT", list(&[])))
            .unwrap()
            .needs(),
        Needs::Confirm
    );
    let r = Request {
        account: Account::Null,
        ..req("Finance$", list(&[]))
    };
    assert_eq!(
        prep(&AlwaysAllow, &grants, &r).unwrap().needs(),
        Needs::Confirm
    );
    let p = prep(&AlwaysAllow, &grants, &req("Finance$", get(&["a.txt"]))).unwrap();
    assert_eq!(p.needs(), Needs::Confirm);
    let before = grants.clone();
    p.job_request(Confirmed::Yes, None, &mut grants).unwrap();
    assert_eq!(grants, before, "a download grants nothing");
    // Leaving the host drops the grant.
    grants.keep_only(crate::assets::HostId(host.id.0 + 1));
    assert_eq!(
        prep(&AlwaysAllow, &grants, &req("Finance$", list(&[])))
            .unwrap()
            .needs(),
        Needs::Confirm
    );
    // A run prepared under a grant that was dropped since is refused.
    let p = prep(&AlwaysAllow, &grants, &req("Finance$", list(&[]))).unwrap();
    p.job_request(Confirmed::Yes, None, &mut grants).unwrap();
    let p = prep(&AlwaysAllow, &grants, &req("Finance$", list(&["Backups"]))).unwrap();
    assert_eq!(p.needs(), Needs::Nothing);
    grants.clear();
    assert_eq!(
        p.job_request(Confirmed::Yes, None, &mut grants)
            .unwrap_err(),
        Refusal::NotConfirmed(Needs::Confirm)
    );
    assert!(grants.is_empty());
}

// ---- the source seam (MAP-SRC2) ----

/// A source that plugs into the gate with sentinel argv, to prove the gate
/// (scope, confirm-once, download rule) is the same whatever the source.
#[derive(Debug)]
struct FakeSource;
impl super::source::TreeSource for FakeSource {
    fn kind(&self) -> RootKind {
        RootKind::SmbShare
    }
    fn proto(&self) -> &'static str {
        "fake"
    }
    fn default_port(&self) -> u16 {
        1
    }
    fn logins(&self) -> super::source::Logins {
        super::source::Logins {
            fixed: &[(super::source::FixedLogin::Null, "fake login")],
            credentials: &[],
        }
    }
    fn notices(&self, _: &Account<'_>) -> Vec<String> {
        vec!["The fake source says hello.".to_owned()]
    }
    fn identity(&self, _: &Account<'_>) -> Result<String, Refusal> {
        Ok("fake".to_owned())
    }
    fn build(&self, req: &super::source::SourceReq<'_>) -> Result<super::source::Built, Refusal> {
        let spec = crate::tools::CommandSpec::new(req.program)
            .arg("fake")
            .arg(req.root.to_owned());
        Ok(super::source::Built {
            spec,
            cred_file_arg: None,
            parser: std::sync::Arc::new(crate::tools::NxcDir {
                host: req.target.to_owned(),
                port: req.port,
                share: req.root.to_owned(),
                dir: Vec::new(),
                identity: None,
            }),
            tool: "fake".to_owned(),
            download_name: browse::DOWNLOAD_NAME.to_owned(),
            workdir: None,
        })
    }
}

#[tokio::test]
async fn a_fake_source_plugs_into_the_unchanged_gate() {
    let (_s, host, service) = seeded().await;
    let mut sources = super::source::SourceRegistry::default();
    sources.register(std::sync::Arc::new(FakeSource)); // replaces SMB
    let req = |account, what| Request {
        host: &host,
        service: &service,
        kind: RootKind::SmbShare,
        share: "Thing",
        account,
        what,
    };
    let prep = |policy: &dyn TargetPolicy, grants: &Grants, r: &Request<'_>| {
        browse::prepare(
            r,
            &Env {
                policy,
                program: Path::new("/usr/bin/nxc"),
                grants,
                sources: &sources,
            },
        )
    };
    let grants = Grants::default();
    // The source built the command; the gate did not touch it.
    let p = prep(&AlwaysAllow, &grants, &req(Account::Null, list(&["a"]))).unwrap();
    assert_eq!(
        p.display_command(),
        "/usr/bin/nxc fake Thing",
        "the source owns the argv"
    );
    // The gate is byte-for-byte the SMB behaviour: out of scope overrides,
    // in scope with no grant confirms, with a grant runs, a download always
    // asks and grants nothing.
    assert_eq!(
        prep(&Deny, &grants, &req(Account::Null, list(&[]))).unwrap_err(),
        Refusal::ScopeDenied {
            target: "127.0.0.3".to_owned()
        }
    );
    assert_eq!(
        prep(&AlwaysConfirm, &grants, &req(Account::Null, list(&[])))
            .unwrap()
            .needs(),
        Needs::ScopeOverride
    );
    let mut grants = Grants::default();
    let p = prep(&AlwaysAllow, &grants, &req(Account::Null, list(&[]))).unwrap();
    assert_eq!(p.needs(), Needs::Confirm);
    p.job_request(Confirmed::Yes, None, &mut grants).unwrap();
    assert_eq!(
        prep(&AlwaysAllow, &grants, &req(Account::Null, list(&["a"])))
            .unwrap()
            .needs(),
        Needs::Nothing,
        "one confirm covers the thing's folders"
    );
    let before = grants.clone();
    prep(&AlwaysAllow, &grants, &req(Account::Null, get(&["f"])))
        .unwrap()
        .job_request(Confirmed::Yes, None, &mut grants)
        .unwrap();
    assert_eq!(grants, before, "a download grants nothing");
}

#[tokio::test]
async fn the_nfs_source_builds_the_exact_argv() {
    let (_s, host, service) = seeded().await;
    let grants = Grants::default();
    let sources = super::source::SourceRegistry::default();
    let env = Env {
        policy: &AlwaysAllow,
        program: Path::new("/usr/bin/nxc"),
        grants: &grants,
        sources: &sources,
    };
    // A row on the NFS port: nxc finds it through the portmapper.
    let nfs = Service {
        port: 2049,
        ..service.clone()
    };
    let req = |what| Request {
        host: &host,
        service: &nfs,
        kind: RootKind::NfsExport,
        share: "/export/data",
        account: Account::Null,
        what,
    };
    let p = browse::prepare(&req(list(&["reports", "-x"])), &env).unwrap();
    assert_eq!(
        p.display_command(),
        "/usr/bin/nxc nfs 127.0.0.3 --share=/export/data --ls=/reports/-x"
    );
    assert_eq!(p.identity(), "nfs");
    // F15: the confirm says what nxc does besides the listing.
    assert_eq!(p.notices(), [super::source_nfs::NFS_NOTICE]);
    let top = browse::prepare(&req(list(&[])), &env).unwrap();
    assert!(top.display_command().ends_with("--ls=/"));
    // A download keeps HEXE's name; the remote is rooted in the export,
    // so a leading `-` is no option.
    let d = browse::prepare(&req(get(&["-sub", "db.bak"])), &env).unwrap();
    let job = d
        .job_request(Confirmed::Yes, None, &mut grants.clone())
        .unwrap();
    assert_eq!(
        job.spec.args.get(3..).unwrap(),
        ["--get-file", "/-sub/db.bak", "download.bin"]
    );
    assert_eq!(job.meta.collect.as_ref().unwrap().file, "download.bin");
    assert_eq!(job.meta.action_id, "nfs.nxc.get");
    assert!(job.meta.workdir.is_none());
    // Never the recursive listing, an upload or a mode change.
    for what in [list(&[]), list(&["a"]), get(&["a"])] {
        let p = browse::prepare(&req(what), &env).unwrap();
        let cmd = p.display_command();
        for no in ["--enum-shares", "--put-file", "--chmod", "--cat"] {
            assert!(!cmd.contains(no), "{cmd}");
        }
        assert!(cmd.contains("--share="), "always inside the export: {cmd}");
    }
    // NFS authenticates by uid, not a stored credential.
    let c = cred(CredKind::Password);
    for account in [Account::Credential(&c), Account::Guest] {
        assert!(matches!(
            browse::prepare(
                &Request {
                    account,
                    ..req(list(&[]))
                },
                &env
            ),
            Err(Refusal::Credential(_))
        ));
    }
    // An export is an absolute path.
    for bad in ["export", "-x", "/a/../b", "", "/a\nb"] {
        assert!(
            matches!(
                browse::prepare(
                    &Request {
                        share: bad,
                        ..req(list(&[]))
                    },
                    &env
                ),
                Err(Refusal::BadShare(_))
            ),
            "{bad:?}"
        );
    }
}

/// Regression (MAP-SRC2): `nxc nfs --port` is the portmapper's port and
/// the output prefix carries the port nxc ended on, so neither is the
/// service row's. A row on 2049 passes no `--port`, a row on the
/// portmapper passes its own, and the listing is filed under the row it
/// was started from whatever port the lines name.
#[tokio::test]
async fn an_nfs_listing_is_filed_whatever_port_nxc_prints() {
    let s = AssetStore::open_in_memory(AssetOptions::default())
        .await
        .unwrap();
    let gnmap = b"# Nmap 7.94 scan initiated as: nmap -oG - 127.0.0.3\n\
        Host: 127.0.0.3 (nas.corp.localhost)\tStatus: Up\n\
        Host: 127.0.0.3 (nas.corp.localhost)\tPorts: 111/open/tcp//rpcbind///, 2049/open/tcp//nfs///\n";
    s.import_bytes("nas.gnmap", gnmap.to_vec()).await.unwrap();
    let host = s.hosts().await.unwrap().remove(0);
    let services = s.services(Some(host.id)).await.unwrap();
    let grants = Grants::default();
    let sources = super::source::SourceRegistry::default();
    let env = Env {
        policy: &AlwaysAllow,
        program: Path::new("nxc"),
        grants: &grants,
        sources: &sources,
    };
    for (row, port_args) in [(2049, None), (111, Some("--port 111"))] {
        let service = services.iter().find(|x| x.port == row).unwrap();
        let p = browse::prepare(
            &Request {
                host: &host,
                service,
                kind: RootKind::NfsExport,
                share: "/export/data",
                account: Account::Null,
                what: list(&[]),
            },
            &env,
        )
        .unwrap();
        let cmd = p.display_command();
        assert_eq!(cmd.contains("--port"), port_args.is_some(), "{cmd}");
        if let Some(a) = port_args {
            assert!(cmd.contains(a), "{cmd}");
        }
        let job = p
            .job_request(Confirmed::Yes, None, &mut Grants::default())
            .unwrap();
        // nxc ends on the mount port, whichever row started it.
        let pfx = "NFS         127.0.0.3       2049   127.0.0.3        ";
        let out = format!(
            "{pfx}[*] Supported NFS versions: (3, 4) (root escape:False)\n\
             {pfx}UID        Perms  File Size     File Path\n\
             {pfx}---        -----  ---------     ---------\n\
             {pfx}1000       drwx   4.0KB         /export/data/reports\n\
             {pfx}1000       -rw-   1.5KB         /export/data/notes.txt\n"
        );
        let parser = job.meta.parser.clone().unwrap();
        let found = parser.into_discoveries(&parser.parse(out.as_bytes()).unwrap());
        assert_eq!(found.len(), 1);
        finish(&s, service, found, i64::from(row)).await;
        let roots = s.rtree_roots(Some(service.id)).await.unwrap();
        assert_eq!(roots.len(), 1, "filed under the row on {row}");
        assert_eq!(
            (roots[0].kind, roots[0].name.as_str()),
            (RootKind::NfsExport, "/export/data")
        );
        assert!(roots[0].listed);
    }
}

#[tokio::test]
async fn the_ftp_source_builds_the_exact_argv_and_warns_on_cleartext() {
    let (_s, host, service) = seeded().await;
    let grants = Grants::default();
    let sources = super::source::SourceRegistry::default();
    let env = Env {
        policy: &AlwaysAllow,
        program: Path::new("/usr/bin/nxc"),
        grants: &grants,
        sources: &sources,
    };
    let ftp = Service {
        port: 21,
        ..service.clone()
    };
    let req = |account, what| Request {
        host: &host,
        service: &ftp,
        kind: RootKind::Ftp,
        share: "/",
        account,
        what,
    };
    let p = browse::prepare(&req(Account::Anonymous, list(&["pub", "-x"])), &env).unwrap();
    assert_eq!(
        p.display_command(),
        "/usr/bin/nxc ftp 127.0.0.3 --port 21 -u anonymous -p '' --ls=pub/-x"
    );
    assert_eq!(p.identity(), "anonymous");
    assert!(p.notices().is_empty(), "an anonymous login has no secret");
    assert!(browse::prepare(&req(Account::Anonymous, list(&[])), &env)
        .unwrap()
        .display_command()
        .ends_with("--ls=."));
    // A download: nxc names the file after the remote one, so the run
    // gets its own empty working directory and the file is taken there.
    let d = browse::prepare(&req(Account::Anonymous, get(&["d", "db.bak"])), &env).unwrap();
    assert!(d.display_command().ends_with("--get=d/db.bak"));
    let job = d
        .job_request(Confirmed::Yes, None, &mut grants.clone())
        .unwrap();
    assert_eq!(job.meta.workdir.as_deref(), Some("ftp-download"));
    assert_eq!(job.meta.collect.unwrap().file, "ftp-download/db.bak");
    // A password login is `-u user -p <file>`, and the confirm says it
    // is not encrypted.
    let c = cred(CredKind::Password);
    let p = browse::prepare(
        &Request {
            account: Account::Credential(&c),
            ..req(Account::Anonymous, list(&[]))
        },
        &env,
    )
    .unwrap();
    assert!(p
        .display_command()
        .contains("-u svc_backup -p '«cred:backup»'"));
    assert_eq!(p.notices(), [super::source_ftp::FTP_CLEARTEXT_NOTICE]);
    assert!(p.notices()[0].contains("credentials will cross the wire in cleartext"));
    // Never an upload; a hash is no FTP login; one root only.
    assert!(!p.display_command().contains("--put"));
    let h = cred(CredKind::NtlmHash);
    assert!(matches!(
        browse::prepare(
            &Request {
                account: Account::Credential(&h),
                ..req(Account::Anonymous, list(&[]))
            },
            &env
        ),
        Err(Refusal::Credential(_))
    ));
    assert!(matches!(
        browse::prepare(
            &Request {
                share: "/pub",
                ..req(Account::Anonymous, list(&[]))
            },
            &env
        ),
        Err(Refusal::BadShare(_))
    ));
}

fn place(kind: RootKind, root: &str) -> Place {
    Place {
        host: crate::assets::HostId(1),
        address: HOST.parse().unwrap(),
        port: 445,
        kind,
        root: root.to_owned(),
    }
}

#[test]
fn a_grant_is_for_one_kind_of_root() {
    let mut g = Grants::default();
    g.grant(&place(RootKind::SmbShare, "Data"), Login::Guest);
    assert!(
        g.covers(&place(RootKind::SmbShare, "DATA"), &Login::Guest),
        "SMB folds case"
    );
    assert!(!g.covers(&place(RootKind::NfsExport, "Data"), &Login::Guest));
    assert!(!g.covers(&place(RootKind::Ftp, "Data"), &Login::Guest));
    let export = place(RootKind::NfsExport, "/export/Data");
    g.grant(&export, Login::Null);
    assert!(g.covers(&export, &Login::Null));
    assert!(
        !g.covers(&place(RootKind::NfsExport, "/export/data"), &Login::Null),
        "an export's name is exact"
    );
    assert_eq!(
        g.login(&place(RootKind::SmbShare, "data")),
        Some(Login::Guest)
    );
}

proptest! {
    /// RT7: whatever differs from what was confirmed asks again.
    #[test]
    fn a_grant_covers_nothing_but_what_was_confirmed(
        host in 1i64..3, last in 3u8..5, port in 445u16..447, root in "[ab]", who in 0usize..5,
    ) {
        let login = [
            Login::Guest,
            Login::Null,
            Login::Anonymous,
            Login::Credential { id: CredentialId::from_bytes([1; 16]), user: "a".into(), domain: "corp".into() },
            Login::Credential { id: CredentialId::from_bytes([2; 16]), user: "b".into(), domain: "corp".into() },
        ][who]
            .clone();
        let confirmed = place(RootKind::SmbShare, "a");
        let mut g = Grants::default();
        g.grant(&confirmed, Login::Guest);
        let asked = Place {
            host: crate::assets::HostId(host),
            address: std::net::Ipv4Addr::new(127, 0, 0, last).into(),
            port,
            kind: RootKind::SmbShare,
            root,
        };
        let same = asked == confirmed && login == Login::Guest;
        prop_assert_eq!(g.covers(&asked, &login), same);
    }
}

/// RT11: a path that could not be kept is refused before it is fetched.
#[tokio::test]
async fn a_download_that_could_not_be_kept_is_not_sent() {
    let (_s, host, service) = seeded().await;
    let sources = super::source::SourceRegistry::default();
    let grants = Grants::default();
    let ask = |n: usize| {
        let long = vec!["d".repeat(110); n];
        let long: Vec<&str> = long.iter().map(String::as_str).collect();
        browse::prepare(
            &Request {
                host: &host,
                service: &service,
                kind: RootKind::SmbShare,
                share: "S",
                account: Account::Guest,
                what: match get(&long) {
                    What::Get {
                        path,
                        max_bytes,
                        size,
                        ..
                    } => What::Get {
                        path,
                        evidence_root: format!("/{}", "p".repeat(200)).into(),
                        max_bytes,
                        size,
                    },
                    other => other,
                },
            },
            &Env {
                policy: &AlwaysAllow,
                program: Path::new("nxc"),
                grants: &grants,
                sources: &sources,
            },
        )
    };
    assert!(ask(30).is_ok());
    assert!(matches!(ask(36), Err(Refusal::BadPath(_))));
}

/// RT7: two logins of one name are two logins.
#[tokio::test]
async fn a_guest_grant_does_not_cover_a_stored_login_named_guest() {
    let (_s, host, service) = seeded().await;
    let cred = |id: u8| CredentialRef {
        id: CredentialId::from_bytes([id; 16]),
        label: format!("stored guest {id}"),
        kind: CredKind::Password,
        username: "guest".into(),
        domain: String::new(),
        key_file: None,
        hosts: Vec::new(),
        has_secret: true,
        created: String::new(),
        updated: String::new(),
    };
    let (one, two) = (cred(1), cred(2));
    let sources = super::source::SourceRegistry::default();
    let mut grants = Grants::default();
    let logins = [
        Account::Guest,
        Account::Credential(&one),
        Account::Credential(&two),
    ];
    for account in logins {
        let p = browse::prepare(
            &Request {
                host: &host,
                service: &service,
                kind: RootKind::SmbShare,
                share: "Finance$",
                account,
                what: list(&[]),
            },
            &Env {
                policy: &AlwaysAllow,
                program: Path::new("nxc"),
                grants: &grants,
                sources: &sources,
            },
        )
        .unwrap();
        assert_eq!(p.identity(), "guest");
        assert_eq!(p.needs(), Needs::Confirm, "{account:?}");
        let secret = p.uses_credential().then(|| Secret::new("pw-1234"));
        p.job_request(Confirmed::Yes, secret, &mut grants).unwrap();
    }
}

/// RT15: a grant made for a stored credential does not cover it after
/// its user or domain is edited, though its id is unchanged, so the next
/// folder is confirmed again instead of run silently as someone else.
#[tokio::test]
async fn editing_a_credential_drops_its_grant() {
    let (_s, host, service) = seeded().await;
    let cred = |user: &str, domain: &str| CredentialRef {
        id: CredentialId::from_bytes([7; 16]),
        label: "svc".into(),
        kind: CredKind::Password,
        username: user.into(),
        domain: domain.into(),
        key_file: None,
        hosts: Vec::new(),
        has_secret: true,
        created: String::new(),
        updated: String::new(),
    };
    let before = cred("svc", "CORP");
    let edited = [("administrator", "CORP"), ("svc", "LAB"), ("Svc", "CORP")];
    let edited = edited.map(|(user, domain)| cred(user, domain));
    let sources = super::source::SourceRegistry::default();
    let mut grants = Grants::default();
    let ask = |grants: &Grants, account| {
        browse::prepare(
            &Request {
                host: &host,
                service: &service,
                kind: RootKind::SmbShare,
                share: "Finance$",
                account,
                what: list(&[]),
            },
            &Env {
                policy: &AlwaysAllow,
                program: Path::new("nxc"),
                grants,
                sources: &sources,
            },
        )
        .unwrap()
    };
    // First listing: confirmed, and the grant is recorded.
    let p = ask(&grants, Account::Credential(&before));
    assert_eq!(p.needs(), Needs::Confirm);
    p.job_request(Confirmed::Yes, Some(Secret::new("pw")), &mut grants)
        .unwrap();
    // Same credential, same share: now covered, no question.
    assert_eq!(
        ask(&grants, Account::Credential(&before)).needs(),
        Needs::Nothing
    );
    // The credential's user is edited (its id unchanged): the grant no
    // longer covers it.
    for after in &edited {
        assert_eq!(
            ask(&grants, Account::Credential(after)).needs(),
            Needs::Confirm,
            "{after:?} was not confirmed"
        );
    }
}

/// RT6: a grant confirmed before grants were dropped does not come back.
#[test]
fn a_dropped_grant_is_not_adopted_again() {
    let share = place(RootKind::SmbShare, "S");
    let mut held = Grants::default();
    let mut after = held.clone();
    after.grant(&share, Login::Guest);
    held.adopt(after.clone());
    assert!(held.covers(&share, &Login::Guest));
    held.clear();
    held.adopt(after);
    assert!(held.is_empty());
}

#[tokio::test]
async fn listed_exports_and_an_ftp_login_become_roots() {
    let s = AssetStore::open_in_memory(AssetOptions::default())
        .await
        .unwrap();
    let gnmap = b"# Nmap 7.94 scan initiated as: nmap -oG - 127.0.0.3\n\
        Host: 127.0.0.3 (nas.corp.localhost)\tStatus: Up\n\
        Host: 127.0.0.3 (nas.corp.localhost)\tPorts: 21/open/tcp//ftp///, 111/open/tcp//rpcbind///\n";
    s.import_bytes("nas.gnmap", gnmap.to_vec()).await.unwrap();
    let host = s.hosts().await.unwrap().remove(0);
    let services = s.services(Some(host.id)).await.unwrap();
    let (ftp, rpc) = (
        services.iter().find(|x| x.port == 21).unwrap(),
        services.iter().find(|x| x.port == 111).unwrap(),
    );
    let nfs_out = "NFS  127.0.0.3  2049  127.0.0.3  UID        Perms    Storage Usage    Share                          Access List\n\
        NFS  127.0.0.3  2049  127.0.0.3  ---        -----    -------------    -----                          -----------\n\
        NFS  127.0.0.3  2049  127.0.0.3  1000       rw-      1.2GB/50.0GB     /export/data                   10.0.0.0/24\n\
        NFS  127.0.0.3  2049  127.0.0.3  0          r--      3.0GB/50.0GB     /srv/backup                    *\n";
    let ftp_out = "FTP  127.0.0.3  21  127.0.0.3  [+] anonymous: - Anonymous Login!\n";
    let nxc = crate::tools::Nxc;
    // The exports: filed under the row the run was started from, though
    // nxc names the mount port.
    let found = nxc.into_discoveries(&nxc.parse(nfs_out.as_bytes()).unwrap());
    assert_eq!(found.len(), 1);
    finish(&s, rpc, found, 1).await;
    let roots = s.rtree_roots(Some(rpc.id)).await.unwrap();
    let got: Vec<_> = roots
        .iter()
        .map(|r| (r.kind, r.name.as_str(), r.access[0].read, r.access[0].write))
        .collect();
    assert_eq!(
        got,
        [
            (RootKind::NfsExport, "/export/data", true, true),
            (RootKind::NfsExport, "/srv/backup", true, false)
        ]
    );
    assert_eq!(roots[0].access[0].identity, "nfs");
    assert_eq!(roots[0].remark.as_deref(), Some("10.0.0.0/24"));
    assert!(!roots[0].listed, "listing the exports lists no folder");
    // The FTP root: only on its own port.
    let found = nxc.into_discoveries(&nxc.parse(ftp_out.as_bytes()).unwrap());
    finish(&s, rpc, found.clone(), 2).await;
    assert_eq!(s.rtree_roots(Some(rpc.id)).await.unwrap().len(), 2);
    finish(&s, ftp, found, 3).await;
    let roots = s.rtree_roots(Some(ftp.id)).await.unwrap();
    assert_eq!(roots.len(), 1);
    assert_eq!(
        (roots[0].kind, roots[0].name.as_str()),
        (RootKind::Ftp, "/")
    );
    assert_eq!(roots[0].access[0].identity, "anonymous");
}

#[test]
fn the_share_table_with_a_type_column_parses_like_the_old_one() {
    let pfx = "SMB         192.0.2.20      445    FS01             ";
    let out = |lines: &[&str]| -> Vec<u8> {
        lines
            .iter()
            .map(|l| format!("{pfx}{l}\n"))
            .collect::<String>()
            .into_bytes()
    };
    let new = out(&[
        "[+] corp\\alice:<redacted>",
        "[*] Enumerated shares",
        "Share           Permissions     Type       Remark",
        "-----           -----------     ----       ------",
        "ADMIN$                          DISK       Remote Admin",
        "IPC$            READ            IPC        Remote IPC",
        "Public          READ,WRITE      DISK       ",
        "Type            READ            DISK       a remark that says Type DISK",
        "A very long share name here READ,WRITE DISK its remark",
        "Odd             WRITE (ACL)     DISK       acl only",
        "NoType          READ                       no type cell",
    ]);
    let r = parse_nxc_smb(&new).unwrap().results.remove(0);
    let got: Vec<_> = r
        .shares
        .unwrap()
        .into_iter()
        .map(|s| (s.name, s.read, s.write, s.kind, s.remark))
        .collect();
    let s = |x: &str| Some(x.to_owned());
    assert_eq!(
        got,
        [
            (
                "ADMIN$".to_owned(),
                false,
                false,
                s("DISK"),
                s("Remote Admin")
            ),
            ("IPC$".to_owned(), true, false, s("IPC"), s("Remote IPC")),
            ("Public".to_owned(), true, true, s("DISK"), None),
            (
                "Type".to_owned(),
                true,
                false,
                s("DISK"),
                s("a remark that says Type DISK")
            ),
            (
                "A very long share name here".to_owned(),
                true,
                true,
                s("DISK"),
                s("its remark")
            ),
            ("Odd".to_owned(), false, true, s("DISK"), s("acl only")),
            ("NoType".to_owned(), true, false, None, s("no type cell")),
        ]
    );
    // The table without the column still reads as before.
    let old = out(&[
        "[*] Enumerated shares",
        "Share           Permissions     Remark",
        "-----           -----------     ------",
        "Public          READ,WRITE      DISK space for everyone",
    ]);
    let r = parse_nxc_smb(&old).unwrap().results.remove(0);
    let share = r.shares.unwrap().remove(0);
    assert_eq!(share.kind, None);
    assert_eq!(share.remark.as_deref(), Some("DISK space for everyone"));
}
