//! Shared pieces of the delimiter and line operations: the delimiter
//! argument, the byte-exact item splitter, the character scanner and the
//! cancellation ticker.
//!
//! An *item* is a stretch of the input between two occurrences of the
//! delimiter (found left to right, never overlapping), exactly as bytes: no
//! decoding, no trimming, so joining the items with the delimiter gives the
//! input back. With an empty delimiter every *character* is an item: one
//! valid UTF-8 sequence, or one byte that is not part of one.

use std::ops::Range;

use memchr::memmem;

use crate::ops::{ArgKind, ArgSpec, ByteFormat, OpCx, OpError};

/// Longest delimiter, in bytes.
pub(super) const MAX_DELIMITER: usize = 64;
/// Most items an operation that holds them all (Sort) takes.
pub(super) const MAX_ITEMS: usize = 4_000_000;
/// Bytes of work between two cancellation checks.
pub(super) const CHECK_EVERY: usize = 64 * 1024;

/// Help line of a delimiter argument.
pub(super) const DELIMITER_HELP: &str =
    "Bytes between two items (\\n \\r \\t \\0 \\\\ \\xNN are escapes). Empty: every character is an item.";

/// The formats a delimiter may be written in.
pub(super) const DELIMITER_FORMATS: &[ByteFormat] = &[
    ByteFormat::Escaped,
    ByteFormat::Utf8,
    ByteFormat::Hex,
    ByteFormat::Base64,
];

/// A delimiter argument (bytes, written `escaped` by default).
pub(super) const fn delimiter_arg(
    key: &'static str,
    label: &'static str,
    help: &'static str,
    default: &'static str,
) -> ArgSpec<'static> {
    ArgSpec {
        key,
        label,
        help,
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bytes {
            max: MAX_DELIMITER,
            formats: DELIMITER_FORMATS,
            default_format: ByteFormat::Escaped,
            default,
        },
    }
}

/// A checkbox argument.
pub(super) const fn flag(
    key: &'static str,
    label: &'static str,
    help: &'static str,
    default: bool,
) -> ArgSpec<'static> {
    ArgSpec {
        key,
        label,
        help,
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default },
    }
}

/// `input[range]`, empty when the range is out of bounds (it never is for a
/// range an [`Items`] iterator produced).
pub(super) fn slice<'a>(input: &'a [u8], range: &Range<usize>) -> &'a [u8] {
    input.get(range.clone()).unwrap_or_default()
}

/// Length in bytes of the character at the start of `bytes`: a whole valid
/// UTF-8 sequence, or 1 for a byte that does not start one. 0 only when
/// `bytes` is empty.
pub(super) fn char_len(bytes: &[u8]) -> usize {
    let Some(&first) = bytes.first() else {
        return 0;
    };
    let want = match first {
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => return 1,
    };
    match bytes.get(..want) {
        Some(seq) if std::str::from_utf8(seq).is_ok() => want,
        _ => 1,
    }
}

/// Number of characters in `bytes` (see [`char_len`]).
pub(super) fn char_count(bytes: &[u8]) -> usize {
    bytes
        .utf8_chunks()
        .map(|c| c.valid().chars().count() + c.invalid().len())
        .sum()
}

/// Splits an input into items on a delimiter (empty: into characters).
#[derive(Debug, Clone)]
pub(super) struct Splitter {
    delimiter: Vec<u8>,
}

impl Splitter {
    /// A splitter on `delimiter`.
    pub(super) fn new(delimiter: &[u8]) -> Self {
        Self {
            delimiter: delimiter.to_vec(),
        }
    }

    /// The delimiter (what the kept items are joined with again).
    pub(super) fn delimiter(&self) -> &[u8] {
        &self.delimiter
    }

    /// The most items an input of `input_len` bytes can have.
    pub(super) fn max_items(&self, input_len: usize) -> usize {
        match self.delimiter.len() {
            0 => input_len,
            n => input_len / n + 1,
        }
    }

    /// The items of `input` as byte ranges, in order. An empty input is one
    /// empty item, or no item at all when the delimiter is empty.
    pub(super) fn items<'a>(&'a self, input: &'a [u8]) -> Items<'a> {
        Items {
            input,
            pos: 0,
            finder: (!self.delimiter.is_empty()).then(|| memmem::find_iter(input, &self.delimiter)),
            step: self.delimiter.len(),
            done: false,
        }
    }
}

/// Iterator over the items of an input (see [`Splitter::items`]).
pub(super) struct Items<'a> {
    input: &'a [u8],
    pos: usize,
    /// `None`: split into characters.
    finder: Option<memmem::FindIter<'a, 'a>>,
    step: usize,
    done: bool,
}

impl Iterator for Items<'_> {
    type Item = Range<usize>;

    fn next(&mut self) -> Option<Range<usize>> {
        if self.done {
            return None;
        }
        let Some(finder) = &mut self.finder else {
            let rest = self.input.get(self.pos..).unwrap_or_default();
            if rest.is_empty() {
                self.done = true;
                return None;
            }
            let start = self.pos;
            self.pos += char_len(rest).max(1);
            return Some(start..self.pos);
        };
        let start = self.pos;
        match finder.next() {
            Some(at) => {
                self.pos = at + self.step;
                Some(start..at)
            }
            None => {
                self.done = true;
                Some(start..self.input.len())
            }
        }
    }
}

/// Calls [`OpCx::check`] once per [`CHECK_EVERY`] bytes of work reported.
pub(super) struct Ticker<'a, 'c> {
    cx: &'a OpCx<'c>,
    since: usize,
}

impl<'a, 'c> Ticker<'a, 'c> {
    /// A ticker for the run `cx`.
    pub(super) fn new(cx: &'a OpCx<'c>) -> Self {
        Self { cx, since: 0 }
    }

    /// Reports `work` bytes of work; fails once the run is cancelled or
    /// past its deadline.
    pub(super) fn tick(&mut self, work: usize) -> Result<(), OpError> {
        self.since = self.since.saturating_add(work);
        if self.since >= CHECK_EVERY {
            self.since = 0;
            self.cx.check()?;
        }
        Ok(())
    }
}

/// `u64` from a length, saturating.
pub(super) fn wide(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}
