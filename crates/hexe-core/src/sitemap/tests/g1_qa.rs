//! QA review [G1]: incremental inserts, rescopes and rebuilds agree;
//! hostile URLs stay bounded.

use proptest::prelude::*;

use super::*;
use crate::test_clock::Work;

const SEGS: [&str; 7] = ["a", "b", "", "..", "%2e", "é", "a;x"];
const HOSTS: [&str; 3] = ["s.test", "S.Test", "::1"];

fn arb_url() -> impl Strategy<Value = String> {
    (
        proptest::collection::vec(0..SEGS.len(), 0..5),
        prop_oneof![Just(""), Just("?k=1&j"), Just("#f"), Just("?a=1#b")],
        any::<bool>(),
    )
        .prop_map(|(segs, tail, bare)| {
            if bare && segs.is_empty() {
                return "*".to_owned();
            }
            let mut u: String = segs.iter().map(|i| format!("/{}", SEGS[*i])).collect();
            if u.is_empty() {
                u.push('/');
            }
            u.push_str(tail);
            u
        })
}

fn arb_rows() -> impl Strategy<Value = Vec<HistorySummary>> {
    proptest::collection::vec((0..HOSTS.len(), any::<bool>(), arb_url()), 1..40).prop_map(|v| {
        v.into_iter()
            .enumerate()
            .map(|(i, (h, http, url))| {
                let (scheme, port) = if http {
                    (Scheme::Http, 80)
                } else {
                    (Scheme::Https, 443)
                };
                row(i as i64 + 1, scheme, HOSTS[h], port, &url)
            })
            .collect()
    })
}

fn arb_view() -> impl Strategy<Value = ScopeView> {
    let rules = [
        ScopeRule::host("s.test").unwrap(),
        ScopeRule::default().with_path("/a").unwrap(),
        ScopeRule::default().with_path("re:/a(/.*)?").unwrap(),
        ScopeRule::host("::1").unwrap().with_ports("80").unwrap(),
        ScopeRule::default().with_path("/b/").unwrap(),
    ];
    (
        proptest::collection::vec(0..rules.len(), 0..3),
        proptest::collection::vec(0..rules.len(), 0..2),
        any::<bool>(),
    )
        .prop_map(move |(inc, exc, everything)| {
            let scope = Scope {
                include: inc.iter().map(|i| rules[*i].clone()).collect(),
                exclude: exc.iter().map(|i| rules[*i].clone()).collect(),
            };
            ScopeView::new(Arc::new(scope), everything)
        })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    /// Live inserts under one scope, then a rescope, give the map a fresh
    /// build under the new scope gives; a replay of rows it already has
    /// changes nothing; marks agree with the view; a capped map still
    /// counts every row.
    #[test]
    fn incremental_rescope_and_rebuild_agree(
        rows in arb_rows(),
        a in arb_view(),
        b in arb_view(),
        cap in 1usize..30,
    ) {
        let mut live = SiteMap::new();
        for r in &rows {
            live.insert(r, &a);
        }
        live.rescope(&b);
        let mut fresh = SiteMap::new();
        for r in &rows {
            fresh.insert(r, &b);
        }
        prop_assert_eq!(&live, &fresh);
        let before = live.clone();
        for r in &rows {
            prop_assert!(!live.insert(r, &b));
        }
        prop_assert_eq!(&live, &before);
        for i in 0..fresh.len() {
            let id = NodeId(i as u32);
            let n = fresh.node(id).unwrap();
            let o = fresh.origin_of(id).unwrap();
            let own = b.in_scope(o, &fresh.path(id));
            prop_assert_eq!(n.scope == ScopeMark::In, own, "{}", fresh.url(id));
            let below = n.children().iter().any(|c| {
                matches!(fresh.node(*c).unwrap().scope, ScopeMark::In | ScopeMark::Partial)
            });
            prop_assert_eq!(n.scope == ScopeMark::Partial, !own && below, "{}", fresh.url(id));
        }
        let mut small = SiteMap::with_cap(cap);
        for r in &rows {
            small.insert(r, &b);
        }
        prop_assert!(small.len() <= cap);
        prop_assert_eq!(small.rows(), rows.len() as u64);
        let counted: u64 = small
            .roots()
            .iter()
            .map(|r| small.node(*r).unwrap().stats.requests)
            .sum();
        prop_assert!(counted == rows.len() as u64 || small.is_truncated());
    }
}

/// A path of hundreds of thousands of segments builds no more nodes than
/// its first [`MAX_DEPTH`] (the node count is the bound); the insert stays
/// cheap. The budget is this thread's CPU time, not wall time: at load 8
/// the wall clock read 2.36 s for well under a second of work.
#[test]
fn huge_paths_are_cheap_and_bounded() {
    let huge: String = "/s".repeat(500_000);
    let slashes = "/".repeat(1_000_000);
    let long = format!("/{}", "x".repeat(4 << 20));
    let rows = [
        https(1, "s.test", &huge),
        https(2, "s.test", &slashes),
        https(3, "s.test", &long),
    ];
    let work = Work::start();
    let m = map_of(&rows);
    assert!(
        work.cpu() < Duration::from_secs(2),
        "{:?} CPU ({:?} wall)",
        work.cpu(),
        work.wall()
    );
    assert!(m.len() <= 2 * MAX_DEPTH + 2, "{}", m.len());
    // Per-path bounds clip those paths; the map is not full (QA-63).
    assert!(m.is_clipped());
    assert!(!m.is_truncated());
    assert_eq!(m.rows(), 3);
    let root = m.node(m.roots()[0]).unwrap();
    assert_eq!(root.stats.requests, 3);
}

/// `..`, `.` and encoded dots are labels, never resolved: the tree shows
/// what was sent.
#[test]
fn dot_segments_are_data() {
    let m = map_of(&[
        https(1, "s.test", "/a/../b"),
        https(2, "s.test", "/a/%2e%2e/b"),
        https(3, "s.test", "/b"),
    ]);
    let o = Origin::new(Scheme::Https, "s.test", 443);
    assert!(m.locate(&o, "/a/../b").is_some());
    assert!(m.locate(&o, "/a/%2e%2e/b").is_some());
    let b = m.node(m.locate(&o, "/b").unwrap()).unwrap();
    assert_eq!(b.stats.requests, 1, "not merged with /a/../b");
}

/// IPv6 origins: brackets in the label only; host rules match either way.
#[test]
fn ipv6_origins() {
    let mut m = map_of(&[row(1, Scheme::Http, "::1", 8080, "/x")]);
    let root = m.roots()[0];
    assert_eq!(m.node(root).unwrap().label(), "http://[::1]:8080");
    assert_eq!(m.url(root), "http://[::1]:8080/");
    m.rescope(&view(
        Scope::new().include(ScopeRule::host("[::1]").unwrap()),
    ));
    assert_eq!(m.node(root).unwrap().scope, ScopeMark::In);
}
