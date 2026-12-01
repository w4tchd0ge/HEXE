//! Comparer (H3): word and byte diffs of two raw buffers.
//!
//! Raw bytes are authoritative: [`compare`] reads two byte slices (item 1,
//! the *left* side, and item 2, the *right* side) and returns
//! [`Hunk`]s whose ranges are byte offsets into each side, never into a
//! decoded or displayed form. A hunk is one difference:
//!
//! - [`ChangeKind::Modified`]: bytes on both sides that differ;
//! - [`ChangeKind::Removed`]: bytes only item 1 has (its right range is the
//!   empty position in item 2 where they would go);
//! - [`ChangeKind::Added`]: bytes only item 2 has (left range empty).
//!
//! Everything between two hunks is equal on both sides and has the same
//! length, so the hunks alone describe the whole alignment.
//!
//! # Modes
//!
//! [`Mode::Bytes`] diffs byte by byte. [`Mode::Words`] first splits each side
//! into tokens ([`word_tokens`]): runs of word bytes (ASCII letters, digits,
//! `_`, and any byte ≥ 0x80, so UTF-8 text stays whole) and every other
//! non-whitespace byte on its own. Tokens are diffed as units (as git's
//! word diff does, whitespace is not a token, so matching spaces never
//! split a changed phrase), then the bytes between consecutive matched
//! tokens are compared: a changed run of tokens, or changed whitespace, is
//! a hunk, trimmed of the whitespace both sides share. A changed word is
//! therefore highlighted whole, and a whitespace-only change still shows.
//!
//! # Bounded work
//!
//! The diff is a hand-rolled linear-space Myers ([`myers`]) rather than the
//! `similar` crate: `similar` bounds its work only by a wall-clock deadline,
//! which makes results depend on machine load and cannot be tested, while
//! here every step is charged to a deterministic budget ([`Limits`]). Inputs
//! above [`Limits::max_input`] bytes (or [`Limits::max_tokens`] words) are
//! refused with a [`CompareError`]; past [`Limits::max_work`] the rest is
//! reported as coarse changed regions, and past [`Limits::max_hunks`] the
//! tail is folded into one hunk. Either way [`Comparison::coarse`] says so.
//! Nothing here panics on any input.
//!
//! # Cancelling
//!
//! [`compare_cancellable`] takes a flag the caller sets when the answer is
//! no longer wanted (a newer comparison superseded it): tokenising,
//! interning and the diff read it at fixed checkpoints and stop with
//! [`CompareError::Cancelled`].

pub(crate) mod myers;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::fmt;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};

use thiserror::Error;

/// Default largest side, in bytes.
pub const MAX_INPUT: usize = 8 * 1024 * 1024;
/// Default largest number of word tokens per side.
pub const MAX_TOKENS: usize = 1_000_000;
/// Default work budget (diagonal steps plus compared elements): about
/// 0.4 s of diff in a release build (measured, adversarial 32 KiB to 8 MiB
/// pairs: 0.35 to 0.6 s). Word mode also tokenises and interns every word
/// before the budget starts (linear, about 2 s for a million distinct
/// words a side); the engine runs one job at a time.
pub const MAX_WORK: u64 = 20_000_000;
/// Default largest number of hunks reported.
pub const MAX_HUNKS: usize = 20_000;

/// How the two sides are split before diffing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mode {
    /// Word tokens (see the module docs).
    Words,
    /// Single bytes.
    Bytes,
}

impl Mode {
    /// `Words` or `Bytes`, for titles.
    pub fn label(self) -> &'static str {
        match self {
            Mode::Words => "Words",
            Mode::Bytes => "Bytes",
        }
    }
}

/// One of the two compared items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    /// Item 1 (the left side).
    Left,
    /// Item 2 (the right side).
    Right,
}

impl fmt::Display for Side {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Side::Left => "1",
            Side::Right => "2",
        })
    }
}

/// What a difference is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChangeKind {
    /// Present on both sides, different.
    Modified,
    /// Only in item 1.
    Removed,
    /// Only in item 2.
    Added,
}

impl ChangeKind {
    /// Every kind, in legend order.
    pub const ALL: [ChangeKind; 3] = [ChangeKind::Modified, ChangeKind::Removed, ChangeKind::Added];

    /// `Modified`, `Removed`, `Added`.
    pub fn label(self) -> &'static str {
        match self {
            ChangeKind::Modified => "Modified",
            ChangeKind::Removed => "Removed",
            ChangeKind::Added => "Added",
        }
    }
}

/// One difference: byte ranges into item 1 and item 2.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Hunk {
    /// What changed.
    pub kind: ChangeKind,
    /// Bytes of item 1 (empty for [`ChangeKind::Added`]: where they would go).
    pub left: Range<usize>,
    /// Bytes of item 2 (empty for [`ChangeKind::Removed`]).
    pub right: Range<usize>,
}

impl Hunk {
    /// The range on `side`.
    pub fn on(&self, side: Side) -> Range<usize> {
        match side {
            Side::Left => self.left.clone(),
            Side::Right => self.right.clone(),
        }
    }
}

/// A highlighted byte range on one side.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DiffSpan {
    /// What changed.
    pub kind: ChangeKind,
    /// The bytes (never empty).
    pub range: Range<usize>,
    /// Index of the hunk it belongs to.
    pub hunk: usize,
}

/// How many hunks of each kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Counts {
    /// [`ChangeKind::Modified`] hunks.
    pub modified: usize,
    /// [`ChangeKind::Removed`] hunks.
    pub removed: usize,
    /// [`ChangeKind::Added`] hunks.
    pub added: usize,
}

/// The result of comparing two items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comparison {
    /// How the sides were split.
    pub mode: Mode,
    /// Length of item 1 in bytes.
    pub left_len: usize,
    /// Length of item 2 in bytes.
    pub right_len: usize,
    /// The differences, in order on both sides.
    pub hunks: Vec<Hunk>,
    /// True when a limit was hit: some regions are reported as one change
    /// although parts of them may match.
    pub coarse: bool,
}

impl Comparison {
    /// True when the items are byte-identical.
    pub fn is_identical(&self) -> bool {
        self.hunks.is_empty()
    }

    /// The non-empty highlighted ranges on `side`, in order.
    pub fn spans(&self, side: Side) -> Vec<DiffSpan> {
        self.hunks
            .iter()
            .enumerate()
            .filter_map(|(i, h)| {
                let range = h.on(side);
                (!range.is_empty()).then_some(DiffSpan {
                    kind: h.kind,
                    range,
                    hunk: i,
                })
            })
            .collect()
    }

    /// Hunks per kind.
    pub fn counts(&self) -> Counts {
        let mut c = Counts::default();
        for h in &self.hunks {
            match h.kind {
                ChangeKind::Modified => c.modified += 1,
                ChangeKind::Removed => c.removed += 1,
                ChangeKind::Added => c.added += 1,
            }
        }
        c
    }
}

/// Caps on input size and diff work (see the module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Largest side in bytes.
    pub max_input: usize,
    /// Largest number of word tokens per side ([`Mode::Words`]).
    pub max_tokens: usize,
    /// Work budget of the diff proper.
    pub max_work: u64,
    /// Most hunks reported; the tail is folded into the last one.
    pub max_hunks: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_input: MAX_INPUT,
            max_tokens: MAX_TOKENS,
            max_work: MAX_WORK,
            max_hunks: MAX_HUNKS,
        }
    }
}

/// Why two items were not compared.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CompareError {
    /// A side is larger than [`Limits::max_input`].
    #[error("item {side} is {len} bytes; the limit is {max}")]
    TooLarge {
        /// Which item.
        side: Side,
        /// Its length.
        len: usize,
        /// The limit.
        max: usize,
    },
    /// A side has more word tokens than [`Limits::max_tokens`].
    #[error("item {side} has more than {max} words; compare bytes instead")]
    TooManyWords {
        /// Which item.
        side: Side,
        /// The limit.
        max: usize,
    },
    /// The caller's cancellation flag was set (the answer is not wanted).
    #[error("cancelled")]
    Cancelled,
}

/// Tokens (or interned ids) between two reads of a cancellation flag.
const TOKEN_CHECK_EVERY: usize = 1 << 14;

/// True when `cancel` is set.
fn cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|c| c.load(Ordering::Relaxed))
}

/// Compares `left` (item 1) with `right` (item 2) under the default
/// [`Limits`].
pub fn compare(left: &[u8], right: &[u8], mode: Mode) -> Result<Comparison, CompareError> {
    compare_with(left, right, mode, &Limits::default())
}

/// Compares `left` with `right` under `limits`.
pub fn compare_with(
    left: &[u8],
    right: &[u8],
    mode: Mode,
    limits: &Limits,
) -> Result<Comparison, CompareError> {
    compare_inner(left, right, mode, limits, None)
}

/// [`compare_with`] that stops with [`CompareError::Cancelled`] soon after
/// `cancel` is set (see the module docs).
pub fn compare_cancellable(
    left: &[u8],
    right: &[u8],
    mode: Mode,
    limits: &Limits,
    cancel: &AtomicBool,
) -> Result<Comparison, CompareError> {
    compare_inner(left, right, mode, limits, Some(cancel))
}

fn compare_inner(
    left: &[u8],
    right: &[u8],
    mode: Mode,
    limits: &Limits,
    cancel: Option<&AtomicBool>,
) -> Result<Comparison, CompareError> {
    for (side, bytes) in [(Side::Left, left), (Side::Right, right)] {
        if bytes.len() > limits.max_input {
            return Err(CompareError::TooLarge {
                side,
                len: bytes.len(),
                max: limits.max_input,
            });
        }
    }
    let (changes, coarse) = match mode {
        Mode::Bytes => {
            let d = myers::diff_cancellable(left, right, limits.max_work, cancel);
            if d.cancelled {
                return Err(CompareError::Cancelled);
            }
            (d.changes, d.coarse)
        }
        Mode::Words => word_changes(left, right, limits, cancel)?,
    };
    if cancelled(cancel) {
        return Err(CompareError::Cancelled);
    }
    let (hunks, folded) = to_hunks(changes, limits.max_hunks);
    Ok(Comparison {
        mode,
        left_len: left.len(),
        right_len: right.len(),
        hunks,
        coarse: coarse || folded,
    })
}

/// Changed regions → hunks, folding everything past `max` into the last
/// one; the flag says whether anything was folded.
fn to_hunks(changes: Vec<(Range<usize>, Range<usize>)>, max: usize) -> (Vec<Hunk>, bool) {
    let max = max.max(1);
    let folded = changes.len() > max;
    let mut out: Vec<Hunk> = Vec::with_capacity(changes.len().min(max));
    for (left, right) in changes {
        if out.len() == max {
            if let Some(last) = out.last_mut() {
                last.left.end = left.end;
                last.right.end = right.end;
            }
            continue;
        }
        out.push(Hunk {
            kind: ChangeKind::Removed,
            left,
            right,
        });
    }
    for h in &mut out {
        h.kind = match (h.left.is_empty(), h.right.is_empty()) {
            (false, false) => ChangeKind::Modified,
            (false, true) => ChangeKind::Removed,
            _ => ChangeKind::Added,
        };
    }
    (out, folded)
}

/// True for bytes that belong to a word token.
fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80
}

/// True for the whitespace between tokens.
fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n')
}

/// The word tokens of `bytes` (see the module docs) as byte ranges, in
/// order, or `None` when there are more than `max`. Whitespace is not a
/// token: it is compared between matched tokens instead.
pub fn word_tokens(bytes: &[u8], max: usize) -> Option<Vec<Range<usize>>> {
    tokens(bytes, max, None).ok().flatten()
}

/// [`word_tokens`], checking `cancel` every [`TOKEN_CHECK_EVERY`] tokens.
fn tokens(
    bytes: &[u8],
    max: usize,
    cancel: Option<&AtomicBool>,
) -> Result<Option<Vec<Range<usize>>>, CompareError> {
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        if is_space(b) {
            i += 1;
            continue;
        }
        if out.len() >= max {
            return Ok(None);
        }
        if out.len() % TOKEN_CHECK_EVERY == 0 && cancelled(cancel) {
            return Err(CompareError::Cancelled);
        }
        let len = if is_word(b) {
            bytes
                .get(i..)
                .map_or(1, |rest| rest.iter().take_while(|&&c| is_word(c)).count())
        } else {
            1
        };
        let end = i + len.max(1);
        out.push(i..end);
        i = end;
    }
    Ok(Some(out))
}

/// Word mode: diff the tokens, then turn every stretch between two matched
/// tokens (a changed run of tokens, or only the whitespace between them)
/// into a changed region, trimmed of the whitespace both sides share.
#[allow(clippy::type_complexity)] // (changes, coarse), as `myers::Diff`
fn word_changes(
    left: &[u8],
    right: &[u8],
    limits: &Limits,
    cancel: Option<&AtomicBool>,
) -> Result<(Vec<(Range<usize>, Range<usize>)>, bool), CompareError> {
    let lt = tokens(left, limits.max_tokens, cancel)?.ok_or(CompareError::TooManyWords {
        side: Side::Left,
        max: limits.max_tokens,
    })?;
    let rt = tokens(right, limits.max_tokens, cancel)?.ok_or(CompareError::TooManyWords {
        side: Side::Right,
        max: limits.max_tokens,
    })?;
    let (lids, rids) = intern(left, &lt, right, &rt, cancel)?;
    let d = myers::diff_cancellable(&lids, &rids, limits.max_work, cancel);
    if d.cancelled {
        return Err(CompareError::Cancelled);
    }
    let mut out = Vec::new();
    // Byte positions just past the last matched token on each side.
    let (mut pa, mut pb) = (0usize, 0usize);
    let mut matched = |i: usize, j: usize, out: &mut Vec<_>| {
        if let (Some(a), Some(b)) = (lt.get(i), rt.get(j)) {
            region(left, pa..a.start, right, pb..b.start, out);
            pa = a.end;
            pb = b.end;
        }
    };
    let (mut i, mut j) = (0usize, 0usize);
    for (ra, rb) in &d.changes {
        while i < ra.start && j < rb.start {
            matched(i, j, &mut out);
            i += 1;
            j += 1;
        }
        i = ra.end;
        j = rb.end;
    }
    while i < lt.len() && j < rt.len() {
        matched(i, j, &mut out);
        i += 1;
        j += 1;
    }
    region(left, pa..left.len(), right, pb..right.len(), &mut out);
    Ok((out, d.coarse))
}

/// Records `a` × `b` as a changed region unless the bytes are equal, after
/// trimming the whitespace both ends share (words stay whole).
fn region(
    left: &[u8],
    a: Range<usize>,
    right: &[u8],
    b: Range<usize>,
    out: &mut Vec<(Range<usize>, Range<usize>)>,
) {
    let (Some(x), Some(y)) = (left.get(a.clone()), right.get(b.clone())) else {
        return;
    };
    if x == y {
        return;
    }
    let same_space = |(p, q): &(&u8, &u8)| p == q && is_space(**p);
    let pre = x.iter().zip(y).take_while(same_space).count();
    let room = x.len().min(y.len()) - pre;
    let suf = x
        .iter()
        .rev()
        .zip(y.iter().rev())
        .take(room)
        .take_while(same_space)
        .count();
    out.push((a.start + pre..a.end - suf, b.start + pre..b.end - suf));
}

/// Maps both sides' tokens to small integers (equal tokens, equal ids), so
/// the diff compares integers instead of slices; checks `cancel` every
/// [`TOKEN_CHECK_EVERY`] tokens.
#[allow(clippy::type_complexity)] // both sides' ids
fn intern<'a>(
    left: &'a [u8],
    lt: &[Range<usize>],
    right: &'a [u8],
    rt: &[Range<usize>],
    cancel: Option<&AtomicBool>,
) -> Result<(Vec<u32>, Vec<u32>), CompareError> {
    fn map<'a>(
        ids: &mut HashMap<&'a [u8], u32>,
        bytes: &'a [u8],
        toks: &[Range<usize>],
        cancel: Option<&AtomicBool>,
    ) -> Result<Vec<u32>, CompareError> {
        let mut out = Vec::with_capacity(toks.len());
        for (n, r) in toks.iter().enumerate() {
            if n % TOKEN_CHECK_EVERY == 0 && cancelled(cancel) {
                return Err(CompareError::Cancelled);
            }
            let tok = bytes.get(r.clone()).unwrap_or_default();
            let next = u32::try_from(ids.len()).unwrap_or(u32::MAX);
            out.push(*ids.entry(tok).or_insert(next));
        }
        Ok(out)
    }
    let mut ids: HashMap<&'a [u8], u32> = HashMap::new();
    let l = map(&mut ids, left, lt, cancel)?;
    let r = map(&mut ids, right, rt, cancel)?;
    Ok((l, r))
}
