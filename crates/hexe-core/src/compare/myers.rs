//! Linear-space Myers diff (Myers 1986, "An O(ND) Difference Algorithm and
//! Its Variations", section 4b) with a deterministic work budget.
//!
//! [`diff`] finds a shortest edit script between two slices by divide and
//! conquer: strip the common prefix and suffix, find the *middle snake* of
//! what is left by searching forward and backward at once, and recurse on
//! both halves. Memory is `O(D)` for the two diagonal vectors; time is
//! `O((N + M) · D)`.
//!
//! The budget makes the cost independent of the input: every diagonal step
//! and every element a snake slides over costs one unit, the search depth
//! of one middle-snake call is capped at [`D_LIMIT`], and so is the
//! recursion depth. When any of them runs out, the sub-problem at hand is
//! reported as one changed region and the result is marked coarse: still
//! a correct diff (equal regions really are equal), just not a minimal
//! one. Adversarial inputs therefore cost at most the budget plus linear
//! prefix/suffix scans.
//!
//! A caller may also pass a cancellation flag: it is read every
//! [`CHECK_EVERY`] work units, and once set the budget is treated as spent
//! (the result is coarse and [`Diff::cancelled`] says why).

use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};

/// Work units between two reads of the cancellation flag (about a
/// millisecond of diff in a release build).
pub const CHECK_EVERY: u64 = 1 << 16;

/// Deepest middle-snake search (edit distance explored per call). Bounds the
/// diagonal vectors to `2 · D_LIMIT + 3` entries each.
pub const D_LIMIT: usize = 20_000;

/// Deepest recursion; each level roughly halves the edit distance, so a
/// real diff never gets near it.
const MAX_DEPTH: usize = 200;

/// Changed regions (`a` range, `b` range) in order, with the equal stretches
/// between them implied; adjacent changes are merged.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Diff {
    /// Non-equal regions, sorted and non-overlapping on both sides; at least
    /// one range of each pair is non-empty.
    pub changes: Vec<(Range<usize>, Range<usize>)>,
    /// True when a limit was hit and some region is reported coarsely.
    pub coarse: bool,
    /// True when the caller's cancellation flag stopped the search.
    pub cancelled: bool,
}

/// One diagonal vector, indexed by `k` in `-(limit + 1)..=(limit + 1)`.
#[derive(Debug)]
struct V {
    v: Vec<usize>,
    offset: isize,
}

impl V {
    fn new(limit: usize) -> Self {
        let offset = isize::try_from(limit.saturating_add(1)).unwrap_or(isize::MAX / 2);
        Self {
            v: vec![0; limit.saturating_mul(2).saturating_add(3)],
            offset,
        }
    }

    fn get(&self, k: isize) -> usize {
        usize::try_from(k + self.offset)
            .ok()
            .and_then(|i| self.v.get(i))
            .copied()
            .unwrap_or(0)
    }

    fn set(&mut self, k: isize, x: usize) {
        if let Some(slot) = usize::try_from(k + self.offset)
            .ok()
            .and_then(|i| self.v.get_mut(i))
        {
            *slot = x;
        }
    }
}

/// Diff state: the inputs, the two vectors, the budget and the output.
struct Ctx<'a, T> {
    a: &'a [T],
    b: &'a [T],
    vf: V,
    vb: V,
    /// Deepest search per middle-snake call.
    limit: usize,
    /// Work units left.
    work: u64,
    /// Read the cancellation flag once `work` drops to this.
    next_check: u64,
    /// Set by the caller when the answer is no longer wanted.
    cancel: Option<&'a AtomicBool>,
    out: Diff,
}

/// Diffs `a` against `b`, spending at most about `max_work` units on the
/// search (see the module docs); stops early (coarse, [`Diff::cancelled`])
/// soon after `cancel` is set.
pub fn diff_cancellable<T: PartialEq>(
    a: &[T],
    b: &[T],
    max_work: u64,
    cancel: Option<&AtomicBool>,
) -> Diff {
    let limit = (a.len().saturating_add(b.len()) / 2 + 2).min(D_LIMIT);
    let mut ctx = Ctx {
        a,
        b,
        vf: V::new(limit),
        vb: V::new(limit),
        limit,
        work: max_work,
        next_check: max_work,
        cancel,
        out: Diff::default(),
    };
    ctx.poll_cancel();
    ctx.conquer(0..a.len(), 0..b.len(), 0);
    ctx.out
}

/// `usize` → `isize` for lengths (slices never exceed `isize::MAX`).
fn signed(n: usize) -> isize {
    isize::try_from(n).unwrap_or(isize::MAX)
}

/// `isize` → `usize` for coordinates known to be non-negative.
fn unsigned(n: isize) -> usize {
    usize::try_from(n).unwrap_or(0)
}

impl<T: PartialEq> Ctx<'_, T> {
    fn spend(&mut self, n: usize) -> bool {
        let n = u64::try_from(n).unwrap_or(u64::MAX);
        if self.work < n {
            self.work = 0;
            return false;
        }
        self.work -= n;
        self.poll_cancel();
        !self.out.cancelled
    }

    /// At each checkpoint, reads the cancellation flag; once it is set the
    /// budget is spent.
    fn poll_cancel(&mut self) {
        if self.work <= self.next_check {
            self.next_check = self.work.saturating_sub(CHECK_EVERY);
            if self.cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                self.out.cancelled = true;
                self.work = 0;
            }
        }
    }

    /// Records a changed region, merging it into the previous one when they
    /// touch.
    fn change(&mut self, a: Range<usize>, b: Range<usize>) {
        if a.is_empty() && b.is_empty() {
            return;
        }
        if let Some((pa, pb)) = self.out.changes.last_mut() {
            if pa.end == a.start && pb.end == b.start {
                pa.end = a.end;
                pb.end = b.end;
                return;
            }
        }
        self.out.changes.push((a, b));
    }

    fn prefix(&self, a: &Range<usize>, b: &Range<usize>) -> usize {
        let (Some(x), Some(y)) = (self.a.get(a.clone()), self.b.get(b.clone())) else {
            return 0;
        };
        x.iter().zip(y).take_while(|(p, q)| p == q).count()
    }

    fn suffix(&self, a: &Range<usize>, b: &Range<usize>) -> usize {
        let (Some(x), Some(y)) = (self.a.get(a.clone()), self.b.get(b.clone())) else {
            return 0;
        };
        x.iter()
            .rev()
            .zip(y.iter().rev())
            .take_while(|(p, q)| p == q)
            .count()
    }

    fn conquer(&mut self, mut a: Range<usize>, mut b: Range<usize>, depth: usize) {
        let p = self.prefix(&a, &b);
        a.start += p;
        b.start += p;
        let s = self.suffix(&a, &b);
        a.end -= s;
        b.end -= s;
        // Linear scans are charged but never refused.
        self.work = self.work.saturating_sub(u64::try_from(p + s).unwrap_or(0));
        self.poll_cancel();
        if a.is_empty() || b.is_empty() {
            self.change(a, b);
            return;
        }
        if depth >= MAX_DEPTH || self.work == 0 {
            self.out.coarse = true;
            self.change(a, b);
            return;
        }
        match self.middle_snake(&a, &b) {
            // A split must make both halves smaller and stay in the box;
            // anything else would recurse forever, so it is reported whole.
            Some((x, y))
                if (x, y) != (a.start, b.start)
                    && (x, y) != (a.end, b.end)
                    && (a.start..=a.end).contains(&x)
                    && (b.start..=b.end).contains(&y) =>
            {
                self.conquer(a.start..x, b.start..y, depth + 1);
                self.conquer(x..a.end, y..b.end, depth + 1);
            }
            _ => {
                self.out.coarse = true;
                self.change(a, b);
            }
        }
    }

    /// The start of the middle snake of `a` × `b` (absolute indices), or
    /// `None` when the budget or the search depth ran out.
    fn middle_snake(&mut self, a: &Range<usize>, b: &Range<usize>) -> Option<(usize, usize)> {
        let n = a.len();
        let m = b.len();
        let (sn, sm) = (signed(n), signed(m));
        let delta = sn - sm;
        let odd = delta & 1 == 1;
        self.vf.set(1, 0);
        self.vb.set(1, 0);
        let d_max = signed((n + m).div_ceil(2).min(self.limit));
        for d in 0..=d_max {
            // Forward.
            let mut k = d;
            while k >= -d {
                let mut x = if k == -d || (k != d && self.vf.get(k - 1) < self.vf.get(k + 1)) {
                    self.vf.get(k + 1)
                } else {
                    self.vf.get(k - 1) + 1
                };
                let y = unsigned(signed(x) - k);
                let (x0, y0) = (x, y);
                let mut slide = 0;
                if x < n && y < m {
                    slide = self.prefix(&(a.start + x..a.end), &(b.start + y..b.end));
                    x += slide;
                }
                if !self.spend(1 + slide) {
                    return None;
                }
                self.vf.set(k, x);
                if odd && (k - delta).abs() < d && self.vf.get(k) + self.vb.get(-(k - delta)) >= n {
                    return Some((x0 + a.start, y0 + b.start));
                }
                k -= 2;
            }
            // Backward.
            let mut k = d;
            while k >= -d {
                let mut x = if k == -d || (k != d && self.vb.get(k - 1) < self.vb.get(k + 1)) {
                    self.vb.get(k + 1)
                } else {
                    self.vb.get(k - 1) + 1
                };
                let mut y = unsigned(signed(x) - k);
                let mut slide = 0;
                if x < n && y < m {
                    slide = self.suffix(&(a.start..a.start + n - x), &(b.start..b.start + m - y));
                    x += slide;
                    y += slide;
                }
                if !self.spend(1 + slide) {
                    return None;
                }
                self.vb.set(k, x);
                if !odd && (k - delta).abs() <= d && self.vb.get(k) + self.vf.get(-(k - delta)) >= n
                {
                    return Some((a.start + n.saturating_sub(x), b.start + m.saturating_sub(y)));
                }
                k -= 2;
            }
        }
        None
    }
}
