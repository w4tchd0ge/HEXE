#![allow(clippy::unwrap_used)]

use std::sync::atomic::{AtomicUsize, Ordering};

use proptest::prelude::*;

use super::*;
use crate::ritual::payload::{NumberRange, PayloadIter};

/// Requests as `(point, payload-as-string)` lists.
type Flat = Vec<Vec<(usize, String)>>;

fn flatten(plan: &AttackPlan, from: u64) -> Flat {
    plan.requests_from(from)
        .unwrap()
        .enumerate()
        .map(|(k, r)| {
            let r = r.unwrap();
            assert_eq!(r.index, from + k as u64);
            r.assignments
                .into_iter()
                .map(|a| (a.point, String::from_utf8(a.payload).unwrap()))
                .collect()
        })
        .collect()
}

/// Straightforward nested-loop reference for every attack type.
fn reference(kind: AttackType, points: usize, sets: &[Vec<String>]) -> Flat {
    let mut out = Vec::new();
    match kind {
        AttackType::Sniper => {
            for p in 0..points {
                for v in &sets[0] {
                    out.push(vec![(p, v.clone())]);
                }
            }
        }
        AttackType::BatteringRam => {
            for v in &sets[0] {
                out.push((0..points).map(|p| (p, v.clone())).collect());
            }
        }
        AttackType::Pitchfork => {
            let n = sets.iter().map(Vec::len).min().unwrap_or(0);
            for i in 0..n {
                out.push(
                    sets.iter()
                        .enumerate()
                        .map(|(j, s)| (j, s[i].clone()))
                        .collect(),
                );
            }
        }
        AttackType::ClusterBomb => {
            let mut combos: Vec<Vec<(usize, String)>> = vec![vec![]];
            // Last set varies slowest: build from the last set inwards.
            for (j, s) in sets.iter().enumerate() {
                let mut next = Vec::new();
                for v in s {
                    for c in &combos {
                        let mut c = c.clone();
                        c.push((j, v.clone()));
                        next.push(c);
                    }
                }
                combos = next;
            }
            if sets.iter().all(|s| !s.is_empty()) {
                out = combos;
            }
        }
    }
    out
}

fn lists(sets: &[Vec<String>]) -> Vec<PayloadSet> {
    sets.iter().map(PayloadSet::list).collect()
}

#[test]
fn cluster_bomb_first_point_varies_fastest() {
    let plan = AttackPlan::new(
        AttackType::ClusterBomb,
        2,
        vec![PayloadSet::list(["A", "B"]), PayloadSet::list(["1", "2"])],
    )
    .unwrap();
    assert_eq!(plan.total(), 4);
    let got: Vec<String> = flatten(&plan, 0)
        .into_iter()
        .map(|r| r.into_iter().map(|(_, v)| v).collect())
        .collect();
    assert_eq!(got, ["A1", "B1", "A2", "B2"]);
}

#[test]
fn sniper_walks_points_in_turn() {
    let plan = AttackPlan::new(AttackType::Sniper, 2, vec![PayloadSet::list(["x", "y"])]).unwrap();
    assert_eq!(
        flatten(&plan, 0),
        vec![
            vec![(0, "x".into())],
            vec![(0, "y".into())],
            vec![(1, "x".into())],
            vec![(1, "y".into())],
        ]
    );
    assert_eq!(flatten(&plan, 3), vec![vec![(1, "y".into())]]);
    assert!(flatten(&plan, 4).is_empty());
    assert_eq!(plan.request_at(2).unwrap().unwrap().assignments[0].point, 1);
    assert!(plan.request_at(99).unwrap().is_none());
}

#[test]
fn set_count_and_point_checks() {
    assert_eq!(
        AttackPlan::new(AttackType::Sniper, 0, vec![PayloadSet::Null(1)]).err(),
        Some(PlanError::NoPoints)
    );
    assert!(matches!(
        AttackPlan::new(AttackType::Pitchfork, 3, vec![PayloadSet::Null(1)]),
        Err(PlanError::WrongSetCount {
            needed: 3,
            got: 1,
            ..
        })
    ));
    assert!(matches!(
        AttackPlan::new(AttackType::Sniper, 1, vec![]),
        Err(PlanError::WrongSetCount { .. })
    ));
}

#[test]
fn absurd_totals_are_refused_not_overflowed() {
    let big = || PayloadSet::Numbers(NumberRange::new(0, i64::MAX));
    assert_eq!(
        AttackPlan::new(AttackType::ClusterBomb, 3, vec![big(), big(), big()]).err(),
        Some(PlanError::TooLarge)
    );
    assert_eq!(
        AttackPlan::new(AttackType::Sniper, 3, vec![big()]).err(),
        Some(PlanError::TooLarge)
    );
    // Huge but representable: still lazy, resumable near the end.
    let plan = AttackPlan::new(
        AttackType::ClusterBomb,
        2,
        vec![
            PayloadSet::Numbers(NumberRange::new(0, 999_999)),
            PayloadSet::Numbers(NumberRange::new(0, 999_999)),
        ],
    )
    .unwrap();
    assert_eq!(plan.total(), 1_000_000_000_000);
    let last = plan.request_at(plan.total() - 1).unwrap().unwrap();
    let vals: Vec<_> = last.assignments.iter().map(|a| a.payload.clone()).collect();
    assert_eq!(vals, vec![b"999999".to_vec(), b"999999".to_vec()]);
    let some = plan.request_at(1_234_567).unwrap().unwrap();
    let vals: Vec<_> = some.assignments.iter().map(|a| a.payload.clone()).collect();
    assert_eq!(vals, vec![b"234567".to_vec(), b"1".to_vec()]);
}

/// A custom generator that counts how often it is opened.
#[derive(Debug)]
struct Counting {
    n: u64,
    opened: AtomicUsize,
}

impl PayloadSource for Counting {
    fn name(&self) -> &str {
        "counting"
    }
    fn count(&self) -> PayloadCount {
        PayloadCount::Unknown
    }
    fn iter_from(&self, start: u64) -> Result<PayloadIter, PayloadError> {
        self.opened.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(
            (start..self.n).map(|i| Ok(i.to_string().into_bytes())),
        ))
    }
}

#[test]
fn unknown_counts_are_resolved_by_iterating() {
    let src = Arc::new(Counting {
        n: 5,
        opened: AtomicUsize::new(0),
    });
    let plan = AttackPlan::from_sources(AttackType::BatteringRam, 2, vec![src.clone()]).unwrap();
    assert_eq!(plan.total(), 5);
    assert_eq!(src.opened.load(Ordering::SeqCst), 1);
    assert_eq!(flatten(&plan, 3).len(), 2);
}

#[derive(Debug)]
struct Shrinking;

impl PayloadSource for Shrinking {
    fn name(&self) -> &str {
        "shrinking"
    }
    fn count(&self) -> PayloadCount {
        PayloadCount::Exact(3)
    }
    fn iter_from(&self, _start: u64) -> Result<PayloadIter, PayloadError> {
        Ok(Box::new(std::iter::once(Ok(b"only".to_vec()))))
    }
}

#[test]
fn a_shrinking_source_is_an_error_then_the_stream_ends() {
    let plan = AttackPlan::from_sources(AttackType::Sniper, 1, vec![Arc::new(Shrinking)]).unwrap();
    let got: Vec<_> = plan.requests_from(0).unwrap().collect();
    assert_eq!(got.len(), 2);
    assert!(got[0].is_ok());
    assert!(matches!(
        got[1],
        Err(PayloadError::Shrank {
            set: 0,
            expected: 3
        })
    ));
}

fn small_sets() -> impl Strategy<Value = Vec<Vec<String>>> {
    prop::collection::vec(prop::collection::vec("[a-c]{0,2}", 0..4), 1..4)
}

proptest! {
    #[test]
    fn every_type_matches_the_reference_and_resumes(
        sets in small_sets(),
        kind in prop_oneof![
            Just(AttackType::Sniper),
            Just(AttackType::BatteringRam),
            Just(AttackType::Pitchfork),
            Just(AttackType::ClusterBomb),
        ],
        extra_points in 0usize..3,
        resume in 0u64..80,
    ) {
        let points = match kind {
            AttackType::Sniper | AttackType::BatteringRam => 1 + extra_points,
            _ => sets.len(),
        };
        let sets: Vec<Vec<String>> = sets.into_iter().take(kind.sets_needed(points)).collect();
        let plan = AttackPlan::new(kind, points, lists(&sets)).unwrap();
        let want = reference(kind, points, &sets);
        prop_assert_eq!(plan.total(), want.len() as u64);
        let got = flatten(&plan, 0);
        prop_assert_eq!(&got, &want);
        let from = resume.min(plan.total());
        let tail = flatten(&plan, from);
        prop_assert_eq!(tail.as_slice(), &want[from as usize..]);
    }
}

/// CQ-11: a plan above [`MAX_REQUESTS`] is countable but never sendable,
/// and the refusal names the real maximum (CQ-7: it used to print
/// `u64::MAX`).
#[test]
fn a_plan_above_the_request_cap_is_not_sendable() {
    // The playtest's input: To = i64::MAX over two points (Sniper).
    let plan = AttackPlan::new(
        AttackType::Sniper,
        2,
        vec![PayloadSet::Numbers(NumberRange::new(1, i64::MAX))],
    )
    .unwrap();
    assert_eq!(plan.total(), 18_446_744_073_709_551_614);
    assert_eq!(plan.check_sendable(), Err(PlanError::TooLarge));
    assert_eq!(
        PlanError::TooLarge.to_string(),
        "the attack would send more than 100,000,000 requests"
    );
    // Exactly the cap is fine; one more is not.
    let cap = i64::try_from(MAX_REQUESTS).unwrap();
    let at = |to| {
        AttackPlan::new(
            AttackType::BatteringRam,
            1,
            vec![PayloadSet::Numbers(NumberRange::new(1, to))],
        )
        .unwrap()
        .check_sendable()
    };
    assert_eq!(at(cap), Ok(()));
    assert_eq!(at(cap + 1), Err(PlanError::TooLarge));
    // Extremes never wrap into a small, sendable count.
    for (from, to) in [
        (i64::MIN, i64::MAX),
        (i64::MAX, i64::MIN),
        (0, i64::MIN),
        (-1, i64::MAX),
    ] {
        let plan = AttackPlan::new(
            AttackType::BatteringRam,
            1,
            vec![PayloadSet::Numbers(NumberRange::new(from, to))],
        )
        .unwrap();
        assert_eq!(
            plan.check_sendable(),
            Err(PlanError::TooLarge),
            "{from} to {to}"
        );
    }
    // A negative (descending) range counts its real length.
    let down = AttackPlan::new(
        AttackType::BatteringRam,
        1,
        vec![PayloadSet::Numbers(NumberRange::new(5, -4))],
    )
    .unwrap();
    assert_eq!(down.total(), 10);
    assert_eq!(down.check_sendable(), Ok(()));
}
