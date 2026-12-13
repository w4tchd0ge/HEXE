//! Template refinement (PS4, `docs/design/piece-store.md` §12): a run of
//! body pieces that would be new is split at the exact difference from
//! the same place of the previous response of the same endpoint, so the
//! unchanged prefix and suffix become shared pieces and only the
//! differing middle stays unique.
//!
//! Three pure steps, used by the store and the measurement tool alike:
//!
//! 1. [`endpoint_key`]: method + host + path without query or fragment,
//!    from the request;
//! 2. [`locate`]: where a region of new pieces lies in the template's
//!    body, anchored on the stored pieces around it;
//! 3. [`split`]: how to cut the region so the template's pieces inside the
//!    common prefix and suffix are cut again exactly (and so deduplicate),
//!    and what is left of the prefix and suffix becomes a piece of its own
//!    when it is at least [`MIN_SPLIT`] bytes.
//!
//! The result is a list of byte ranges of the message; every range is
//! stored as an ordinary content-addressed piece. Reassembly is unchanged
//! (concatenation), so refinement can only change how many bytes are
//! stored, never which bytes are read back.

use std::ops::Range;

use super::head::head_end;
use super::recipe::PieceId;

/// The smallest new prefix or suffix piece the store cuts; a shorter
/// leftover joins the differing middle (a piece row costs about 190 to 280 B in
/// the file, design §12; 64 to 256 B measured the same).
pub const MIN_SPLIT: usize = 256;

/// Longest request head line read for the endpoint (longer: no endpoint).
const MAX_START_LINE: usize = 64 * 1024;

/// The endpoint of `request`: SHA-256 of method, host (lower case) and
/// path without query or fragment. The host is the authority of an
/// absolute-form target, else the `Host` header. `None` when there is no
/// request line.
pub fn endpoint_key(request: &[u8]) -> Option<PieceId> {
    let head = request.get(..head_end(request))?;
    let mut lines = head
        .split(|&b| b == b'\n')
        .map(|l| l.strip_suffix(b"\r").unwrap_or(l));
    let start = lines.next().filter(|l| l.len() <= MAX_START_LINE)?;
    let mut parts = start.split(|&b| b == b' ').filter(|p| !p.is_empty());
    let (method, target) = (parts.next()?, parts.next()?);
    let scheme = [&b"http://"[..], b"https://"].into_iter().find(|s| {
        target
            .get(..s.len())
            .is_some_and(|t| t.eq_ignore_ascii_case(s))
    });
    let (host, path): (Vec<u8>, &[u8]) = match scheme {
        Some(s) => {
            let rest = target.get(s.len()..).unwrap_or_default();
            let end = rest
                .iter()
                .position(|b| matches!(b, b'/' | b'?' | b'#'))
                .unwrap_or(rest.len());
            let (authority, path) = rest.split_at(end);
            (authority.to_ascii_lowercase(), path)
        }
        None => {
            let host = lines
                .find_map(|l| {
                    let colon = l.iter().position(|&b| b == b':')?;
                    let (name, value) = l.split_at(colon);
                    name.eq_ignore_ascii_case(b"host")
                        .then(|| value.get(1..).unwrap_or_default().trim_ascii())
                })
                .unwrap_or_default();
            (host.to_ascii_lowercase(), target)
        }
    };
    let path_end = path
        .iter()
        .position(|b| matches!(b, b'?' | b'#'))
        .unwrap_or(path.len());
    let path = path.get(..path_end).unwrap_or_default();
    let mut key = Vec::with_capacity(method.len() + host.len() + path.len() + 2);
    key.extend_from_slice(method);
    key.push(0);
    key.extend_from_slice(&host);
    key.push(0);
    key.extend_from_slice(path);
    Some(PieceId::of(&key))
}

/// What lies next to a region of new pieces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor<K> {
    /// The start (left) or end (right) of the body.
    Edge,
    /// A stored body piece.
    Piece(K),
}

/// A region's place in the template's body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    /// Body offsets of the template region.
    pub range: Range<usize>,
    /// The template's piece boundaries inside it, relative to its start,
    /// ascending (0 and its length included when they are boundaries).
    pub cuts: Vec<usize>,
}

/// Finds the template region of a region of new body pieces that starts at
/// body offset `at`, is `len` bytes long and lies between `left` and
/// `right`. `template` is the template's body pieces in order (key,
/// length). The region starts after the left anchor's first occurrence (at
/// the body start for [`Anchor::Edge`]) and ends at the right anchor's
/// first occurrence after that (the body end for [`Anchor::Edge`]); an
/// anchor the template does not hold falls back to the same body offset.
/// `None` when the template region is empty.
pub fn locate<K: PartialEq>(
    template: &[(K, usize)],
    left: Anchor<&K>,
    right: Anchor<&K>,
    at: usize,
    len: usize,
) -> Option<Span> {
    let mut offsets = Vec::with_capacity(template.len() + 1);
    let mut total = 0usize;
    for (_, l) in template {
        offsets.push(total);
        total = total.checked_add(*l)?;
    }
    offsets.push(total);
    let offset = |i: usize| offsets.get(i).copied().unwrap_or(total);
    let found = |k: &K, from: usize| {
        template
            .get(from..)
            .and_then(|t| t.iter().position(|(x, _)| x == k))
            .map(|i| i + from)
    };
    let (ts, from) = match left {
        Anchor::Edge => (0, 0),
        Anchor::Piece(k) => match found(k, 0) {
            Some(i) => (offset(i + 1), i + 1),
            None => {
                let ts = at.min(total);
                (ts, offsets.partition_point(|&o| o < ts))
            }
        },
    };
    let te = match right {
        Anchor::Edge => Some(total),
        Anchor::Piece(k) => found(k, from).map(offset),
    }
    .unwrap_or_else(|| ts.saturating_add(len).min(total));
    if te <= ts {
        return None;
    }
    let cuts = offsets
        .iter()
        .filter(|&&o| o >= ts && o <= te)
        .map(|&o| o - ts)
        .collect();
    Some(Span {
        range: ts..te,
        cuts,
    })
}

/// A region cut at the difference from its template region.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Split {
    /// The new cut of the region: consecutive ranges covering it.
    pub parts: Vec<Range<usize>>,
    /// Template pieces cut again exactly: count and bytes.
    pub reused: (usize, usize),
    /// Leftover prefix and suffix pieces: count and bytes.
    pub split: (usize, usize),
    /// Bytes of the differing middle.
    pub middle: usize,
}

/// Bytes `a` and `b` agree on from the start.
fn common_prefix(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).take_while(|(x, y)| x == y).count()
}

/// Bytes `a` and `b` agree on from the end.
fn common_suffix(a: &[u8], b: &[u8]) -> usize {
    a.iter()
        .rev()
        .zip(b.iter().rev())
        .take_while(|(x, y)| x == y)
        .count()
}

/// Cuts region `new` against template region `old` (whose piece
/// boundaries are `old_cuts`, relative, ascending). `inner` are the plain
/// cut's boundaries inside `new`; the middle keeps those that fall in it.
/// `p` is the common prefix and `s` the common suffix of the rest: the
/// template pieces lying wholly in the prefix from its start, and wholly
/// in the suffix from its end, are cut again exactly; a leftover of at
/// least `min_split` bytes becomes one piece, a shorter one joins the
/// middle. `None` when that is the plain cut.
pub fn split(
    new: &[u8],
    inner: &[usize],
    old: &[u8],
    old_cuts: &[usize],
    min_split: usize,
) -> Option<Split> {
    let min_split = min_split.max(1);
    let p = common_prefix(new, old);
    let s = common_suffix(new.get(p..)?, old.get(p..)?);
    if p == 0 && s == 0 {
        return None;
    }
    let mut out = Split {
        parts: Vec::new(),
        reused: (0, 0),
        split: (0, 0),
        middle: 0,
    };
    // Template pieces wholly inside the common prefix, from its start.
    let mut lp = 0;
    if old_cuts.first() == Some(&0) {
        for &c in old_cuts.iter().skip(1).take_while(|&&c| c <= p) {
            out.parts.push(lp..c);
            out.reused.0 += 1;
            out.reused.1 += c - lp;
            lp = c;
        }
    }
    // And wholly inside the common suffix, from its end (in `old`).
    let mut right: Vec<Range<usize>> = Vec::new();
    let mut rs = 0;
    if old_cuts.last() == Some(&old.len()) {
        let mut end = old.len();
        for &c in old_cuts
            .iter()
            .rev()
            .skip(1)
            .take_while(|&&c| c + s >= old.len() && c >= lp)
        {
            right.push(c..end);
            rs = old.len() - c;
            end = c;
        }
    }
    let len = new.len();
    let lnew = p - lp >= min_split;
    let rnew = s - rs >= min_split;
    if out.parts.is_empty() && right.is_empty() && !lnew && !rnew {
        return None;
    }
    let m0 = if lnew { p } else { lp };
    let m1 = if rnew { len - s } else { len - rs };
    if lnew {
        out.parts.push(lp..p);
        out.split.0 += 1;
        out.split.1 += p - lp;
    }
    let mut at = m0;
    for &c in inner {
        if c > at && c < m1 {
            out.parts.push(at..c);
            at = c;
        }
    }
    if m1 > at {
        out.parts.push(at..m1);
    }
    out.middle = m1.saturating_sub(m0);
    if rnew {
        out.parts.push(len - s..len - rs);
        out.split.0 += 1;
        out.split.1 += s - rs;
    }
    // `old` and `new` end alike over `rs` bytes: shift into `new`.
    for r in right.iter().rev() {
        let (a, b) = (r.start + len - old.len(), r.end + len - old.len());
        out.parts.push(a..b);
        out.reused.0 += 1;
        out.reused.1 += b - a;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use proptest::prelude::*;

    #[test]
    fn the_endpoint_ignores_query_fragment_and_the_case_of_the_host() {
        let a = endpoint_key(b"GET /p/1?x=1 HTTP/1.1\r\nHost: A.test\r\n\r\n");
        assert!(a.is_some());
        assert_eq!(
            a,
            endpoint_key(b"GET /p/1?y=2 HTTP/1.1\r\nhost:  a.test \r\n\r\n")
        );
        assert_eq!(a, endpoint_key(b"GET HTTP://a.test/p/1#f HTTP/1.1\r\n\r\n"));
        assert_ne!(
            a,
            endpoint_key(b"POST /p/1 HTTP/1.1\r\nHost: a.test\r\n\r\n")
        );
        assert_ne!(
            a,
            endpoint_key(b"GET /p/2 HTTP/1.1\r\nHost: a.test\r\n\r\n")
        );
        assert_ne!(
            a,
            endpoint_key(b"GET /p/1 HTTP/1.1\r\nHost: b.test\r\n\r\n")
        );
        assert_eq!(endpoint_key(b""), None);
        assert_eq!(endpoint_key(b"GET\r\n\r\n"), None);
    }

    #[test]
    fn locate_follows_the_anchors_and_falls_back_to_the_offset() {
        let t = [(1, 10), (2, 20), (3, 30), (4, 40)];
        let span = locate(&t, Anchor::Piece(&1), Anchor::Piece(&4), 0, 5).unwrap();
        assert_eq!(span.range, 10..60);
        assert_eq!(span.cuts, [0, 20, 50]);
        let span = locate(&t, Anchor::Edge, Anchor::Edge, 0, 1).unwrap();
        assert_eq!((span.range, span.cuts.len()), (0..100, 5));
        // Left anchor unknown: the same offset; right anchor unknown: the
        // same length.
        let span = locate(&t, Anchor::Piece(&9), Anchor::Piece(&8), 15, 10).unwrap();
        assert_eq!(span.range, 15..25);
        assert_eq!(span.cuts, Vec::<usize>::new());
        // Empty or inverted: nothing.
        assert_eq!(locate(&t, Anchor::Piece(&4), Anchor::Edge, 0, 9), None);
        assert_eq!(locate::<u8>(&[], Anchor::Edge, Anchor::Edge, 0, 9), None);
    }

    #[test]
    fn split_reuses_template_pieces_and_cuts_the_rest_once() {
        let prefix = vec![b'a'; 600];
        let suffix = vec![b'z'; 700];
        let old = [&prefix[..], b"old-token", &suffix[..]].concat();
        let new = [&prefix[..], b"a-new-token!", &suffix[..]].concat();
        // The template was cut at 300 and inside the suffix at 609 + 200.
        let cuts = [0, 300, 809, old.len()];
        let s = split(&new, &[], &old, &cuts, 64).unwrap();
        let ends: Vec<usize> = s.parts.iter().map(|r| r.end).collect();
        // 300 reused; 300 more of the prefix (plus the shared "a") split
        // off; the middle; 200 of the suffix split off; 500 reused.
        assert_eq!(s.reused, (2, 300 + 500));
        assert_eq!(s.split.0, 2);
        assert_eq!(*ends.last().unwrap(), new.len());
        assert_eq!(s.parts.first().unwrap().clone(), 0..300);
        assert_eq!(&new[s.parts.last().unwrap().clone()], &old[809..]);
        assert!(s.middle < 16, "{s:?}");
        // A short leftover joins the middle.
        let s = split(&new, &[], &old, &cuts, 400).unwrap();
        assert_eq!(s.split, (0, 0));
        assert_eq!(s.reused.0, 2);
        // Nothing in common: the plain cut.
        assert_eq!(split(b"abc", &[], b"xyz", &[0, 3], 1), None);
    }

    proptest! {
        /// The parts always cover the region in order, without gaps; the
        /// reused ones hold exactly the template's piece bytes.
        #[test]
        fn split_parts_cover_the_region(
            base in proptest::collection::vec(0u8..4, 0..600),
            edit_at in 0usize..600,
            insert in proptest::collection::vec(any::<u8>(), 0..20),
            remove in 0usize..20,
            cuts in proptest::collection::btree_set(1usize..600, 0..6),
            inner in proptest::collection::btree_set(1usize..600, 0..6),
            min_split in 1usize..80,
            aligned in any::<(bool, bool)>(),
        ) {
            let old = base.clone();
            let mut new = base;
            let at = edit_at.min(new.len());
            let end = (at + remove).min(new.len());
            new.splice(at..end, insert);
            let mut old_cuts: Vec<usize> = cuts.into_iter().filter(|&c| c < old.len()).collect();
            if aligned.0 { old_cuts.insert(0, 0); }
            if aligned.1 && !old.is_empty() { old_cuts.push(old.len()); }
            let inner: Vec<usize> = inner.into_iter().filter(|&c| c < new.len()).collect();
            if let Some(s) = split(&new, &inner, &old, &old_cuts, min_split) {
                let mut at = 0;
                for r in &s.parts {
                    prop_assert_eq!(r.start, at);
                    prop_assert!(r.end > r.start);
                    at = r.end;
                }
                prop_assert_eq!(at, new.len());
                let total: usize = s.reused.1 + s.split.1 + s.middle;
                prop_assert_eq!(total, new.len());
                // Every reused part equals one template piece.
                let pieces: Vec<&[u8]> = old_cuts
                    .windows(2)
                    .map(|w| &old[w[0]..w[1]])
                    .collect();
                let reused = s
                    .parts
                    .iter()
                    .filter(|r| pieces.contains(&&new[(*r).clone()]))
                    .count();
                prop_assert!(reused >= s.reused.0);
            }
        }
    }
}
