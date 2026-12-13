//! Payloads derived from the point's own value (`payloads = "@base"`, SC5.a,
//! ideas E7): the value is decoded for its context, shaped by a
//! [`Derivation`] (and then the check's recipe), and re-encoded by the point
//! when it is spliced back, so nothing is double-encoded.
//!
//! Derivations are small, total byte functions; one that cannot apply to a
//! value (no digits to step, nothing to swap) yields `None` and that payload
//! is skipped. A derived payload equal to the value it came from is never
//! sent (it would compare the request with itself).

use crate::insertion::Encoding;

/// How one `@base` payload is derived from the point's value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Derivation {
    /// The next number (`1001` → `1002`), same width; a value that is not
    /// all ASCII digits has no neighbour.
    Neighbour,
    /// The previous number (`1001` → `1000`); none below zero.
    NeighbourDown,
    /// ASCII letters with their case swapped (`Admin` → `aDMIN`).
    SwapCase,
    /// ASCII upper case.
    UpperCase,
    /// ASCII lower case.
    LowerCase,
    /// One trailing space (`admin` → `admin `).
    TrailingSpace,
    /// Printable ASCII as its fullwidth form (`Admin` → `Ａｄｍｉｎ`), which
    /// Unicode NFKC folds back.
    Fullwidth,
    /// A path with a trailing `/` (`/a/b` → `/a/b/`).
    TrailingSlash,
    /// A path with a `./` segment before its last segment (`/a/b` →
    /// `/a/./b`).
    DotSegment,
}

impl Derivation {
    /// Every derivation with its name in the check grammar.
    pub const ALL: &'static [(&'static str, Derivation)] = &[
        ("neighbour", Derivation::Neighbour),
        ("neighbour-down", Derivation::NeighbourDown),
        ("swap-case", Derivation::SwapCase),
        ("upper-case", Derivation::UpperCase),
        ("lower-case", Derivation::LowerCase),
        ("trailing-space", Derivation::TrailingSpace),
        ("fullwidth", Derivation::Fullwidth),
        ("trailing-slash", Derivation::TrailingSlash),
        ("dot-segment", Derivation::DotSegment),
    ];

    /// The derivation named `name` in the check grammar.
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .find(|(n, _)| *n == name.trim())
            .map(|(_, d)| *d)
    }

    /// Its name in the check grammar.
    pub fn name(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(_, d)| *d == self)
            .map_or("?", |(n, _)| n)
    }

    /// The derived value, or `None` when the derivation does not apply.
    pub fn apply(self, base: &[u8]) -> Option<Vec<u8>> {
        if base.is_empty() {
            return None;
        }
        let out = match self {
            Self::Neighbour => step_number(base, true)?,
            Self::NeighbourDown => step_number(base, false)?,
            Self::SwapCase => base
                .iter()
                .map(|&b| {
                    if b.is_ascii_lowercase() {
                        b.to_ascii_uppercase()
                    } else {
                        b.to_ascii_lowercase()
                    }
                })
                .collect(),
            Self::UpperCase => base.to_ascii_uppercase(),
            Self::LowerCase => base.to_ascii_lowercase(),
            Self::TrailingSpace => {
                let mut v = base.to_vec();
                v.push(b' ');
                v
            }
            Self::Fullwidth => {
                let mut out = Vec::with_capacity(base.len() * 3);
                for &b in base {
                    if (0x21..=0x7e).contains(&b) {
                        let c = char::from_u32(0xFF00 + u32::from(b) - 0x20)?;
                        let mut buf = [0u8; 4];
                        out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                    } else {
                        out.push(b);
                    }
                }
                out
            }
            Self::TrailingSlash => {
                if base.ends_with(b"/") || !base.starts_with(b"/") {
                    return None;
                }
                let mut v = base.to_vec();
                v.push(b'/');
                v
            }
            Self::DotSegment => {
                if !base.starts_with(b"/") {
                    return None;
                }
                let trimmed = base.strip_suffix(b"/").unwrap_or(base);
                let last = trimmed.iter().rposition(|&b| b == b'/')?;
                let mut v = Vec::with_capacity(base.len() + 2);
                v.extend_from_slice(base.get(..=last)?);
                v.extend_from_slice(b"./");
                v.extend_from_slice(base.get(last + 1..)?);
                v
            }
        };
        (out != base).then_some(out)
    }
}

/// `base` as a decimal number plus or minus one, same width (leading zeros
/// kept); `None` for a value that is not 1..=18 ASCII digits or would leave
/// that range.
fn step_number(base: &[u8], up: bool) -> Option<Vec<u8>> {
    if base.len() > 18 || !base.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let n: u64 = std::str::from_utf8(base).ok()?.parse().ok()?;
    let next = if up {
        n.checked_add(1)?
    } else {
        n.checked_sub(1)?
    };
    let text = format!("{next:0width$}", width = base.len());
    (text.len() <= 18).then(|| text.into_bytes())
}

/// The point's raw value decoded for its context, the inverse of
/// [`Encoding::apply`] for the encodings a value point carries
/// ([`Encoding::decode`]). An append point has no value of its own (its
/// base is empty); a nested (chain) point's value is the innermost one.
pub fn decode_value(encoding: &Encoding, raw: &[u8]) -> Vec<u8> {
    encoding.decode(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derivations() {
        let d = |name: &str, v: &str| {
            Derivation::parse(name)
                .unwrap()
                .apply(v.as_bytes())
                .map(|o| String::from_utf8(o).unwrap())
        };
        assert_eq!(d("neighbour", "1001").as_deref(), Some("1002"));
        assert_eq!(d("neighbour", "0099").as_deref(), Some("0100"));
        assert_eq!(d("neighbour-down", "0").as_deref(), None);
        assert_eq!(d("neighbour", "abc").as_deref(), None);
        assert_eq!(d("neighbour", "6f1c0c6e-2b1d").as_deref(), None);
        assert_eq!(d("swap-case", "Admin").as_deref(), Some("aDMIN"));
        assert_eq!(d("swap-case", "123").as_deref(), None);
        assert_eq!(d("upper-case", "ABC").as_deref(), None);
        assert_eq!(d("trailing-space", "a").as_deref(), Some("a "));
        assert_eq!(d("fullwidth", "Ad1").as_deref(), Some("Ａｄ１"));
        assert_eq!(d("trailing-slash", "/a/b").as_deref(), Some("/a/b/"));
        assert_eq!(d("trailing-slash", "/a/").as_deref(), None);
        assert_eq!(d("dot-segment", "/a/b").as_deref(), Some("/a/./b"));
        assert_eq!(d("dot-segment", "/a/b/").as_deref(), Some("/a/./b/"));
        assert_eq!(d("dot-segment", "/").as_deref(), None);
        assert!(Derivation::parse("nope").is_none());
        for (name, d) in Derivation::ALL {
            assert_eq!(d.name(), *name);
            assert!(d.apply(b"").is_none());
        }
    }

    #[test]
    fn decoding() {
        assert_eq!(
            decode_value(&Encoding::UrlForm, b"hello%20world+x"),
            b"hello world x"
        );
        assert_eq!(decode_value(&Encoding::UrlPath, b"a+b%2Fc%zz"), b"a+b/c%zz");
        assert_eq!(
            decode_value(&Encoding::JsonString, b"a\\\"b\\u00e9\\q\\"),
            "a\"bé\\q\\".as_bytes()
        );
        assert_eq!(decode_value(&Encoding::None, b"%20"), b"%20");
    }
}
