//! HEXE's own patterns for addresses, shared by the extractors and by the
//! presets of `regex`.
//!
//! CyberChef writes these for a backtracking engine with look-around and
//! back-references. Each one here is rewritten for the `regex` crate
//! (linear time, none of those) so that it finds the same text; where that
//! is not possible the difference is stated on the function.

/// One group of an IPv6 address: one to four hex digits.
const H: &str = "[0-9A-Fa-f]{1,4}";

/// A dotted quad with each part 0 to 255 and no leading zero.
const QUAD: &str = "(?:(?:25[0-5]|2[0-4][0-9]|1[0-9][0-9]|[1-9]?[0-9])\\.){3}\
                    (?:25[0-5]|2[0-4][0-9]|1[0-9][0-9]|[1-9]?[0-9])";

/// The characters CyberChef's patterns allow beside ASCII in a mail address:
/// U+00A0 to U+FFFF without the surrogates.
const WIDE: &str = "\\x{A0}-\\x{D7FF}\\x{E000}-\\x{FFFF}";

/// A dotted IPv4 address as CyberChef's `Extract IP addresses` reads it:
/// four parts that are all decimal (0 to 255, a leading zero allowed on one
/// or two digits) or all octal (`0` then up to three octal digits, at most
/// `0377`). CyberChef also requires no digit before and none after, with
/// look-around; the caller checks the byte before and adds the one after.
pub(super) fn ipv4() -> String {
    let dec = "(?:25[0-5]|2[0-4][0-9]|1?[0-9][0-9]|[0-9])";
    let oct = "(?:0[1-3]?[0-7]{1,2})";
    format!("(?:{dec}\\.){{3}}{dec}|(?:{oct}\\.){{3}}{oct}")
}

/// An IPv6 address in the text forms of RFC 4291 section 2.2: eight groups,
/// or fewer with one `::` standing for the missing ones; with `dotted_tail`
/// also the form whose last two groups are a dotted quad.
///
/// **Not CyberChef's pattern.** That one looks ahead over the rest of the
/// line for `::` and compares against earlier groups with back-references,
/// so what it finds depends on other addresses on the same line; neither can
/// be written for a linear-time engine. This pattern reads each address on
/// its own. The alternatives are ordered so that the first one that fits is
/// the longest: where the groups before `::` end is fixed by the text.
pub(super) fn ipv6(dotted_tail: bool) -> String {
    let mut alts = Vec::new();
    if dotted_tail {
        alts.push(format!("(?:{H}:){{6}}{QUAD}"));
    }
    alts.push(format!("(?:{H}:){{7}}{H}"));
    for before in (0..=7usize).rev() {
        let head = if before == 0 {
            "::".to_owned()
        } else {
            format!("(?:{H}:){{{before}}}:")
        };
        // `::` stands for at least one group, so at most this many follow.
        let after = 7 - before;
        if dotted_tail && after >= 2 {
            alts.push(format!("{head}(?:{H}:){{0,{}}}{QUAD}", after - 2));
        }
        if after == 0 {
            alts.push(head);
        } else {
            alts.push(format!("{head}(?:{H}(?::{H}){{0,{}}})?", after - 1));
        }
    }
    alts.join("|")
}

/// A mail address as CyberChef's extractor reads it: a dot-atom or a quoted
/// local part, `@`, then a dotted domain or a bracketed IPv4 address.
/// `letters` is the ASCII letter range (`A-Za-z`, or `a-z` where a
/// case-insensitive switch supplies the other case). CyberChef's pattern has
/// no look-around, so this is the same pattern in this crate's syntax: its
/// `\uXXXX` ranges are the same scalar values here, and its capture groups
/// are kept.
pub(super) fn email(letters: &str) -> String {
    let atext = format!("[{WIDE}{letters}0-9!#$%&'*+/=?^_`{{|}}~-]");
    let alnum = format!("[{WIDE}{letters}0-9]");
    let inner = format!("[{WIDE}{letters}0-9-]");
    let label = format!("{alnum}(?:{inner}*{alnum})?");
    let quoted = "\"(?:[\\x01-\\x08\\x0b\\x0c\\x0e-\\x1f\\x21\\x23-\\x5b\\x5d-\\x7f]\
                  |\\\\[\\x01-\\x09\\x0b\\x0c\\x0e-\\x7f])*\"";
    let part = "(2(5[0-5]|[0-4][0-9])|1[0-9][0-9]|[1-9]?[0-9])";
    format!(
        "(?:{atext}+(?:\\.{atext}+)*|{quoted})@\
         (?:(?:{label}\\.)+{label}|\\[(?:(?:{part})\\.){{3}}(?:{part})\\])"
    )
}

/// What CyberChef's URL pattern allows in a path: anything but `.!,?"<>[]{}`,
/// JavaScript white space and U+007F to U+00FF. Its `\s` is spelled out
/// because this crate's differs (it has U+0085 and lacks U+FEFF).
const URL_PATH_CHAR: &str = "[^.!,?\"<>\\[\\]{}\\t\\n\\x0B\\x0C\\r \\x7F-\\x{FF}\
     \\x{1680}\\x{2000}-\\x{200A}\\x{2028}\\x{2029}\\x{202F}\\x{205F}\\x{3000}\\x{FEFF}]";

/// The four parts of CyberChef's URL pattern (scheme and `://`, host, port,
/// path), each a capture group when `groups` is set. It has no look-around;
/// `\w` and `\d` are written as the ASCII classes they are in JavaScript.
pub(super) fn url(groups: bool) -> String {
    let (open, close) = if groups { ("(", ")") } else { ("(?:", ")") };
    let p = URL_PATH_CHAR;
    format!(
        "{open}[A-Za-z]+://{close}\
         {open}[-A-Za-z0-9_]+(?:\\.[A-Za-z0-9_][-A-Za-z0-9_]*)+{close}\
         {open}:[0-9]+{close}?\
         {open}/{p}*(?:[.!,?]+{p}+)*{close}?"
    )
}
