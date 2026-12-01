//! HTML entity encoding and one-level entity decoding.
//!
//! Text is processed as UTF-8 where valid; invalid byte sequences pass through
//! untouched in both directions so arbitrary bytes round-trip.

use std::fmt::Write as _;

use super::HtmlEncodeMode;

/// Longest entity name we try to match (the longest in our table is 8).
const MAX_NAME_LEN: usize = 32;

/// Latin-1 entity names for U+00A0..=U+00FF, in code point order.
const LATIN1: [&str; 96] = [
    "nbsp", "iexcl", "cent", "pound", "curren", "yen", "brvbar", "sect", "uml", "copy", "ordf",
    "laquo", "not", "shy", "reg", "macr", "deg", "plusmn", "sup2", "sup3", "acute", "micro",
    "para", "middot", "cedil", "sup1", "ordm", "raquo", "frac14", "frac12", "frac34", "iquest",
    "Agrave", "Aacute", "Acirc", "Atilde", "Auml", "Aring", "AElig", "Ccedil", "Egrave", "Eacute",
    "Ecirc", "Euml", "Igrave", "Iacute", "Icirc", "Iuml", "ETH", "Ntilde", "Ograve", "Oacute",
    "Ocirc", "Otilde", "Ouml", "times", "Oslash", "Ugrave", "Uacute", "Ucirc", "Uuml", "Yacute",
    "THORN", "szlig", "agrave", "aacute", "acirc", "atilde", "auml", "aring", "aelig", "ccedil",
    "egrave", "eacute", "ecirc", "euml", "igrave", "iacute", "icirc", "iuml", "eth", "ntilde",
    "ograve", "oacute", "ocirc", "otilde", "ouml", "divide", "oslash", "ugrave", "uacute", "ucirc",
    "uuml", "yacute", "thorn", "yuml",
];

/// Other named entities: the HTML 4 specials/symbols in common use plus the
/// HTML5 ASCII punctuation names often seen in filter-evasion payloads.
const NAMED: &[(&str, u32)] = &[
    ("amp", 0x26),
    ("AMP", 0x26),
    ("lt", 0x3c),
    ("LT", 0x3c),
    ("gt", 0x3e),
    ("GT", 0x3e),
    ("quot", 0x22),
    ("QUOT", 0x22),
    ("apos", 0x27),
    ("Tab", 0x09),
    ("NewLine", 0x0a),
    ("excl", 0x21),
    ("num", 0x23),
    ("dollar", 0x24),
    ("percnt", 0x25),
    ("lpar", 0x28),
    ("rpar", 0x29),
    ("ast", 0x2a),
    ("plus", 0x2b),
    ("comma", 0x2c),
    ("period", 0x2e),
    ("sol", 0x2f),
    ("colon", 0x3a),
    ("semi", 0x3b),
    ("equals", 0x3d),
    ("quest", 0x3f),
    ("commat", 0x40),
    ("lsqb", 0x5b),
    ("bsol", 0x5c),
    ("rsqb", 0x5d),
    ("Hat", 0x5e),
    ("lowbar", 0x5f),
    ("grave", 0x60),
    ("lcub", 0x7b),
    ("verbar", 0x7c),
    ("vert", 0x7c),
    ("rcub", 0x7d),
    ("OElig", 0x152),
    ("oelig", 0x153),
    ("Scaron", 0x160),
    ("scaron", 0x161),
    ("Yuml", 0x178),
    ("fnof", 0x192),
    ("circ", 0x2c6),
    ("tilde", 0x2dc),
    ("ensp", 0x2002),
    ("emsp", 0x2003),
    ("thinsp", 0x2009),
    ("zwnj", 0x200c),
    ("zwj", 0x200d),
    ("lrm", 0x200e),
    ("rlm", 0x200f),
    ("ndash", 0x2013),
    ("mdash", 0x2014),
    ("lsquo", 0x2018),
    ("rsquo", 0x2019),
    ("sbquo", 0x201a),
    ("ldquo", 0x201c),
    ("rdquo", 0x201d),
    ("bdquo", 0x201e),
    ("dagger", 0x2020),
    ("Dagger", 0x2021),
    ("bull", 0x2022),
    ("hellip", 0x2026),
    ("permil", 0x2030),
    ("prime", 0x2032),
    ("Prime", 0x2033),
    ("lsaquo", 0x2039),
    ("rsaquo", 0x203a),
    ("oline", 0x203e),
    ("frasl", 0x2044),
    ("euro", 0x20ac),
    ("trade", 0x2122),
    ("larr", 0x2190),
    ("uarr", 0x2191),
    ("rarr", 0x2192),
    ("darr", 0x2193),
    ("harr", 0x2194),
    ("spades", 0x2660),
    ("clubs", 0x2663),
    ("hearts", 0x2665),
    ("diams", 0x2666),
];

/// Resolves a named entity (without `&` and `;`).
fn lookup_named(name: &[u8]) -> Option<char> {
    if let Some(pos) = LATIN1.iter().position(|n| n.as_bytes() == name) {
        return u32::try_from(pos)
            .ok()
            .and_then(|p| char::from_u32(0xa0 + p));
    }
    NAMED
        .iter()
        .find(|(n, _)| n.as_bytes() == name)
        .and_then(|&(_, cp)| char::from_u32(cp))
}

/// HTML-entity encodes `input` according to `mode`.
pub(super) fn encode(input: &[u8], mode: HtmlEncodeMode) -> Vec<u8> {
    let mut out = String::with_capacity(input.len());
    let mut raw = Vec::with_capacity(input.len());
    for chunk in input.utf8_chunks() {
        for c in chunk.valid().chars() {
            let key = match c {
                '<' => Some("&lt;"),
                '>' => Some("&gt;"),
                '&' => Some("&amp;"),
                '"' => Some("&quot;"),
                '\'' => Some("&#x27;"),
                _ => None,
            };
            match (mode, key) {
                (HtmlEncodeMode::AllChars, _) => push_numeric(&mut out, c),
                (_, Some(k)) => out.push_str(k),
                (HtmlEncodeMode::NonAscii, None) if !c.is_ascii() => push_numeric(&mut out, c),
                _ => out.push(c),
            }
        }
        raw.append(&mut std::mem::take(&mut out).into_bytes());
        raw.extend_from_slice(chunk.invalid());
    }
    raw
}

fn push_numeric(out: &mut String, c: char) {
    // Writing to a String cannot fail.
    let _ = write!(out, "&#x{:x};", u32::from(c));
}

/// Decodes named and numeric entities one level deep (`&amp;lt;` → `&lt;`).
/// Unknown or malformed entities pass through unchanged.
pub(super) fn decode(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while let Some(&b) = input.get(i) {
        if b == b'&' {
            if let Some((c, len)) = parse_entity(input.get(i + 1..).unwrap_or_default()) {
                let mut buf = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                i += 1 + len;
                continue;
            }
        }
        out.push(b);
        i += 1;
    }
    out
}

/// Parses an entity body following `&`; returns the character and the number
/// of bytes consumed (including any trailing `;`).
fn parse_entity(rest: &[u8]) -> Option<(char, usize)> {
    if rest.first() == Some(&b'#') {
        return parse_numeric(rest);
    }
    let name_len = rest
        .iter()
        .take(MAX_NAME_LEN + 1)
        .take_while(|b| b.is_ascii_alphanumeric())
        .count();
    if name_len == 0 || name_len > MAX_NAME_LEN || rest.get(name_len) != Some(&b';') {
        return None;
    }
    let c = lookup_named(rest.get(..name_len)?)?;
    Some((c, name_len + 1))
}

/// Parses `#123;` / `#x7b;` (semicolon optional). Out-of-range and surrogate
/// code points become U+FFFD as in browsers; `&#0;` decodes to NUL (not
/// U+FFFD) so that what the encoder produces always round-trips.
fn parse_numeric(rest: &[u8]) -> Option<(char, usize)> {
    let (radix, start) = match rest.get(1) {
        Some(b'x' | b'X') => (16, 2),
        _ => (10, 1),
    };
    let digits = rest
        .get(start..)?
        .iter()
        .take_while(|&&b| char::from(b).is_digit(radix))
        .count();
    if digits == 0 {
        return None;
    }
    let mut value: u32 = 0;
    for &d in rest.get(start..start + digits)? {
        let v = char::from(d).to_digit(radix)?;
        // Saturate well above the Unicode range instead of overflowing.
        value = value
            .saturating_mul(radix)
            .saturating_add(v)
            .min(0x0100_0000);
    }
    let mut len = start + digits;
    if rest.get(len) == Some(&b';') {
        len += 1;
    }
    let c = char::from_u32(value).unwrap_or(char::REPLACEMENT_CHARACTER);
    Some((c, len))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn dec(s: &str) -> String {
        String::from_utf8(decode(s.as_bytes())).unwrap()
    }

    fn enc(s: &str, mode: HtmlEncodeMode) -> String {
        String::from_utf8(encode(s.as_bytes(), mode)).unwrap()
    }

    #[test]
    fn encode_key_chars() {
        assert_eq!(
            enc(r#"<a href="x">'&'</a> é"#, HtmlEncodeMode::KeyChars),
            "&lt;a href=&quot;x&quot;&gt;&#x27;&amp;&#x27;&lt;/a&gt; é"
        );
    }

    #[test]
    fn encode_non_ascii() {
        assert_eq!(
            enc("<é😀>", HtmlEncodeMode::NonAscii),
            "&lt;&#xe9;&#x1f600;&gt;"
        );
    }

    #[test]
    fn encode_all() {
        assert_eq!(enc("a<", HtmlEncodeMode::AllChars), "&#x61;&#x3c;");
    }

    #[test]
    fn encode_passes_invalid_utf8_through() {
        assert_eq!(
            encode(b"a\xff<", HtmlEncodeMode::NonAscii),
            b"a\xff&lt;".to_vec()
        );
    }

    #[test]
    fn decode_named() {
        assert_eq!(dec("&lt;b&gt; &amp; &quot;&apos;"), "<b> & \"'");
        assert_eq!(
            dec("&nbsp;&copy;&eacute;&yuml;&euro;&hellip;"),
            "\u{a0}©éÿ€…"
        );
        assert_eq!(
            dec("javascript&colon;alert&lpar;1&rpar;"),
            "javascript:alert(1)"
        );
    }

    #[test]
    fn decode_numeric() {
        assert_eq!(dec("&#60;&#x3C;&#X3c;&#0060;"), "<<<<");
        assert_eq!(dec("&#x1F600;"), "😀");
        // Semicolon optional for numeric references.
        assert_eq!(dec("&#60&#x3e"), "<>");
        // Invalid code points become U+FFFD.
        assert_eq!(
            dec("&#xD800;&#x110000;&#99999999999999;"),
            "\u{fffd}".repeat(3)
        );
        assert_eq!(dec("&#0;&#x0;"), "\0\0");
    }

    #[test]
    fn decode_one_level_only() {
        assert_eq!(dec("&amp;lt;"), "&lt;");
        assert_eq!(dec("&amp;amp;"), "&amp;");
    }

    #[test]
    fn unknown_and_malformed_pass_through() {
        assert_eq!(dec("&bogus; & &; &# &#x; &lt"), "&bogus; & &; &# &#x; &lt");
        assert_eq!(dec("a&b"), "a&b");
        let long = format!("&{};", "a".repeat(100));
        assert_eq!(dec(&long), long);
    }

    #[test]
    fn latin1_table_is_aligned() {
        assert_eq!(lookup_named(b"nbsp"), Some('\u{a0}'));
        assert_eq!(lookup_named(b"times"), Some('×'));
        assert_eq!(lookup_named(b"divide"), Some('÷'));
        assert_eq!(lookup_named(b"yuml"), Some('ÿ'));
        assert_eq!(lookup_named(b"szlig"), Some('ß'));
    }

    proptest! {
        #[test]
        fn round_trip_all_modes(data in proptest::collection::vec(any::<u8>(), 0..256)) {
            for mode in [HtmlEncodeMode::KeyChars, HtmlEncodeMode::NonAscii, HtmlEncodeMode::AllChars] {
                prop_assert_eq!(decode(&encode(&data, mode)), data.clone());
            }
        }

        #[test]
        fn round_trip_strings(s in "\\PC*") {
            prop_assert_eq!(decode(&encode(s.as_bytes(), HtmlEncodeMode::AllChars)), s.as_bytes().to_vec());
        }

        #[test]
        fn decode_never_panics(data in proptest::collection::vec(any::<u8>(), 0..256)) {
            let _ = decode(&data);
        }
    }
}
