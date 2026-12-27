//! `viewstate-without-mac` (SR8 record
//! `docs/design/scanner/checks/viewstate-without-mac.md`; medium · certain,
//! key host): an ASP.NET page whose `__VIEWSTATE` hidden field carries no
//! message authentication code, so a client can change what the server
//! deserializes on postback.
//!
//! A protected value is the serialized state **followed by** a keyed hash
//! (or it is encrypted and has no readable header at all). The check walks
//! the serialized tokens and looks only at where they end: state that fills
//! the value exactly has no hash. Bytes left over, a token it does not know,
//! a value cut short or split over several fields are all inconclusive or
//! protected, and quiet. The state is neither interpreted nor recorded.
//!
//! The token numbers in [`state_end`] are general knowledge of the
//! `ObjectStateFormatter` format, written without a document at hand and not
//! checked against a server (SR8.b); a wrong one ends in "inconclusive".

use base64::Engine as _;

use crate::findings::Severity;
use crate::http::Span;
use crate::plugin::{FindingSide, PassiveHit, PassiveInput};

use super::super::util;
use super::{markup, Native};

/// The most hidden inputs read before giving up on finding the field.
const MAX_FIELDS: usize = 256;

/// The check.
pub(super) fn check() -> Native {
    Native::new(
        "viewstate-without-mac",
        "ViewState without integrity protection",
        judge,
    )
}

fn judge(input: &PassiveInput<'_>) -> Vec<PassiveHit> {
    let Some(resp) = input.response.filter(|r| util::is_html(r)) else {
        return Vec::new();
    };
    let (body, base) = util::body(resp);
    // Almost no page has the field: one fast search settles those.
    if memchr::memmem::find(body, b"__VIEWSTATE").is_none() {
        return Vec::new();
    }
    let fields = markup::hidden_inputs(body, MAX_FIELDS);
    // Split state (`MaxPageStateFieldLength`) is not reassembled.
    if fields.iter().any(|h| h.name == b"__VIEWSTATEFIELDCOUNT") {
        return Vec::new();
    }
    let Some(field) = fields.iter().find(|h| h.name == b"__VIEWSTATE") else {
        return Vec::new();
    };
    let Ok(state) = base64::engine::general_purpose::STANDARD.decode(markup::unescape(field.value))
    else {
        return Vec::new();
    };
    if state_end(&state) != Some(state.len()) {
        return Vec::new();
    }
    vec![
        PassiveHit::new(
            "ViewState without integrity protection",
            Severity::Medium,
            0.9,
        )
        .detail(
            "The page's __VIEWSTATE field ends where its serialized state ends: no message authentication code follows. A client can change the state the server deserializes on postback. The value is not recorded.",
        )
        .span(
            FindingSide::Response,
            Span::new(base + field.range.0, base + field.range.1),
        ),
    ]
}

/// What still has to be read, innermost last.
enum Open {
    /// This many values.
    Values(usize),
    /// This many index + value pairs (a sparse array).
    Indexed(usize),
}

/// A forward-only reader; every method is `None` past the end.
struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn byte(&mut self) -> Option<u8> {
        let b = *self.b.get(self.at)?;
        self.at += 1;
        Some(b)
    }

    fn skip(&mut self, n: usize) -> Option<()> {
        let end = self.at.checked_add(n).filter(|e| *e <= self.b.len())?;
        self.at = end;
        Some(())
    }

    /// A 7-bit encoded length (at most five bytes).
    fn encoded(&mut self) -> Option<usize> {
        let mut n = 0u64;
        for shift in (0..35).step_by(7) {
            let b = self.byte()?;
            n |= u64::from(b & 0x7F) << shift;
            if b & 0x80 == 0 {
                return usize::try_from(n).ok();
            }
        }
        None
    }

    fn string(&mut self) -> Option<()> {
        let n = self.encoded()?;
        self.skip(n)
    }

    /// A type reference: a new name, or the index of one seen before.
    fn type_ref(&mut self) -> Option<()> {
        match self.byte()? {
            41 | 42 => self.string(),
            43 => self.encoded().map(|_| ()),
            _ => None,
        }
    }

    /// A count of items that take at least one byte each: more than the
    /// bytes left is malformed.
    fn count(&mut self) -> Option<usize> {
        self.encoded().filter(|n| *n <= self.b.len() - self.at)
    }
}

/// Where the serialized state in `b` ends, or `None` when it is not
/// complete, well-formed state (an encrypted value, an unknown token).
/// Iterative, and every step consumes a byte: linear, bounded by `b`.
fn state_end(b: &[u8]) -> Option<usize> {
    // Format marker and version.
    if !b.starts_with(&[0xFF, 0x01]) {
        return None;
    }
    let mut r = Reader { b, at: 2 };
    let mut open = vec![Open::Values(1)];
    while let Some(top) = open.last_mut() {
        match top {
            Open::Values(0) | Open::Indexed(0) => {
                open.pop();
                continue;
            }
            Open::Values(n) => *n -= 1,
            Open::Indexed(n) => {
                *n -= 1;
                r.encoded()?;
            }
        }
        match r.byte()? {
            // Null, empty string, zero, true, false, empty colour and unit.
            100..=104 | 12 | 28 => {}
            // Int16, byte, char.
            1 => r.skip(2)?,
            3 => r.skip(1)?,
            4 => match r.byte()? {
                0..=0x7F => {}
                0xC0..=0xDF => r.skip(1)?,
                0xE0..=0xEF => r.skip(2)?,
                _ => return None,
            },
            // Int32, known colour, reference to an earlier string.
            2 | 10 => {
                r.encoded()?;
            }
            31 => r.skip(1)?,
            // String, string kept for reference, serialized blob.
            5 | 30 | 50 => r.string()?,
            // Date, double; single, colour; unit (double and kind).
            6 | 7 => r.skip(8)?,
            8 | 9 => r.skip(4)?,
            27 => r.skip(12)?,
            // Enum value, type, value formatted as a string.
            11 => {
                r.type_ref()?;
                r.encoded()?;
            }
            25 => r.type_ref()?,
            40 => {
                r.type_ref()?;
                r.string()?;
            }
            // Pair and triplet.
            15 => open.push(Open::Values(2)),
            16 => open.push(Open::Values(3)),
            // Typed array, list, hash tables.
            20 => {
                r.type_ref()?;
                open.push(Open::Values(r.count()?));
            }
            22 => open.push(Open::Values(r.count()?)),
            23 | 24 => open.push(Open::Values(r.count()?.checked_mul(2)?)),
            21 => {
                for _ in 0..r.count()? {
                    r.string()?;
                }
            }
            // Sparse array: type, length, item count, index + value each.
            60 => {
                r.type_ref()?;
                r.encoded()?;
                open.push(Open::Indexed(r.count()?));
            }
            _ => return None,
        }
    }
    Some(r.at)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pair(Pair("1234567", null), ArrayList[0, "a", true]).
    const STATE: &[u8] = b"\xFF\x01\x0F\x0F\x05\x071234567\x64\x16\x03\x66\x05\x01a\x67";

    #[test]
    fn the_end_of_the_state_tells_a_hash_from_none() {
        assert_eq!(state_end(STATE), Some(STATE.len()));
        for hash in [16, 20, 32, 48, 64] {
            let mut v = STATE.to_vec();
            v.resize(STATE.len() + hash, 0x5A);
            assert_eq!(state_end(&v), Some(STATE.len()));
        }
    }

    #[test]
    fn cut_encrypted_or_unknown_state_is_inconclusive() {
        for cut in 0..STATE.len() {
            assert_eq!(state_end(&STATE[..cut]), None, "cut at {cut}");
        }
        assert_eq!(state_end(b"\x8a\x11\x64"), None);
        assert_eq!(state_end(b"\xFF\x01\xC8"), None);
        // A list that claims more items than there are bytes.
        assert_eq!(state_end(b"\xFF\x01\x16\xFF\xFF\xFF\xFF\x07\x64"), None);
    }

    #[test]
    fn deep_nesting_needs_no_stack() {
        let mut v = vec![0xFF, 0x01];
        v.resize(700_000, 0x0F);
        assert_eq!(state_end(&v), None);
    }

    proptest::proptest! {
        #[test]
        fn arbitrary_state_never_ends_past_its_bytes(
            tail in proptest::collection::vec(proptest::prop_oneof![0u8..=64, 100u8..=104, proptest::num::u8::ANY], 0..200),
        ) {
            let mut v = vec![0xFF, 0x01];
            v.extend_from_slice(&tail);
            if let Some(end) = state_end(&v) {
                proptest::prop_assert!(end <= v.len());
            }
        }
    }
}
