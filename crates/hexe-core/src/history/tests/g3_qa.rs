//! QA review [G3]: a [`HistoryBase`]'s hidden id spans agree with
//! [`HistoryBase::matches`] for any bounds (reversed, `i64::MIN`/`MAX`,
//! spans from the start or to the end), the tally's total counts the base,
//! and a Clear or a running pause is a rowid range SQLite seeks to rather
//! than a condition it tests on every row.

use proptest::prelude::*;

use super::*;

/// Bounds around the interesting edges and the 12 rows of the store.
fn arb_bound() -> impl Strategy<Value = i64> {
    prop_oneof![
        Just(i64::MIN),
        Just(i64::MAX),
        Just(-1i64),
        Just(0i64),
        Just(1i64),
        0i64..15,
    ]
}

fn arb_base() -> impl Strategy<Value = HistoryBase> {
    let span = (arb_bound(), arb_bound()).prop_map(|(a, b)| HistoryId(a)..=HistoryId(b));
    (
        proptest::collection::vec(span, 0..6),
        proptest::sample::subsequence(vec![ToolSource::Proxy, ToolSource::Recast], 0..=2),
    )
        .prop_map(|(hidden_ids, sources)| HistoryBase {
            sources,
            hidden_ids,
        })
}

/// 12 rows, alternating proxy and recast.
fn rows12() -> Vec<NewEntry> {
    (0..12)
        .map(|i| {
            let source = if i % 2 == 0 {
                ToolSource::Proxy
            } else {
                ToolSource::Recast
            };
            let req = format!("GET /r/{i} HTTP/1.1\r\nHost: g3.example\r\n\r\n");
            NewEntry::new(
                source,
                Target::new(Scheme::Http, "g3.example", 80),
                HttpMessage::request(req.into_bytes()),
                Some(HttpMessage::response(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec(),
                )),
            )
        })
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// The store and [`HistoryBase::matches`] agree on every base, and the
    /// tally's total is the base's row count, with and without a cursor.
    #[test]
    fn store_and_matches_agree_on_any_base(base in arb_base()) {
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        rt.block_on(async {
            let store = mem().await;
            let all = store.insert(rows12()).await.unwrap();
            let want: Vec<i64> = all
                .iter()
                .filter(|s| base.matches(s))
                .map(|s| s.id.0)
                .collect();
            let q = HistoryQuery {
                base: base.clone(),
                ..HistoryQuery::default()
            };
            assert_eq!(ids(&store, q.clone()).await, want, "{base:?}");
            let t = store.tally_matching(q.clone(), None).await.unwrap();
            assert_eq!(t.total, want.len() as u64, "{base:?}");
            let desc = HistoryQuery {
                sort: (SortColumn::Id, SortDir::Desc),
                ..q.clone()
            };
            let mut rev = want.clone();
            rev.reverse();
            assert_eq!(ids(&store, desc).await, rev, "{base:?}");
            // With a cursor and a filter on top (parameter order).
            let at = all[5].clone();
            let only = HistoryQuery {
                status: vec![200..=200],
                ..q
            };
            let t = store
                .tally_matching(only, Some(HistoryCursor::after(&at, SortColumn::Id)))
                .await
                .unwrap();
            assert_eq!((t.matched, t.total), (want.len() as u64, want.len() as u64));
            let before = want.iter().filter(|id| **id < at.id.0).count() as u64;
            let pos = base.matches(&at).then_some(before);
            assert_eq!(t.position, pos, "{base:?}");
        });
    }
}

/// A Clear (`0..=n`) and a running pause (`from..=MAX`) bound the rowid
/// range; spans in between stay row conditions.
#[test]
fn clear_and_pause_spans_are_rowid_ranges() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(super::super::schema::MIGRATIONS[0])
        .unwrap();
    let base = HistoryBase {
        sources: Vec::new(),
        hidden_ids: vec![
            HistoryId(0)..=HistoryId(900_000),
            HistoryId(950_000)..=HistoryId(950_100),
            HistoryId(999_000)..=HistoryId(i64::MAX),
        ],
    };
    for sort in [
        (SortColumn::Id, SortDir::Asc),
        (SortColumn::Id, SortDir::Desc),
    ] {
        let q = HistoryQuery {
            base: base.clone(),
            sort,
            ..HistoryQuery::default()
        };
        let (sql, params) = q.compile_page("SELECT e.id FROM entries e").unwrap();
        let plan: Vec<String> = conn
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap()
            .query_map(rusqlite::params_from_iter(params), |r| {
                r.get::<_, String>(3)
            })
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert!(
            plan.iter().any(|p| p.contains("rowid>? AND rowid<?")),
            "{sort:?}: {plan:?}"
        );
    }
    // The proxy's own rows: the source index, in id order (no sort step).
    let q = HistoryQuery {
        base: HistoryBase {
            sources: vec![ToolSource::Proxy],
            ..HistoryBase::default()
        },
        sort: (SortColumn::Id, SortDir::Desc),
        ..HistoryQuery::default()
    };
    let (sql, params) = q.compile_page("SELECT e.id FROM entries e").unwrap();
    let plan: Vec<String> = conn
        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
        .unwrap()
        .query_map(rusqlite::params_from_iter(params), |r| {
            r.get::<_, String>(3)
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(
        plan.iter().any(|p| p.contains("entries_source"))
            && !plan.iter().any(|p| p.contains("TEMP B-TREE")),
        "{plan:?}"
    );
}
