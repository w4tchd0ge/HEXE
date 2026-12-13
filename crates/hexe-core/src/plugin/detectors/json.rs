//! A strict, bounded JSON scanner for the SC7 detectors: validates a whole
//! document and reports its leaf values with their byte ranges and
//! json-paths. Iterative (no recursion), linear in the input, depth-capped;
//! bytes ≥ 0x80 inside strings pass as they are (non-UTF-8 never fails).

use std::ops::Range;

/// The deepest container nesting a scanned document may have.
pub(super) const MAX_JSON_DEPTH: usize = 64;

/// What a leaf value is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LeafKind {
    /// A string; the range excludes the quotes and is still escaped.
    String,
    /// A number or `true` / `false` / `null`, as written.
    Raw,
}

/// One leaf value of a scanned document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Leaf {
    /// The json-path (`lang`, `user.roles[0]`, `[1]`).
    pub path: String,
    /// String or raw.
    pub kind: LeafKind,
    /// The value's bytes in the document (string contents without quotes).
    pub range: Range<usize>,
}

/// A container on the walk stack.
enum Frame {
    /// Inside an object; the current member's key range (escaped bytes).
    Object(Range<usize>),
    /// Inside an array; the current element's index.
    Array(usize),
}

/// Scans `doc` as one JSON value (whitespace around it allowed). `None`
/// unless the whole document is valid JSON within [`MAX_JSON_DEPTH`].
/// Leaves are collected up to `max_leaves` (the rest is still validated).
pub(super) fn scan(doc: &[u8], max_leaves: usize) -> Option<Vec<Leaf>> {
    let mut leaves = Vec::new();
    let mut stack: Vec<Frame> = Vec::new();
    let mut i = ws(doc, 0);
    'value: loop {
        // A value starts at `i`.
        let start = i;
        let kind = match *doc.get(i)? {
            b'{' => {
                i = ws(doc, i + 1);
                if doc.get(i) == Some(&b'}') {
                    i += 1;
                    None
                } else {
                    if stack.len() >= MAX_JSON_DEPTH {
                        return None;
                    }
                    let (key, next) = key(doc, i)?;
                    stack.push(Frame::Object(key));
                    i = next;
                    continue 'value;
                }
            }
            b'[' => {
                i = ws(doc, i + 1);
                if doc.get(i) == Some(&b']') {
                    i += 1;
                    None
                } else {
                    if stack.len() >= MAX_JSON_DEPTH {
                        return None;
                    }
                    stack.push(Frame::Array(0));
                    continue 'value;
                }
            }
            b'"' => {
                i = string_end(doc, i)?;
                Some((LeafKind::String, start + 1..i - 1))
            }
            b'-' | b'0'..=b'9' => {
                i = number_end(doc, i)?;
                Some((LeafKind::Raw, start..i))
            }
            b't' | b'f' | b'n' => {
                let lit: &[u8] = match doc.get(i) {
                    Some(b't') => b"true",
                    Some(b'f') => b"false",
                    _ => b"null",
                };
                if doc.get(i..i + lit.len())? != lit {
                    return None;
                }
                i += lit.len();
                Some((LeafKind::Raw, start..i))
            }
            _ => return None,
        };
        if let Some((kind, range)) = kind {
            if leaves.len() < max_leaves {
                leaves.push(Leaf {
                    path: path(doc, &stack),
                    kind,
                    range,
                });
            }
        }
        // After a value: close containers or move to the next member.
        loop {
            i = ws(doc, i);
            match stack.last_mut() {
                None => return (i == doc.len()).then_some(leaves),
                Some(Frame::Object(k)) => match doc.get(i) {
                    Some(b',') => {
                        let (key, next) = key(doc, ws(doc, i + 1))?;
                        *k = key;
                        i = next;
                        continue 'value;
                    }
                    Some(b'}') => {
                        stack.pop();
                        i += 1;
                    }
                    _ => return None,
                },
                Some(Frame::Array(index)) => match doc.get(i) {
                    Some(b',') => {
                        *index += 1;
                        i = ws(doc, i + 1);
                        continue 'value;
                    }
                    Some(b']') => {
                        stack.pop();
                        i += 1;
                    }
                    _ => return None,
                },
            }
        }
    }
}

/// True if `doc` is (after whitespace) an object or an array.
pub(super) fn is_container(doc: &[u8]) -> bool {
    matches!(doc.get(ws(doc, 0)), Some(b'{' | b'['))
}

/// A member key at `i` (the opening quote) and `:`: the key's escaped
/// contents and the offset of the value after the colon.
fn key(doc: &[u8], i: usize) -> Option<(Range<usize>, usize)> {
    if doc.get(i) != Some(&b'"') {
        return None;
    }
    let end = string_end(doc, i)?;
    let colon = ws(doc, end);
    if doc.get(colon) != Some(&b':') {
        return None;
    }
    Some((i + 1..end - 1, ws(doc, colon + 1)))
}

/// The offset just past the closing quote of the string opening at `i`.
pub(super) fn string_end(doc: &[u8], i: usize) -> Option<usize> {
    let mut j = i + 1;
    loop {
        match *doc.get(j)? {
            b'"' => return Some(j + 1),
            b'\\' => match *doc.get(j + 1)? {
                b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => j += 2,
                b'u' => {
                    let hex = doc.get(j + 2..j + 6)?;
                    if !hex.iter().all(u8::is_ascii_hexdigit) {
                        return None;
                    }
                    j += 6;
                }
                _ => return None,
            },
            0x00..=0x1F => return None,
            _ => j += 1,
        }
    }
}

/// The offset just past the number starting at `i` (strict JSON grammar).
fn number_end(doc: &[u8], mut i: usize) -> Option<usize> {
    let digit = |i: usize| doc.get(i).is_some_and(u8::is_ascii_digit);
    if doc.get(i) == Some(&b'-') {
        i += 1;
    }
    match doc.get(i) {
        Some(b'0') => i += 1,
        Some(b'1'..=b'9') => {
            while digit(i) {
                i += 1;
            }
        }
        _ => return None,
    }
    if doc.get(i) == Some(&b'.') {
        i += 1;
        if !digit(i) {
            return None;
        }
        while digit(i) {
            i += 1;
        }
    }
    if matches!(doc.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(doc.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        if !digit(i) {
            return None;
        }
        while digit(i) {
            i += 1;
        }
    }
    Some(i)
}

/// Skips JSON whitespace from `i`.
fn ws(doc: &[u8], mut i: usize) -> usize {
    while matches!(doc.get(i), Some(b' ' | b'\t' | b'\r' | b'\n')) {
        i += 1;
    }
    i
}

/// The json-path of the value at the top of `stack`.
fn path(doc: &[u8], stack: &[Frame]) -> String {
    let mut out = String::new();
    for frame in stack {
        match frame {
            Frame::Object(k) => {
                if !out.is_empty() {
                    out.push('.');
                }
                let raw = doc.get(k.clone()).unwrap_or_default();
                out.push_str(&String::from_utf8_lossy(&crate::insertion::json_unescape(
                    raw,
                )));
            }
            Frame::Array(index) => {
                out.push('[');
                out.push_str(&index.to_string());
                out.push(']');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(doc: &str) -> Option<Vec<(String, String)>> {
        scan(doc.as_bytes(), 100).map(|l| {
            l.into_iter()
                .map(|l| (l.path, doc[l.range].to_owned()))
                .collect()
        })
    }

    #[test]
    fn leaves_paths_and_ranges() {
        let got = paths(r#" {"a":"x\"y","b":[1,true,{"c":null}],"d":{}} "#).unwrap();
        let want: Vec<(String, String)> = [
            ("a", "x\\\"y"),
            ("b[0]", "1"),
            ("b[1]", "true"),
            ("b[2].c", "null"),
        ]
        .iter()
        .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
        .collect();
        assert_eq!(got, want);
        assert_eq!(paths("[]").unwrap(), vec![]);
        assert_eq!(
            paths("-1.5e+3").unwrap(),
            vec![(String::new(), "-1.5e+3".to_owned())]
        );
    }

    #[test]
    fn invalid_documents_are_refused() {
        for bad in [
            "",
            "{",
            "[1,2",
            "{\"a\"}",
            "{\"a\":1,}",
            "[1]]",
            "01",
            "1.",
            "tru",
            "\"\u{1}\"",
            "{\"a\":\"\\q\"}",
            "[1] x",
        ] {
            assert!(paths(bad).is_none(), "{bad:?}");
        }
        let deep = "[".repeat(100_000);
        assert!(scan(deep.as_bytes(), 10).is_none());
        let ok_deep = format!(
            "{}{}",
            "[".repeat(MAX_JSON_DEPTH),
            "]".repeat(MAX_JSON_DEPTH)
        );
        assert!(scan(ok_deep.as_bytes(), 10).is_some());
    }

    #[test]
    fn non_utf8_strings_pass() {
        let doc = b"{\"a\":\"\xff\xfe\"}";
        let l = scan(doc, 10).unwrap();
        assert_eq!(&doc[l[0].range.clone()], b"\xff\xfe");
    }
}
