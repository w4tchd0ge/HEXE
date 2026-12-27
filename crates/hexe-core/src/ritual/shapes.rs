//! The kinds of answer a run got (its **shapes**), counted: `500 · 301 B`
//! twice, `401 · 187 B` ninety-seven times.
//!
//! [`group`] sorts every payload row into one [`Shape`]: rows with the same
//! outcome whose lengths lie within the noise margin
//! ([`length_margin`]) of each other. Whether a row is *odd* is the run's
//! outlier rule ([`OutlierFlags`], one rule for the table's `▌` and the
//! shapes); a row that is odd for its time alone goes to one "slow" shape,
//! whatever it answered. The baseline row belongs to no shape.
//!
//! The grouping reads three numbers a row and never a byte of a response,
//! so a hostile target can only make *many* shapes: beyond [`MAX_SHAPES`]
//! the smallest are folded into one [`ShapeKind::Other`] a section, and
//! every row still belongs to exactly one shape. O(n log n) in the rows;
//! deterministic whatever order the results arrived in.

use std::collections::BTreeMap;

use super::metrics::{length_margin, OutlierFlags, Sample};

/// Most shapes [`group`] names in one section (odd, the rest); rows beyond
/// them are in the section's [`ShapeKind::Other`].
pub const MAX_SHAPES: usize = 12;

/// The answer of a request without a status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Outcome {
    /// A response with this status.
    Status(u16),
    /// The request timed out.
    TimedOut,
    /// It failed otherwise.
    Failed,
}

/// One row as the grouping reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShapeRow {
    /// The base request's row (in no shape).
    pub baseline: bool,
    /// What came back.
    pub outcome: Outcome,
    /// The response length.
    pub length: Option<u64>,
    /// How the row deviates from the run.
    pub flags: OutlierFlags,
}

impl ShapeRow {
    /// The row of `sample`, with its `flags`.
    pub fn new(sample: &Sample, timed_out: bool, baseline: bool, flags: OutlierFlags) -> Self {
        Self {
            baseline,
            outcome: match sample.outcome {
                Some(s) => Outcome::Status(s),
                None if timed_out => Outcome::TimedOut,
                None => Outcome::Failed,
            },
            length: sample.length,
            flags,
        }
    }
}

/// What the rows of a shape have in common.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShapeKind {
    /// The same outcome and, within the noise margin, the same length.
    Answer {
        /// The outcome.
        outcome: Outcome,
        /// The shortest and the longest response (`None`: no response).
        length: Option<(u64, u64)>,
    },
    /// Odd for their time alone.
    Slow,
    /// The shapes beyond [`MAX_SHAPES`], together: how many.
    Other(usize),
}

/// One kind of answer and how often it came.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Shape {
    /// It stands out from the run.
    pub odd: bool,
    /// What its rows share.
    pub kind: ShapeKind,
    /// Its rows.
    pub rows: usize,
}

impl Shape {
    /// Whether this is the shape `other` was in an earlier grouping of the
    /// same run: the same kind, the length ranges touching (a range grows
    /// as results arrive). What is odd changes with the run, so an answer
    /// may have changed its section; the folded rest of a section may not.
    fn continues(&self, other: &Shape) -> bool {
        match (self.kind, other.kind) {
            (
                ShapeKind::Answer { outcome, length },
                ShapeKind::Answer {
                    outcome: o,
                    length: l,
                },
            ) => {
                outcome == o
                    && match (length, l) {
                        (Some((a, b)), Some((c, d))) => a <= d && c <= b,
                        (None, None) => true,
                        _ => false,
                    }
            }
            (ShapeKind::Slow, ShapeKind::Slow) => true,
            (ShapeKind::Other(_), ShapeKind::Other(_)) => self.odd == other.odd,
            _ => false,
        }
    }
}

/// A run's shapes: the odd ones first, then the rest, each section with
/// its most frequent first; and the shape of every row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Shapes {
    /// The shapes, in display order.
    pub list: Vec<Shape>,
    /// Each row's place in `list` (`None`: the baseline).
    pub of: Vec<Option<u16>>,
}

impl Shapes {
    /// The place of the shape that `earlier` has become: in its own
    /// section if it is there, else in the other.
    pub fn find(&self, earlier: &Shape) -> Option<usize> {
        let place = |same: bool| {
            self.list
                .iter()
                .position(|s| (s.odd == earlier.odd) == same && s.continues(earlier))
        };
        place(true).or_else(|| place(false))
    }
}

/// A row's section and kind before the lengths are clustered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Bucket {
    Answer(Outcome),
    Slow,
}

/// Non-baseline rows keyed by (has outlier flags, bucket) to their
/// `(length, row index)` pairs, before the lengths are clustered.
type ShapeBuckets = BTreeMap<(bool, Bucket), Vec<(Option<u64>, usize)>>;

/// Groups `rows` into shapes.
pub fn group(rows: &[ShapeRow]) -> Shapes {
    // Rows of one section and outcome, then split where the lengths leave
    // the margin around the shortest of the cluster.
    let mut buckets: ShapeBuckets = BTreeMap::new();
    for (i, r) in rows.iter().enumerate() {
        if r.baseline {
            continue;
        }
        let bucket = if r.flags == OutlierFlags::TIME {
            Bucket::Slow
        } else {
            Bucket::Answer(r.outcome)
        };
        buckets
            .entry((!r.flags.is_empty(), bucket))
            .or_default()
            .push((r.length, i));
    }
    let mut found: Vec<(Shape, Vec<usize>)> = Vec::new();
    for ((odd, bucket), mut members) in buckets {
        let outcome = match bucket {
            Bucket::Slow => {
                let shape = Shape {
                    odd,
                    kind: ShapeKind::Slow,
                    rows: members.len(),
                };
                found.push((shape, members.into_iter().map(|(_, i)| i).collect()));
                continue;
            }
            Bucket::Answer(o) => o,
        };
        members.sort_unstable();
        let mut at: Option<Option<u64>> = None;
        for (length, i) in members {
            let joins = match (at, length) {
                (Some(Some(first)), Some(len)) => len - first <= length_margin(first),
                (Some(None), None) => true,
                _ => false,
            };
            match found.last_mut().filter(|_| joins) {
                Some((shape, ids)) => {
                    if let (ShapeKind::Answer { length: l, .. }, Some(len)) =
                        (&mut shape.kind, length)
                    {
                        *l = l.map(|(a, _)| (a, len));
                    }
                    shape.rows += 1;
                    ids.push(i);
                }
                None => {
                    at = Some(length);
                    let kind = ShapeKind::Answer {
                        outcome,
                        length: length.map(|n| (n, n)),
                    };
                    found.push((Shape { odd, kind, rows: 1 }, vec![i]));
                }
            }
        }
    }
    // Odd first; in a section the most frequent first (a stable sort: ties
    // keep the order of outcome and length).
    found.sort_by_key(|(s, _)| (!s.odd, std::cmp::Reverse(s.rows)));
    let mut out = Shapes {
        list: Vec::new(),
        of: vec![None; rows.len()],
    };
    for odd in [true, false] {
        let mut section: Vec<_> = found.iter().filter(|(s, _)| s.odd == odd).collect();
        let rest = if section.len() > MAX_SHAPES {
            section.split_off(MAX_SHAPES - 1)
        } else {
            Vec::new()
        };
        for (shape, ids) in section {
            out.push(*shape, ids);
        }
        if !rest.is_empty() {
            let ids: Vec<usize> = rest.iter().flat_map(|(_, ids)| ids).copied().collect();
            let shape = Shape {
                odd,
                kind: ShapeKind::Other(rest.len()),
                rows: ids.len(),
            };
            out.push(shape, &ids);
        }
    }
    out
}

impl Shapes {
    fn push(&mut self, shape: Shape, ids: &[usize]) {
        // At most `2 * MAX_SHAPES` shapes, so the place always fits.
        let place = u16::try_from(self.list.len()).ok();
        self.list.push(shape);
        for i in ids {
            if let Some(slot) = self.of.get_mut(*i) {
                *slot = place;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ritual::metrics::Distribution;
    use proptest::prelude::*;

    fn rows(samples: &[(Option<u16>, Option<u64>, u64)]) -> Vec<ShapeRow> {
        let mut d = Distribution::new();
        let samples: Vec<Sample> = samples
            .iter()
            .map(|(outcome, length, ms)| Sample {
                outcome: *outcome,
                length: *length,
                time_ms: Some(*ms),
            })
            .collect();
        for s in &samples {
            d.push(s);
        }
        let sum = d.summary(None);
        samples
            .iter()
            .map(|s| ShapeRow::new(s, false, false, sum.flags(s)))
            .collect()
    }

    #[test]
    fn odd_shapes_lead_and_the_herd_is_one_shape() {
        let mut s = vec![(Some(401), Some(187), 30); 40];
        s.push((Some(500), Some(301), 31));
        s.push((Some(200), Some(250), 32));
        s.push((Some(200), Some(262), 32));
        s.push((Some(401), Some(187), 2_400));
        let g = group(&rows(&s));
        let brief: Vec<(bool, ShapeKind, usize)> =
            g.list.iter().map(|s| (s.odd, s.kind, s.rows)).collect();
        assert_eq!(
            brief,
            vec![
                (
                    true,
                    ShapeKind::Answer {
                        outcome: Outcome::Status(200),
                        length: Some((250, 262))
                    },
                    2
                ),
                (
                    true,
                    ShapeKind::Answer {
                        outcome: Outcome::Status(500),
                        length: Some((301, 301))
                    },
                    1
                ),
                (true, ShapeKind::Slow, 1),
                (
                    false,
                    ShapeKind::Answer {
                        outcome: Outcome::Status(401),
                        length: Some((187, 187))
                    },
                    40
                ),
            ]
        );
        assert_eq!(g.of.first(), Some(&Some(3)));
        assert_eq!(g.of.last(), Some(&Some(2)));
    }

    #[test]
    fn the_baseline_is_in_no_shape_and_failures_have_their_own() {
        let none = OutlierFlags::default();
        let s = |o| Sample {
            outcome: o,
            length: None,
            time_ms: None,
        };
        let g = group(&[
            ShapeRow::new(&s(Some(200)), false, true, none),
            ShapeRow::new(&s(None), true, false, none),
            ShapeRow::new(&s(None), false, false, none),
        ]);
        assert_eq!(g.of, vec![None, Some(0), Some(1)]);
        assert_eq!(g.list.len(), 2);
    }

    #[test]
    fn a_shape_is_found_again_as_its_range_grows() {
        let shape = |a, b| Shape {
            odd: true,
            kind: ShapeKind::Answer {
                outcome: Outcome::Status(200),
                length: Some((a, b)),
            },
            rows: 1,
        };
        let now = Shapes {
            list: vec![shape(900, 900), shape(240, 262)],
            of: vec![],
        };
        assert_eq!(now.find(&shape(250, 250)), Some(1));
        assert_eq!(now.find(&shape(500, 500)), None);
        // It was usual when it was picked: found in the other section, but
        // one of its own section comes first.
        let usual = Shape {
            odd: false,
            ..shape(250, 250)
        };
        assert_eq!(now.find(&usual), Some(1));
        let both = Shapes {
            list: vec![shape(240, 262), usual],
            of: vec![],
        };
        assert_eq!(both.find(&usual), Some(1));
        assert_eq!(both.find(&shape(250, 250)), Some(0));
    }

    proptest! {
        /// Whatever came back: every payload row is in exactly one shape,
        /// the counts add up, the list is bounded and a length range never
        /// leaves the margin.
        #[test]
        fn every_row_is_counted_once(
            raw in proptest::collection::vec(
                (any::<Option<u16>>(), any::<Option<u64>>(), 0u64..5_000, any::<bool>()),
                0..300,
            )
        ) {
            let mut rs = rows(&raw.iter().map(|r| (r.0, r.1, r.2)).collect::<Vec<_>>());
            for (r, raw) in rs.iter_mut().zip(&raw) {
                r.baseline = raw.3;
            }
            let g = group(&rs);
            prop_assert!(g.list.len() <= 2 * MAX_SHAPES);
            let mut counts = vec![0usize; g.list.len()];
            for (r, of) in rs.iter().zip(&g.of) {
                prop_assert_eq!(of.is_none(), r.baseline);
                if let Some(k) = of {
                    counts[usize::from(*k)] += 1;
                }
            }
            for (s, n) in g.list.iter().zip(counts) {
                prop_assert_eq!(s.rows, n);
                if let ShapeKind::Answer { length: Some((a, b)), .. } = s.kind {
                    prop_assert!(b - a <= length_margin(a));
                }
            }
            // The order the results came in changes nothing.
            let mut back = rs.clone();
            back.reverse();
            prop_assert_eq!(group(&back).list, g.list);
        }
    }
}
