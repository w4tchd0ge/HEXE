use std::time::{Duration, Instant};

use super::*;
use crate::history::filter_lang::{lower, parse};
use crate::history::{NewEntry, StoreOptions, ToolSource};
use crate::http::HttpMessage;
use crate::net::{Scheme, Target};

fn entry(host: &str, path: &str) -> NewEntry {
    let req = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n");
    NewEntry::new(
        ToolSource::Proxy,
        Target::new(Scheme::Http, host, 80),
        HttpMessage::request(req.into_bytes()),
        Some(HttpMessage::response(
            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_vec(),
        )),
    )
}

async fn fill(s: &HistoryStore, n: usize) -> Vec<HistoryId> {
    let rows = (0..n)
        .map(|i| entry(&format!("h{}.test", i % 3), &format!("/p/{i}")))
        .collect();
    s.insert(rows).await.unwrap().iter().map(|r| r.id).collect()
}

fn file_store() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.db");
    (dir, path)
}

async fn open(path: &std::path::Path) -> HistoryStore {
    HistoryStore::open(path, StoreOptions::default())
        .await
        .unwrap()
}

fn names(tags: &[&str]) -> Vec<String> {
    tags.iter().map(|t| (*t).to_owned()).collect()
}

async fn ids_of(s: &HistoryStore, filter: &str) -> Vec<i64> {
    let mut q = HistoryQuery::default();
    lower(&parse(filter).unwrap()).unwrap().apply(&mut q);
    s.query(q).await.unwrap().iter().map(|r| r.id.0).collect()
}

#[tokio::test]
async fn tags_go_on_and_off_and_never_touch_the_bytes() {
    let s = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    let ids = fill(&s, 3).await;
    let before = s.get(ids[0]).await.unwrap().unwrap();
    let mut events = s.subscribe();
    let rows = s
        .tag(
            vec![ids[0], ids[1], HistoryId(999)],
            names(&["PDF  Generator", "idor"]),
        )
        .await
        .unwrap();
    let want = names(&["idor", "pdf generator"]);
    assert_eq!(rows, [(ids[0], want.clone()), (ids[1], want.clone())]);
    assert!(matches!(events.recv().await, Ok(HistoryEvent::Tagged(r)) if r == rows));
    // Twice is once.
    s.tag(vec![ids[0]], names(&["idor"])).await.unwrap();
    let after = s.get(ids[0]).await.unwrap().unwrap();
    assert_eq!(after.summary.tags, want);
    assert_eq!(after.request.as_bytes(), before.request.as_bytes());
    assert_eq!(
        after.response.map(|r| r.as_bytes().to_vec()),
        before.response.map(|r| r.as_bytes().to_vec())
    );
    let rows = s.untag(vec![ids[0]], "idor".into()).await.unwrap();
    assert_eq!(rows, [(ids[0], names(&["pdf generator"]))]);
    assert_eq!(s.tags_of(ids.clone()).await.unwrap().len(), 3);
}

#[tokio::test]
async fn a_refused_tag_changes_nothing() {
    let s = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    let ids = fill(&s, 1).await;
    let e = s.tag(ids.clone(), names(&["good", "ba\nd"])).await;
    assert!(
        matches!(e, Err(HistoryError::Tag(TagError::Charset))),
        "{e:?}"
    );
    assert!(s.tag_names().await.unwrap().is_empty());
    let many: Vec<String> = (0..MAX_PER_ENTRY).map(|i| format!("t{i}")).collect();
    s.tag(ids.clone(), many).await.unwrap();
    let e = s.tag(ids.clone(), names(&["one more"])).await;
    assert!(
        matches!(e, Err(HistoryError::Tag(TagError::EntryFull))),
        "{e:?}"
    );
    assert_eq!(s.tags_of(ids).await.unwrap()[0].1.len(), MAX_PER_ENTRY);
    assert_eq!(s.tag_names().await.unwrap().len(), MAX_PER_ENTRY);
}

#[tokio::test]
async fn names_come_back_most_recent_first_and_outlive_their_rows() {
    let s = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    let ids = fill(&s, 2).await;
    s.tag(vec![ids[0]], names(&["a"])).await.unwrap();
    s.tag(vec![ids[1]], names(&["b"])).await.unwrap();
    s.use_tag_name("on the map".into()).await.unwrap();
    s.tag(vec![ids[1]], names(&["a"])).await.unwrap();
    let list = |l: Vec<TagName>| l.into_iter().map(|t| (t.name, t.rows)).collect::<Vec<_>>();
    let got = list(s.tag_names().await.unwrap());
    assert_eq!(
        got,
        [("a".into(), 2), ("on the map".into(), 0), ("b".into(), 1)]
    );
    s.delete(ids).await.unwrap();
    let got = list(s.tag_names().await.unwrap());
    assert_eq!(
        got,
        [("a".into(), 0), ("on the map".into(), 0), ("b".into(), 0)]
    );
}

#[tokio::test]
async fn the_filter_finds_tags_by_name_list_glob_and_word() {
    let s = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    let ids = fill(&s, 5).await;
    s.tag(vec![ids[0], ids[2]], names(&["pdf generator"]))
        .await
        .unwrap();
    s.tag(vec![ids[2], ids[3]], names(&["idor"])).await.unwrap();
    let n = |i: &[usize]| i.iter().map(|i| ids[*i].0).collect::<Vec<_>>();
    assert_eq!(ids_of(&s, "tag:\"PDF generator\"").await, n(&[0, 2]));
    assert_eq!(
        ids_of(&s, "tag:idor,\"pdf generator\"").await,
        n(&[0, 2, 3])
    );
    assert_eq!(ids_of(&s, "tag:idor tag:\"pdf generator\"").await, n(&[2]));
    assert_eq!(ids_of(&s, "tag:pdf*").await, n(&[0, 2]));
    assert_eq!(ids_of(&s, "tag:*").await, n(&[0, 2, 3]));
    assert_eq!(ids_of(&s, "-tag:*").await, n(&[1, 4]));
    assert_eq!(ids_of(&s, "-tag:idor").await, n(&[0, 1, 4]));
    assert_eq!(ids_of(&s, "tag:nothing").await, n(&[]));
    // `%` and `_` are plain characters.
    assert_eq!(ids_of(&s, "tag:%*").await, n(&[]));
    // Words find it as they find a URL, also in part.
    assert_eq!(ids_of(&s, "PDF gen").await, n(&[0, 2]));
    assert_eq!(ids_of(&s, "id").await, n(&[2, 3]));
    assert_eq!(ids_of(&s, "status:200 pdf").await, n(&[0, 2]));
}

#[tokio::test]
async fn counts_ignore_the_groups_own_term_in_both_kinds_of_store() {
    let (_dir, path) = file_store();
    for s in [
        HistoryStore::open_in_memory(StoreOptions::default())
            .await
            .unwrap(),
        open(&path).await,
    ] {
        let ids = fill(&s, 600).await;
        s.tag(vec![ids[0], ids[1], ids[599]], names(&["pdf"]))
            .await
            .unwrap();
        s.tag(vec![ids[1]], names(&["idor"])).await.unwrap();
        for (filter, want) in [
            ("", vec![("pdf", 3), ("idor", 1)]),
            ("tag:idor", vec![("pdf", 3), ("idor", 1)]),
            ("host:h1.test", vec![("idor", 1), ("pdf", 1)]),
            ("host:h1.test tag:pdf", vec![("idor", 1), ("pdf", 1)]),
            ("/p/599", vec![("pdf", 1)]),
        ] {
            let mut q = HistoryQuery::default();
            lower(&parse(filter).unwrap()).unwrap().apply(&mut q);
            let f = s.facets(q, 10_000).await.unwrap();
            let got: Vec<(&str, u64)> = f
                .counts
                .tags
                .iter()
                .map(|t| (t.tag.as_str(), t.count))
                .collect();
            assert_eq!(got, want, "{filter:?}");
        }
    }
}

#[tokio::test]
async fn renaming_and_deleting_work_on_every_row_at_once() {
    let s = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    let ids = fill(&s, 3).await;
    s.tag(ids[..2].to_vec(), names(&["pfd"])).await.unwrap();
    s.tag(ids[1..].to_vec(), names(&["pdf"])).await.unwrap();
    // Into a name that exists: the two become one.
    assert_eq!(s.rename_tag("pfd".into(), " PDF ".into()).await.unwrap(), 2);
    for (_, t) in s.tags_of(ids.clone()).await.unwrap() {
        assert_eq!(t, ["pdf"]);
    }
    assert_eq!(
        s.rename_tag("pdf".into(), "pdf generator".into())
            .await
            .unwrap(),
        3
    );
    assert_eq!(
        s.rename_tag("pdf generator".into(), "PDF generator".into())
            .await
            .unwrap(),
        3
    );
    assert!(s
        .rename_tag("pdf generator".into(), "".into())
        .await
        .is_err());
    assert_eq!(ids_of(&s, "tag:\"pdf generator\"").await.len(), 3);
    assert_eq!(s.delete_tag("pdf generator".into()).await.unwrap(), 3);
    assert!(s.tag_names().await.unwrap().is_empty());
    assert_eq!(ids_of(&s, "").await.len(), 3, "the rows stay");
}

/// A project of 0.5.2 has neither table; it opens with everything in it,
/// takes tags, and stays a file 0.5.2 opens (the same schema version).
#[tokio::test]
async fn a_project_from_before_tags_opens_and_stays_readable_by_it() {
    let (_dir, path) = file_store();
    let ids = {
        let s = open(&path).await;
        let ids = fill(&s, 4).await;
        s.set_comment(ids[1], Some("mine".into())).await.unwrap();
        ids
    };
    {
        let old = rusqlite::Connection::open(&path).unwrap();
        old.execute_batch("DROP TABLE entry_tags; DROP TABLE tags;")
            .unwrap();
    }
    {
        let s = open(&path).await;
        let rows = s.query(HistoryQuery::default()).await.unwrap();
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[1].comment.as_deref(), Some("mine"));
        assert!(rows.iter().all(|r| r.tags.is_empty()));
        s.tag(ids[..2].to_vec(), names(&["pdf generator"]))
            .await
            .unwrap();
    }
    // What the older build does with it: the version it knows, and a row
    // deleted there takes its links along.
    {
        let old = rusqlite::Connection::open(&path).unwrap();
        old.pragma_update(None, "foreign_keys", "ON").unwrap();
        let v: i64 = old
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(v, 9, "0.5.2 refuses anything newer");
        old.execute("DELETE FROM entries WHERE id = ?", [ids[0].0])
            .unwrap();
        let left: i64 = old
            .query_row("SELECT count(*) FROM entry_tags", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 1);
    }
    let s = open(&path).await;
    let rows = s.query(HistoryQuery::default()).await.unwrap();
    assert_eq!(rows[0].tags, ["pdf generator"]);
}

/// The numbers for the spec (run by hand, release build):
/// `cargo test --release -p hexe-core tags::tests::a_hundred -- --ignored --nocapture`.
#[tokio::test]
#[ignore = "measurement"]
async fn a_hundred_thousand_rows_filter_by_tag_fast() {
    let (_dir, path) = file_store();
    let s = open(&path).await;
    let mut ids = Vec::new();
    for _ in 0..50 {
        ids.extend(fill(&s, 2000).await);
    }
    let few: Vec<_> = ids.iter().copied().step_by(5000).collect();
    let time = |t: Instant| t.elapsed().max(Duration::from_nanos(1));
    let t = Instant::now();
    s.tag(few, names(&["pdf generator"])).await.unwrap();
    println!("tag 20 rows: {:?}", time(t));
    let t = Instant::now();
    s.tag(ids.iter().copied().step_by(2).collect(), names(&["half"]))
        .await
        .unwrap();
    println!("tag 50 000 rows: {:?}", time(t));
    for filter in [
        "",
        "tag:\"pdf generator\"",
        "tag:half",
        "-tag:half",
        "tag:half tag:pdf*",
        "tag:none",
    ] {
        let mut q = HistoryQuery {
            sort: (
                crate::history::SortColumn::Id,
                crate::history::SortDir::Desc,
            ),
            limit: 200,
            ..HistoryQuery::default()
        };
        lower(&parse(filter).unwrap()).unwrap().apply(&mut q);
        let t = Instant::now();
        let (rows, tally) = s.query_seq(q.clone(), None).await.unwrap();
        let page = time(t);
        let t = Instant::now();
        s.facets(q, 200_000).await.unwrap();
        println!(
            "{filter:24} page+count {page:?} ({} rows, {tally:?}) · counts {:?}",
            rows.len(),
            time(t)
        );
    }
}
