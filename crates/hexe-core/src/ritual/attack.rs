//! Attack types and the request plan (checklist F3).
//!
//! An [`AttackPlan`] maps request numbers `0..total` to payload assignments
//! for the four attack types:
//!
//! - [`AttackType::Sniper`]: one payload set; each point in turn gets every
//!   payload while the others keep their base value. `total = points × n`.
//!   Request `i` uses point `i / n`, payload `i % n`.
//! - [`AttackType::BatteringRam`]: one set; the same payload in every point.
//!   `total = n`.
//! - [`AttackType::Pitchfork`]: one set per point, advanced in lock-step;
//!   stops at the shortest. `total = min(nⱼ)`.
//! - [`AttackType::ClusterBomb`]: one set per point, every combination. The
//!   *first* point varies fastest (`A1 B1 A2 B2 …` for sets
//!   `AB` × `12`). `total = ∏ nⱼ`.
//!
//! Plans are lazy: [`AttackPlan::requests_from`] starts at any index without
//! generating the requests before it (beyond what a file source must skip),
//! so a paused or interrupted attack resumes exactly where it stopped.
//!
//! Counts are resolved once, when the plan is built: sources that cannot
//! count themselves (files, custom generators) are iterated once to count,
//! up to [`MAX_COUNTED`] payloads. Totals are computed in `u128` with checked
//! arithmetic and refused above `u64::MAX` ([`PlanError::TooLarge`]), so
//! nothing overflows, wraps or saturates. An attack that would send more
//! than [`MAX_REQUESTS`] is refused the same way before it starts
//! ([`AttackPlan::check_sendable`], CQ-11). Building a plan may do blocking
//! file I/O; call it off the async runtime.

use std::sync::Arc;

use super::payload::{PayloadCount, PayloadError, PayloadIter, PayloadSet, PayloadSource};

/// Most payloads a source is iterated for when it cannot count itself.
pub const MAX_COUNTED: u64 = 100_000_000;

/// Most requests one attack may send (CQ-11): a count no run can finish is
/// refused before anything is sent, instead of started after the usual
/// confirm.
pub const MAX_REQUESTS: u64 = 100_000_000;

/// `100000000` as `100,000,000` (the refusal names the real maximum).
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// How payloads are distributed over insertion points.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum AttackType {
    /// One set, one point at a time.
    #[default]
    Sniper,
    /// One set, same payload in every point.
    BatteringRam,
    /// One set per point, in lock-step.
    Pitchfork,
    /// One set per point, every combination.
    ClusterBomb,
}

impl AttackType {
    /// How many payload sets the type needs for `points` insertion points.
    pub const fn sets_needed(self, points: usize) -> usize {
        match self {
            Self::Sniper | Self::BatteringRam => 1,
            Self::Pitchfork | Self::ClusterBomb => points,
        }
    }

    /// Display name.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Sniper => "Sniper",
            Self::BatteringRam => "Battering ram",
            Self::Pitchfork => "Pitchfork",
            Self::ClusterBomb => "Cluster bomb",
        }
    }
}

/// Why a plan could not be built.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PlanError {
    /// The template has no insertion points.
    #[error("no insertion points")]
    NoPoints,
    /// The number of payload sets does not fit the attack type.
    #[error("{kind} needs {needed} payload set(s), got {got}")]
    WrongSetCount {
        /// Attack type label.
        kind: &'static str,
        /// Sets needed.
        needed: usize,
        /// Sets given.
        got: usize,
    },
    /// The attack would send more than [`MAX_REQUESTS`] requests.
    #[error("the attack would send more than {} requests", grouped(MAX_REQUESTS))]
    TooLarge,
    /// A source without a count produced more than [`MAX_COUNTED`] payloads.
    #[error("payload set {} has more than {MAX_COUNTED} payloads", super::ordinal(.set))]
    SetTooLarge {
        /// Index of the set.
        set: usize,
    },
    /// A payload source failed.
    #[error(transparent)]
    Payload(#[from] PayloadError),
}

/// One request of an attack: which payload goes into which point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedRequest {
    /// Request number, `0..total`.
    pub index: u64,
    /// `(point, set, raw payload)` for every point that gets a payload, in
    /// point order. Points not listed keep their base value (Sniper).
    pub assignments: Vec<Assignment>,
}

/// A raw payload destined for one insertion point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assignment {
    /// Insertion point index (in span order).
    pub point: usize,
    /// Payload set the payload came from.
    pub set: usize,
    /// The raw payload, before processing and encoding.
    pub payload: Vec<u8>,
}

/// A counted, indexable attack plan. Cheap to clone.
#[derive(Debug, Clone)]
pub struct AttackPlan {
    kind: AttackType,
    points: usize,
    sets: Vec<Arc<dyn PayloadSource>>,
    counts: Vec<u64>,
    total: u64,
}

impl AttackPlan {
    /// Builds and counts the plan. May iterate file and custom sources once
    /// (blocking I/O).
    pub fn new(kind: AttackType, points: usize, sets: Vec<PayloadSet>) -> Result<Self, PlanError> {
        let sets = sets
            .into_iter()
            .map(|s| Arc::new(s) as Arc<dyn PayloadSource>)
            .collect();
        Self::from_sources(kind, points, sets)
    }

    /// Like [`new`](Self::new) for arbitrary sources.
    pub fn from_sources(
        kind: AttackType,
        points: usize,
        sets: Vec<Arc<dyn PayloadSource>>,
    ) -> Result<Self, PlanError> {
        if points == 0 {
            return Err(PlanError::NoPoints);
        }
        let needed = kind.sets_needed(points);
        if sets.len() != needed {
            return Err(PlanError::WrongSetCount {
                kind: kind.label(),
                needed,
                got: sets.len(),
            });
        }
        let counts = sets
            .iter()
            .enumerate()
            .map(|(i, s)| resolve_count(i, s.as_ref()))
            .collect::<Result<Vec<u64>, PlanError>>()?;
        let wide: Vec<u128> = counts.iter().map(|&c| u128::from(c)).collect();
        let total: u128 = match kind {
            AttackType::Sniper => wide
                .first()
                .copied()
                .unwrap_or(0)
                .checked_mul(u128::try_from(points).map_err(|_| PlanError::TooLarge)?)
                .ok_or(PlanError::TooLarge)?,
            AttackType::BatteringRam => wide.first().copied().unwrap_or(0),
            AttackType::Pitchfork => wide.iter().copied().min().unwrap_or(0),
            AttackType::ClusterBomb => wide
                .iter()
                .try_fold(1u128, |acc, &c| acc.checked_mul(c))
                .ok_or(PlanError::TooLarge)?,
        };
        let total = u64::try_from(total).map_err(|_| PlanError::TooLarge)?;
        Ok(Self {
            kind,
            points,
            sets,
            counts,
            total,
        })
    }

    /// Refuses a plan no run can finish: more than [`MAX_REQUESTS`]
    /// requests (CQ-11). Checked before an attack is prepared for sending;
    /// the plan itself stays countable and indexable above it.
    pub fn check_sendable(&self) -> Result<(), PlanError> {
        if self.total > MAX_REQUESTS {
            return Err(PlanError::TooLarge);
        }
        Ok(())
    }

    /// The attack type.
    pub fn kind(&self) -> AttackType {
        self.kind
    }

    /// Number of requests the attack sends.
    pub fn total(&self) -> u64 {
        self.total
    }

    /// Payload count of each set, as counted when the plan was built.
    pub fn set_counts(&self) -> &[u64] {
        &self.counts
    }

    /// Number of insertion points.
    pub fn points(&self) -> usize {
        self.points
    }

    /// The request with number `index`, if any. Prefer
    /// [`requests_from`](Self::requests_from) for runs of requests.
    pub fn request_at(&self, index: u64) -> Result<Option<PlannedRequest>, PayloadError> {
        self.requests_from(index)?.next().transpose()
    }

    /// Requests `start..total` in order. Opening the first iterators may do
    /// blocking I/O; errors while iterating end the stream after being
    /// yielded once.
    pub fn requests_from(&self, start: u64) -> Result<RequestIter, PayloadError> {
        let start = start.min(self.total);
        let state = if start >= self.total {
            State::Done
        } else {
            match self.kind {
                AttackType::Sniper => {
                    let n = self.counts.first().copied().unwrap_or(0);
                    // `total > start >= 0` implies `n > 0`.
                    let point = usize::try_from(start / n).unwrap_or(usize::MAX);
                    let at = start % n;
                    State::Sniper {
                        point,
                        pos: at,
                        iter: self.open(0, at)?,
                    }
                }
                AttackType::BatteringRam | AttackType::Pitchfork => State::Parallel {
                    iters: (0..self.sets.len())
                        .map(|j| self.open(j, start))
                        .collect::<Result<_, _>>()?,
                },
                AttackType::ClusterBomb => {
                    let mut rest = start;
                    let mut pos = Vec::with_capacity(self.counts.len());
                    for &n in &self.counts {
                        pos.push(rest % n);
                        rest /= n;
                    }
                    let mut iters = Vec::with_capacity(pos.len());
                    let mut current = Vec::with_capacity(pos.len());
                    for (j, &p) in pos.iter().enumerate() {
                        let mut it = self.open(j, p)?;
                        current.push(self.pull(j, &mut it)?);
                        iters.push(it);
                    }
                    State::Cluster {
                        pos,
                        iters,
                        current,
                    }
                }
            }
        };
        Ok(RequestIter {
            plan: self.clone(),
            next: start,
            state,
        })
    }

    fn open(&self, set: usize, start: u64) -> Result<PayloadIter, PayloadError> {
        match self.sets.get(set) {
            Some(s) => s.iter_from(start),
            None => Ok(Box::new(std::iter::empty())),
        }
    }

    /// Next payload of set `j`; a source that ends before its counted size
    /// is an error.
    fn pull(&self, j: usize, it: &mut PayloadIter) -> Result<Vec<u8>, PayloadError> {
        it.next().unwrap_or_else(|| {
            Err(PayloadError::Shrank {
                set: j,
                expected: self.counts.get(j).copied().unwrap_or(0),
            })
        })
    }
}

fn resolve_count(i: usize, s: &dyn PayloadSource) -> Result<u64, PlanError> {
    if let PayloadCount::Exact(n) = s.count() {
        return Ok(n);
    }
    let mut n = 0u64;
    for item in s.iter_from(0)? {
        item?;
        n += 1;
        if n > MAX_COUNTED {
            return Err(PlanError::SetTooLarge { set: i });
        }
    }
    Ok(n)
}

enum State {
    Sniper {
        point: usize,
        pos: u64,
        iter: PayloadIter,
    },
    Parallel {
        iters: Vec<PayloadIter>,
    },
    Cluster {
        pos: Vec<u64>,
        iters: Vec<PayloadIter>,
        current: Vec<Vec<u8>>,
    },
    Done,
}

/// Lazy iterator over an attack's requests (see [`AttackPlan::requests_from`]).
pub struct RequestIter {
    plan: AttackPlan,
    next: u64,
    state: State,
}

impl std::fmt::Debug for RequestIter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RequestIter")
            .field("kind", &self.plan.kind)
            .field("next", &self.next)
            .field("total", &self.plan.total)
            .finish()
    }
}

impl RequestIter {
    /// Index of the next request this iterator yields.
    pub fn next_index(&self) -> u64 {
        self.next
    }

    fn step(&mut self) -> Result<Option<Vec<Assignment>>, PayloadError> {
        if self.next >= self.plan.total {
            self.state = State::Done;
        }
        let plan = &self.plan;
        match &mut self.state {
            State::Done => Ok(None),
            State::Sniper { point, pos, iter } => {
                let n = plan.counts.first().copied().unwrap_or(0);
                if *pos >= n {
                    *point += 1;
                    *pos = 0;
                    *iter = plan.open(0, 0)?;
                }
                let payload = plan.pull(0, iter)?;
                *pos += 1;
                Ok(Some(vec![Assignment {
                    point: *point,
                    set: 0,
                    payload,
                }]))
            }
            State::Parallel { iters } => {
                let mut payloads = Vec::with_capacity(iters.len());
                for (j, it) in iters.iter_mut().enumerate() {
                    payloads.push(plan.pull(j, it)?);
                }
                Ok(Some(if plan.kind == AttackType::BatteringRam {
                    let p = payloads.pop().unwrap_or_default();
                    (0..plan.points)
                        .map(|point| Assignment {
                            point,
                            set: 0,
                            payload: p.clone(),
                        })
                        .collect()
                } else {
                    payloads
                        .into_iter()
                        .enumerate()
                        .map(|(j, payload)| Assignment {
                            point: j,
                            set: j,
                            payload,
                        })
                        .collect()
                }))
            }
            State::Cluster {
                pos,
                iters,
                current,
            } => {
                let out = current
                    .iter()
                    .enumerate()
                    .map(|(j, p)| Assignment {
                        point: j,
                        set: j,
                        payload: p.clone(),
                    })
                    .collect();
                // Advance the odometer unless this was the last request.
                if self.next + 1 < plan.total {
                    for j in 0..pos.len() {
                        let n = plan.counts.get(j).copied().unwrap_or(0);
                        let (Some(p), Some(it), Some(cur)) =
                            (pos.get_mut(j), iters.get_mut(j), current.get_mut(j))
                        else {
                            break;
                        };
                        *p += 1;
                        if *p < n {
                            *cur = plan.pull(j, it)?;
                            break;
                        }
                        // Wrap this digit and carry into the next one.
                        *p = 0;
                        *it = plan.open(j, 0)?;
                        *cur = plan.pull(j, it)?;
                    }
                }
                Ok(Some(out))
            }
        }
    }
}

impl Iterator for RequestIter {
    type Item = Result<PlannedRequest, PayloadError>;

    fn next(&mut self) -> Option<Self::Item> {
        match self.step() {
            Ok(Some(assignments)) => {
                let index = self.next;
                self.next += 1;
                Some(Ok(PlannedRequest { index, assignments }))
            }
            Ok(None) => None,
            Err(e) => {
                self.state = State::Done;
                self.next = self.plan.total;
                Some(Err(e))
            }
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let left = usize::try_from(self.plan.total.saturating_sub(self.next)).ok();
        (0, left)
    }
}

#[cfg(test)]
mod tests;
