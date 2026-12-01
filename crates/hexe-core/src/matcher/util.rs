//! Byte-level helpers shared by the matchers: substring search (for `reflect`)
//! and a bounded body-similarity ratio (for `diff`/calibration). Everything
//! operates on raw bytes and is panic-free on hostile, huge or non-UTF-8 input.

use std::collections::HashSet;

/// How many bytes of a body are sampled for the similarity ratio. Trigrams past
/// this are ignored so a multi-megabyte body cannot blow up the comparison.
pub(crate) const SIMILARITY_SAMPLE_BYTES: usize = 256 * 1024;

/// Finds `needle` in `haystack`, returning the start offset of the first match.
/// Empty needles never match.
pub(crate) fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    memchr::memmem::find(haystack, needle)
}

/// Case-insensitive ASCII search: finds `needle` in `haystack` ignoring ASCII
/// case, returning the start offset. Non-ASCII bytes compare by value. Empty
/// needles never match.
pub(crate) fn find_bytes_ascii_ci(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    let first = needle[0].to_ascii_lowercase();
    let last = haystack.len() - needle.len();
    for start in 0..=last {
        if haystack[start].to_ascii_lowercase() != first {
            continue;
        }
        if haystack[start..start + needle.len()]
            .iter()
            .zip(needle)
            .all(|(h, n)| h.eq_ignore_ascii_case(n))
        {
            return Some(start);
        }
    }
    None
}

/// Finds `needle` in `haystack`, honouring `case_insensitive` ASCII folding.
pub(crate) fn find(haystack: &[u8], needle: &[u8], case_insensitive: bool) -> Option<usize> {
    if case_insensitive {
        find_bytes_ascii_ci(haystack, needle)
    } else {
        find_bytes(haystack, needle)
    }
}

/// The set of byte trigrams in `data` (sampled to a bound).
fn trigrams(data: &[u8]) -> HashSet<[u8; 3]> {
    let data = &data[..data.len().min(SIMILARITY_SAMPLE_BYTES)];
    let mut set = HashSet::new();
    if data.len() < 3 {
        // Degenerate: hash the whole short slice padded, so two short bodies
        // still compare meaningfully.
        let mut key = [0u8; 3];
        for (i, b) in data.iter().enumerate() {
            key[i] = *b;
        }
        set.insert(key);
        return set;
    }
    for w in data.windows(3) {
        set.insert([w[0], w[1], w[2]]);
    }
    set
}

/// A Jaccard similarity over byte trigrams, `0.0..=1.0`. `1.0` for identical
/// (or both-empty) bodies, lower as they diverge. Bounded by
/// [`SIMILARITY_SAMPLE_BYTES`]; never panics.
pub(crate) fn body_similarity(a: &[u8], b: &[u8]) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    if a == b {
        return 1.0;
    }
    Trigrams::of(a).similarity(&trigrams(b))
}

/// One body's trigram set, kept so a reference body (a Ritual baseline) is
/// sampled once and compared with many bodies by the same
/// [`body_similarity`] ratio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Trigrams(HashSet<[u8; 3]>);

impl Trigrams {
    /// The (sampled) trigram set of `data`.
    pub(crate) fn of(data: &[u8]) -> Self {
        Self(trigrams(data))
    }

    /// [`body_similarity`] of the body this set was built from and `body`.
    pub(crate) fn similarity_to(&self, body: &[u8]) -> f64 {
        self.similarity(&trigrams(body))
    }

    fn similarity(&self, other: &HashSet<[u8; 3]>) -> f64 {
        let ta = &self.0;
        if ta.is_empty() && other.is_empty() {
            return 1.0;
        }
        let inter = ta.intersection(other).count();
        let union = ta.len() + other.len() - inter;
        if union == 0 {
            1.0
        } else {
            inter as f64 / union as f64
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_plain_and_ci() {
        assert_eq!(find_bytes(b"hello world", b"world"), Some(6));
        assert_eq!(find_bytes(b"hello", b"xyz"), None);
        assert_eq!(find_bytes(b"abc", b""), None);
        assert_eq!(find_bytes_ascii_ci(b"Hello World", b"world"), Some(6));
        assert_eq!(find_bytes_ascii_ci(b"HELLO", b"ell"), Some(1));
    }

    #[test]
    fn similarity_bounds() {
        assert_eq!(body_similarity(b"", b""), 1.0);
        assert_eq!(body_similarity(b"abcdef", b"abcdef"), 1.0);
        let s = body_similarity(b"the quick brown fox", b"the quick brown fox jumps");
        assert!(s > 0.5 && s < 1.0, "similar bodies: {s}");
        let d = body_similarity(b"aaaaaaaaaa", b"zzzzzzzzzz");
        assert!(d < 0.1, "dissimilar bodies: {d}");
    }

    #[test]
    fn non_utf8_is_fine() {
        let a = vec![0xff, 0xfe, 0x00, 0x80, 0x01];
        let b = vec![0xff, 0xfe, 0x00, 0x80, 0x02];
        let s = body_similarity(&a, &b);
        assert!((0.0..=1.0).contains(&s));
    }
}
