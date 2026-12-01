//! Byte-offset spans into a raw message buffer.
//!
//! Every parsed field of an [`HttpMessage`](super::HttpMessage) is a [`Span`]
//! pointing back into the authoritative raw bytes. Spans are half-open
//! (`start..end`) and always satisfy `start <= end <= buffer.len()` for the
//! buffer they were produced from.

use std::borrow::Cow;
use std::ops::Range;

/// A half-open byte range `start..end` into a raw message buffer.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Default,
    serde::Serialize,
    serde::Deserialize,
)]
pub struct Span {
    /// Inclusive start offset.
    pub start: usize,
    /// Exclusive end offset.
    pub end: usize,
}

impl Span {
    /// Creates a span; `end` is clamped so the span is never inverted.
    pub const fn new(start: usize, end: usize) -> Self {
        let end = if end < start { start } else { end };
        Self { start, end }
    }

    /// An empty span positioned at `at`.
    pub const fn empty(at: usize) -> Self {
        Self { start: at, end: at }
    }

    /// Number of bytes covered.
    pub const fn len(&self) -> usize {
        self.end - self.start
    }

    /// True if the span covers no bytes.
    pub const fn is_empty(&self) -> bool {
        self.start == self.end
    }

    /// True if `offset` lies inside the half-open range.
    pub const fn contains(&self, offset: usize) -> bool {
        self.start <= offset && offset < self.end
    }

    /// True if `other` lies entirely within `self`.
    pub const fn encloses(&self, other: Span) -> bool {
        self.start <= other.start && other.end <= self.end
    }

    /// True if the two spans share at least one byte.
    pub const fn overlaps(&self, other: Span) -> bool {
        self.start < other.end && other.start < self.end
    }

    /// The span as a `Range<usize>`.
    pub const fn range(&self) -> Range<usize> {
        self.start..self.end
    }

    /// The bytes this span covers in `buf`, or `None` if out of bounds.
    pub fn get<'a>(&self, buf: &'a [u8]) -> Option<&'a [u8]> {
        buf.get(self.start..self.end)
    }

    /// The bytes this span covers, or an empty slice if out of bounds.
    pub fn slice<'a>(&self, buf: &'a [u8]) -> &'a [u8] {
        self.get(buf).unwrap_or_default()
    }

    /// Lossy UTF-8 text of the covered bytes (view only; spans stay byte-exact).
    pub fn text<'a>(&self, buf: &'a [u8]) -> Cow<'a, str> {
        String::from_utf8_lossy(self.slice(buf))
    }

    /// Shifts the span right by `by` bytes (saturating).
    pub(crate) const fn offset(self, by: usize) -> Self {
        Self {
            start: self.start.saturating_add(by),
            end: self.end.saturating_add(by),
        }
    }
}

impl From<Range<usize>> for Span {
    fn from(r: Range<usize>) -> Self {
        Self::new(r.start, r.end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_never_inverts() {
        let s = Span::new(5, 2);
        assert_eq!(s, Span::empty(5));
        assert!(s.is_empty());
    }

    #[test]
    fn contains_is_half_open() {
        let s = Span::new(2, 4);
        assert!(!s.contains(1));
        assert!(s.contains(2));
        assert!(s.contains(3));
        assert!(!s.contains(4));
        assert!(!Span::empty(3).contains(3));
    }

    #[test]
    fn get_out_of_bounds_is_none() {
        let buf = b"abc";
        assert_eq!(Span::new(1, 3).get(buf), Some(&b"bc"[..]));
        assert_eq!(Span::new(1, 4).get(buf), None);
        assert_eq!(Span::new(1, 4).slice(buf), b"");
    }

    #[test]
    fn overlaps_and_encloses() {
        let a = Span::new(0, 4);
        assert!(a.overlaps(Span::new(3, 5)));
        assert!(!a.overlaps(Span::new(4, 5)));
        assert!(a.encloses(Span::new(1, 4)));
        assert!(!a.encloses(Span::new(1, 5)));
    }

    #[test]
    fn offset_shifts_both_ends() {
        assert_eq!(Span::new(1, 3).offset(10), Span::new(11, 13));
    }

    #[test]
    fn text_is_lossy() {
        let buf = [b'a', 0xff, b'b'];
        assert_eq!(Span::new(0, 3).text(&buf), "a\u{fffd}b");
    }
}
