//! A small, forgiving start-tag reader the native checks that look at HTML
//! share. It skips comments and the raw text of `script`, `style`,
//! `textarea` and `title`, never allocates per byte, is linear in the body
//! and panic-free on arbitrary bytes. Every range is into the body given.

use std::ops::ControlFlow;

use super::super::util;

/// A byte range into the body.
pub(super) type Range = (usize, usize);

/// One attribute of a start tag: name and (unquoted) value ranges.
pub(super) struct Attr {
    /// The attribute's name.
    pub name: Range,
    /// Its value; `None` without `=`.
    pub value: Option<Range>,
}

/// The value of the first attribute named `name` (ASCII case-insensitive).
pub(super) fn attr<'a>(body: &'a [u8], attrs: &[Attr], name: &[u8]) -> Option<&'a [u8]> {
    attr_range(body, attrs, name).map(|(s, e)| &body[s..e])
}

/// The value range of the first attribute named `name`.
fn attr_range(body: &[u8], attrs: &[Attr], name: &[u8]) -> Option<Range> {
    attrs
        .iter()
        .find(|a| body[a.name.0..a.name.1].eq_ignore_ascii_case(name))
        .and_then(|a| a.value)
}

/// Calls `visit(tag name, attributes)` for each start tag of `body` until it
/// breaks.
pub(super) fn walk(body: &[u8], mut visit: impl FnMut(Range, &[Attr]) -> ControlFlow<()>) {
    let mut i = 0usize;
    while let Some(lt) = memchr::memchr(b'<', &body[i..]) {
        let at = i + lt;
        if body[at..].starts_with(b"<!--") {
            let Some(close) = memchr::memmem::find(&body[at + 4..], b"-->") else {
                return;
            };
            i = at + 4 + close + 3;
            continue;
        }
        let name_start = at + 1;
        let mut j = name_start;
        while j < body.len() && body[j].is_ascii_alphanumeric() {
            j += 1;
        }
        if j == name_start || !body[name_start].is_ascii_alphabetic() {
            // `</x>`, `<!doctype>`, `<?pi?>` or a stray `<`.
            i = at + 1;
            continue;
        }
        let tag = (name_start, j);
        let (attrs, end) = read_attrs(body, j);
        if visit(tag, &attrs).is_break() {
            return;
        }
        i = end;
        // Raw-text elements: skip to their end tag.
        let name = &body[tag.0..tag.1];
        if let Some(close) = [&b"</script"[..], b"</style", b"</textarea", b"</title"]
            .iter()
            .find(|n| name.eq_ignore_ascii_case(&n[2..]))
        {
            match util::find_ci(&body[i..], close) {
                Some(p) => i += p,
                None => return,
            }
        }
    }
}

/// One `<input type=hidden>`: its name and where its value lies.
pub(super) struct Hidden<'a> {
    /// The raw `name`.
    pub name: &'a [u8],
    /// The raw value (character references as written).
    pub value: &'a [u8],
    /// The value's range in the body.
    pub range: Range,
}

/// The first `max` hidden inputs of `body` that have a name and a value.
pub(super) fn hidden_inputs(body: &[u8], max: usize) -> Vec<Hidden<'_>> {
    let mut out = Vec::new();
    walk(body, |tag, attrs| {
        if body[tag.0..tag.1].eq_ignore_ascii_case(b"input")
            && attr(body, attrs, b"type").is_some_and(|t| t.eq_ignore_ascii_case(b"hidden"))
        {
            if let (Some(name), Some(range)) = (
                attr(body, attrs, b"name"),
                attr_range(body, attrs, b"value"),
            ) {
                out.push(Hidden {
                    name,
                    value: &body[range.0..range.1],
                    range,
                });
            }
        }
        if out.len() >= max {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    });
    out
}

/// `value` with the character references an attribute writer produces undone
/// (`&quot;` `&amp;` `&lt;` `&gt;` and numeric ones up to U+007F); any other
/// `&` is kept.
pub(super) fn unescape(value: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(value.len());
    let mut i = 0;
    while i < value.len() {
        if value[i] == b'&' {
            let tail = &value[i + 1..value.len().min(i + 9)];
            if let Some(end) = tail.iter().position(|b| *b == b';') {
                if let Some(b) = reference(&tail[..end]) {
                    out.push(b);
                    i += end + 2;
                    continue;
                }
            }
        }
        out.push(value[i]);
        i += 1;
    }
    out
}

/// The ASCII byte a character reference (without `&` and `;`) names.
fn reference(name: &[u8]) -> Option<u8> {
    match name {
        b"quot" => return Some(b'"'),
        b"apos" => return Some(b'\''),
        b"amp" => return Some(b'&'),
        b"lt" => return Some(b'<'),
        b"gt" => return Some(b'>'),
        _ => {}
    }
    let digits = std::str::from_utf8(name.strip_prefix(b"#")?).ok()?;
    let n = match digits.strip_prefix(['x', 'X']) {
        Some(hex) => u8::from_str_radix(hex, 16),
        None => digits.parse(),
    };
    n.ok().filter(u8::is_ascii)
}

/// The attributes of the start tag whose name ends at `from`, and the
/// offset just past the tag's `>` (or the body's end). Values in quotes run
/// to the matching quote; unquoted ones to whitespace or `>`.
fn read_attrs(body: &[u8], from: usize) -> (Vec<Attr>, usize) {
    let mut attrs = Vec::new();
    let mut i = from;
    loop {
        while i < body.len() && (body[i].is_ascii_whitespace() || body[i] == b'/') {
            i += 1;
        }
        if i >= body.len() {
            return (attrs, body.len());
        }
        if body[i] == b'>' {
            return (attrs, i + 1);
        }
        let ns = i;
        while i < body.len()
            && !matches!(body[i], b'=' | b'>' | b'/')
            && !body[i].is_ascii_whitespace()
        {
            i += 1;
        }
        let name = (ns, i);
        while i < body.len() && body[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut value = None;
        if i < body.len() && body[i] == b'=' {
            i += 1;
            while i < body.len() && body[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < body.len() && matches!(body[i], b'"' | b'\'') {
                let q = body[i];
                let vs = i + 1;
                let ve = body[vs..]
                    .iter()
                    .position(|b| *b == q)
                    .map_or(body.len(), |p| vs + p);
                value = Some((vs, ve));
                i = (ve + 1).min(body.len());
            } else {
                let vs = i;
                while i < body.len() && body[i] != b'>' && !body[i].is_ascii_whitespace() {
                    i += 1;
                }
                value = Some((vs, i));
            }
        }
        attrs.push(Attr { name, value });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_inputs_skip_comments_and_raw_text() {
        let body = b"<!-- <input type=hidden name=a value=1> --><script>'<input type=hidden name=b value=2>'</script>\
            <INPUT value='3' NAME=c Type=\"hidden\"><input name=d value=4><input type=hidden name=e>";
        let found = hidden_inputs(body, 8);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].name, found[0].value), (&b"c"[..], &b"3"[..]));
        assert_eq!(&body[found[0].range.0..found[0].range.1], b"3");
    }

    #[test]
    fn character_references_are_undone() {
        assert_eq!(
            unescape(b"a&quot;b&#34;c&#x2B;d&amp;quot;"),
            b"a\"b\"c+d&quot;"
        );
        assert_eq!(unescape(b"&nope;&;&#999;&"), b"&nope;&;&#999;&");
    }

    proptest::proptest! {
        /// Arbitrary bytes, biased to markup, neither panic nor yield a
        /// range outside the body.
        #[test]
        fn arbitrary_markup_is_read_safely(
            body in "(<input|<!--|-->|<script|</script|type=hidden|name=|value=|[\"'<>&;= #x0-9a-z]|\\PC){0,80}",
        ) {
            let bytes = body.as_bytes();
            for h in hidden_inputs(bytes, 16) {
                proptest::prop_assert_eq!(&bytes[h.range.0..h.range.1], h.value);
                proptest::prop_assert!(unescape(h.value).len() <= h.value.len());
            }
        }
    }
}
