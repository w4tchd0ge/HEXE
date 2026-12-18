//! Playtest E9 / E2: the filter language's queries against a real store
//! (negation, a second term of a field, host globs, port ranges, method
//! lists, `since:` and `last:`), each agreeing with its count.

use super::*;
use crate::history::filter_lang::{lower, parse};

/// The ids `text` lists over the fixture, oldest first.
async fn listed(store: &HistoryStore, text: &str) -> Vec<i64> {
    let parsed = parse(text).unwrap_or_else(|e| panic!("{text:?}: {e}"));
    let f = lower(&parsed).unwrap_or_else(|e| panic!("{text:?}: {e}"));
    let mut q = HistoryQuery::default();
    f.apply(&mut q);
    ids(store, q).await
}

#[tokio::test]
async fn filter_terms_select_the_rows_they_name() {
    let store = mem().await;
    insert(&store, fixture()).await;
    // 1 a GET / 200 html · 2 b POST /login 302 · 3 a GET /api/users 200 json
    // 4 C GET /logo.png 404 png · 5 a PUT /api/users/1 500 json
    // 6 b GET /style.css 200 css · 7 d DELETE /admin (no response, http)
    assert_eq!(listed(&store, "host:a.example").await, [1, 3, 5]);
    assert_eq!(
        listed(&store, "host:*.example -host:a.example").await,
        [2, 4, 6, 7]
    );
    assert_eq!(listed(&store, "host:c.*,d.example").await, [4, 7]);
    assert_eq!(listed(&store, "method:post,put").await, [2, 5]);
    assert_eq!(listed(&store, "status:>=400").await, [4, 5]);
    // A negated term keeps the rows it cannot decide (7 has no status).
    assert_eq!(listed(&store, "-status:2xx").await, [2, 4, 5, 7]);
    assert_eq!(listed(&store, "-status:2xx,3xx -mime:image").await, [5, 7]);
    // Two terms of one field are an AND.
    assert_eq!(listed(&store, "status:2xx status:200").await, [1, 3, 6]);
    assert!(listed(&store, "status:2xx status:404").await.is_empty());
    assert_eq!(listed(&store, "path:/api -(method:PUT)").await, [3]);
    assert_eq!(listed(&store, "port:443").await, [1, 2, 3, 4, 5, 6]);
    assert_eq!(listed(&store, "port:1..100").await, [7]);
    assert_eq!(
        listed(&store, "port:>100 -port:443").await,
        Vec::<i64>::new()
    );
    assert_eq!(listed(&store, "mime:json users").await, [3, 5]);
    assert_eq!(listed(&store, "static:yes").await, [1, 2, 3, 5, 7]);
}

#[tokio::test]
async fn last_takes_the_newest_matching_rows() {
    let store = mem().await;
    insert(&store, fixture()).await;
    assert_eq!(listed(&store, "last:2").await, [6, 7]);
    // Of the matching rows, not of all rows.
    assert_eq!(listed(&store, "host:a.example last:2").await, [3, 5]);
    assert_eq!(listed(&store, "last:100").await, [1, 2, 3, 4, 5, 6, 7]);
    assert_eq!(listed(&store, "-status:2xx last:1").await, [7]);
    // Newest first with a page: the same rows.
    let parsed = parse("last:3").unwrap();
    let mut q = HistoryQuery {
        sort: (SortColumn::Id, SortDir::Desc),
        limit: 2,
        ..HistoryQuery::default()
    };
    lower(&parsed).unwrap().apply(&mut q);
    let page: Vec<i64> = store
        .query(q.clone())
        .await
        .unwrap()
        .iter()
        .map(|r| r.id.0)
        .collect();
    assert_eq!(page, [7, 6]);
    assert_eq!(store.count(q).await.unwrap(), 3);
}

#[tokio::test]
async fn since_keeps_the_recent_rows() {
    let store = mem().await;
    let now = SystemTime::now();
    let mut xs = fixture();
    // 1..=4 an hour ago, 5..=7 a minute ago.
    for x in &mut xs {
        let ago = if x.id.0 <= 4 { 3600 } else { 60 };
        x.started = now - Duration::from_secs(ago);
    }
    insert(&store, xs).await;
    assert_eq!(listed(&store, "since:5m").await, [5, 6, 7]);
    assert_eq!(listed(&store, "since:2h").await, [1, 2, 3, 4, 5, 6, 7]);
    assert_eq!(listed(&store, "since:5m host:a.example").await, [5]);
    assert_eq!(listed(&store, "since:5m last:1").await, [7]);
}
