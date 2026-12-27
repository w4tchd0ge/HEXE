//! Byte-level, whitespace-only JSON reformatter behind `json-beautify` and
//! `json-minify`.
//!
//! It validates strict RFC 8259 and re-emits every string and number
//! **verbatim**, so key order, duplicate keys, escapes, big integers and
//! `1.0` survive (a `serde_json::Value` round trip would lose them). Only
//! whitespace between tokens changes. Nesting is capped at
//! [`MAX_JSON_DEPTH`]; a leading UTF-8 BOM is skipped; empty `{}`/`[]` stay
//! compact; no trailing newline. Errors carry the byte offset and what was
//! expected. Optionally the members of every object are put in key order
//! (keys compared decoded, as UTF-16 code units, the sort stable) by moving
//! their already-written text, so values stay verbatim there too.

use thiserror::Error;

use crate::ops::{Capped, OpError};

/// Deepest nesting of objects and arrays accepted.
pub const MAX_JSON_DEPTH: usize = 256;

/// Why the reformatter rejected its input.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum JsonError {
    /// Not RFC 8259 JSON.
    #[error("invalid JSON at byte {offset}: {reason}")]
    Syntax {
        /// Offset in the input (BOM included).
        offset: usize,
        /// What was expected (`expected ':'`).
        reason: &'static str,
    },
    /// Nesting deeper than [`MAX_JSON_DEPTH`].
    #[error("JSON nested deeper than {max}")]
    TooDeep {
        /// The cap.
        max: usize,
    },
}

/// Output layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Layout<'u> {
    /// No whitespace at all.
    Minify,
    /// One member per line, indented by this unit per level.
    Pretty(&'u [u8]),
}

/// Reformats `input` (see the module docs), producing at most `limit` bytes.
#[cfg(test)]
pub(super) fn reformat(input: &[u8], layout: Layout<'_>, limit: usize) -> Result<Vec<u8>, OpError> {
    reformat_with(input, layout, false, limit)
}

/// [`reformat`], with the members of every object optionally sorted by key
/// (see [`sort_members`]).
pub(super) fn reformat_with(
    input: &[u8],
    layout: Layout<'_>,
    sort_keys: bool,
    limit: usize,
) -> Result<Vec<u8>, OpError> {
    let pos = if input.starts_with(b"\xEF\xBB\xBF") {
        3
    } else {
        0
    };
    let mut f = Formatter {
        src: input,
        pos,
        out: Capped::new(limit, input.len()),
        layout,
        sort_keys,
        breaks: None,
    };
    f.document()?;
    Ok(f.out.into_inner())
}

/// Where [`Layout::Pretty`] would break the lines of `input`: the offset
/// each new line starts at and its nesting level, in input order, at most
/// `max` of them. The same scan as the reformatter's, so what this accepts
/// is what `json-beautify` accepts.
pub(super) fn breaks(input: &[u8], max: usize) -> Result<Vec<(usize, usize)>, OpError> {
    let mut f = Formatter {
        src: input,
        pos: if input.starts_with(b"\xEF\xBB\xBF") {
            3
        } else {
            0
        },
        out: Capped::new(input.len(), input.len()),
        layout: Layout::Minify,
        sort_keys: false,
        breaks: Some((Vec::new(), max)),
    };
    f.document()?;
    Ok(f.breaks.map(|(v, _)| v).unwrap_or_default())
}

struct Formatter<'a, 'u> {
    src: &'a [u8],
    pos: usize,
    out: Capped,
    layout: Layout<'u>,
    sort_keys: bool,
    /// The line starts found so far and how many are accepted
    /// ([`breaks`]); `None` when only the output is wanted.
    breaks: Option<(Vec<(usize, usize)>, usize)>,
}

/// One object member as written to the output: its decoded key (UTF-16 code
/// units, what JavaScript's `sort()` compares) and where its `"key": value`
/// text sits in the output.
struct Member {
    key: Vec<u16>,
    start: usize,
    end: usize,
}

/// Rewrites the members of one object, already in `out` in input order and
/// separated by identical separators, in ascending key order. The sort is
/// stable, so duplicate keys keep their input order. The region keeps its
/// length, so no cap can be crossed.
fn sort_members(out: &mut [u8], mut members: Vec<Member>) {
    let (Some(first), Some(second), Some(last)) = (members.first(), members.get(1), members.last())
    else {
        return;
    };
    let (region_start, region_end) = (first.start, last.end);
    let sep = out
        .get(first.end..second.start)
        .unwrap_or_default()
        .to_vec();
    members.sort_by(|a, b| a.key.cmp(&b.key));
    let mut region = Vec::with_capacity(region_end.saturating_sub(region_start));
    for (i, m) in members.iter().enumerate() {
        if i > 0 {
            region.extend_from_slice(&sep);
        }
        region.extend_from_slice(out.get(m.start..m.end).unwrap_or_default());
    }
    if let Some(slot) = out.get_mut(region_start..region_end) {
        if slot.len() == region.len() {
            slot.copy_from_slice(&region);
        }
    }
}

/// The UTF-16 code units of a validated JSON string token (quotes
/// included), escapes decoded.
fn decode_key(token: &[u8]) -> Vec<u16> {
    let body = token
        .get(1..token.len().saturating_sub(1))
        .unwrap_or_default();
    let mut units = Vec::with_capacity(body.len());
    let mut i = 0;
    while let Some(&b) = body.get(i) {
        if b == b'\\' {
            let unit = match body.get(i + 1) {
                Some(b'b') => 0x08,
                Some(b'f') => 0x0C,
                Some(b'n') => 0x0A,
                Some(b'r') => 0x0D,
                Some(b't') => 0x09,
                Some(b'u') => {
                    let unit = body
                        .get(i + 2..i + 6)
                        .and_then(|h| std::str::from_utf8(h).ok())
                        .and_then(|h| u16::from_str_radix(h, 16).ok())
                        .unwrap_or(0);
                    units.push(unit);
                    i += 6;
                    continue;
                }
                Some(&other) => u16::from(other),
                None => break,
            };
            units.push(unit);
            i += 2;
            continue;
        }
        // The text up to the next escape is valid UTF-8 (`string` checked it).
        let run_end = body
            .get(i..)
            .and_then(|rest| rest.iter().position(|&c| c == b'\\'))
            .map_or(body.len(), |p| i + p);
        let run = body.get(i..run_end).unwrap_or_default();
        units.extend(String::from_utf8_lossy(run).encode_utf16());
        i = run_end;
    }
    units
}

impl Formatter<'_, '_> {
    /// The whole input: one value with nothing but whitespace around it.
    fn document(&mut self) -> Result<(), OpError> {
        self.ws();
        self.value(0)?;
        self.ws();
        if self.pos < self.src.len() {
            return Err(self.err("unexpected data after the value"));
        }
        Ok(())
    }

    fn err(&self, reason: &'static str) -> OpError {
        OpError::Json(JsonError::Syntax {
            offset: self.pos,
            reason,
        })
    }

    fn peek(&self) -> Option<u8> {
        self.src.get(self.pos).copied()
    }

    /// Skips insignificant whitespace.
    fn ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    /// Copies `src[start..self.pos]` to the output.
    fn copy_from(&mut self, start: usize) -> Result<(), OpError> {
        let slice = self.src.get(start..self.pos).unwrap_or_default();
        self.out.push(slice)
    }

    /// A newline plus `level` indents (pretty layout only) before the
    /// token at input offset `at`.
    fn newline(&mut self, level: usize, at: usize) -> Result<(), OpError> {
        if let Some((found, max)) = &mut self.breaks {
            if found.len() >= *max {
                return Err(OpError::OutputTooLarge { limit: *max });
            }
            found.push((at, level));
        }
        if let Layout::Pretty(unit) = self.layout {
            self.out.push_byte(b'\n')?;
            for _ in 0..level {
                self.out.push(unit)?;
            }
        }
        Ok(())
    }

    /// One value at nesting `level` (the number of containers around it).
    fn value(&mut self, level: usize) -> Result<(), OpError> {
        match self.peek() {
            Some(b'{') => self.container(level, b'}', "expected ',' or '}'"),
            Some(b'[') => self.container(level, b']', "expected ',' or ']'"),
            Some(b'"') => self.string(),
            Some(b'-' | b'0'..=b'9') => self.number(),
            Some(b't') => self.literal(b"true"),
            Some(b'f') => self.literal(b"false"),
            Some(b'n') => self.literal(b"null"),
            _ => Err(self.err("expected a value")),
        }
    }

    /// An object or array; the opening bracket is at `self.pos`.
    fn container(
        &mut self,
        level: usize,
        close: u8,
        sep_reason: &'static str,
    ) -> Result<(), OpError> {
        let inner = level + 1;
        if inner > MAX_JSON_DEPTH {
            return Err(OpError::Json(JsonError::TooDeep {
                max: MAX_JSON_DEPTH,
            }));
        }
        let object = close == b'}';
        let open = if object { b'{' } else { b'[' };
        self.pos += 1;
        self.out.push_byte(open)?;
        self.ws();
        if self.peek() == Some(close) {
            self.pos += 1;
            return self.out.push_byte(close);
        }
        let sorting = object && self.sort_keys;
        let mut members = Vec::new();
        loop {
            self.newline(inner, self.pos)?;
            let member_start = self.out.len();
            let key_start = self.pos;
            let mut key_end = key_start;
            if object {
                if self.peek() != Some(b'"') {
                    return Err(self.err("expected a string key"));
                }
                self.string()?;
                key_end = self.pos;
                self.ws();
                if self.peek() != Some(b':') {
                    return Err(self.err("expected ':'"));
                }
                self.pos += 1;
                self.out.push_byte(b':')?;
                if matches!(self.layout, Layout::Pretty(_)) {
                    self.out.push_byte(b' ')?;
                }
                self.ws();
            }
            self.value(inner)?;
            if sorting {
                members.push(Member {
                    key: decode_key(self.src.get(key_start..key_end).unwrap_or_default()),
                    start: member_start,
                    end: self.out.len(),
                });
            }
            self.ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    self.out.push_byte(b',')?;
                    self.ws();
                }
                Some(c) if c == close => {
                    let at = self.pos;
                    self.pos += 1;
                    if sorting {
                        sort_members(&mut self.out.buf, std::mem::take(&mut members));
                    }
                    self.newline(level, at)?;
                    return self.out.push_byte(close);
                }
                _ => return Err(self.err(sep_reason)),
            }
        }
    }

    /// A string, copied verbatim; the opening quote is at `self.pos`.
    fn string(&mut self) -> Result<(), OpError> {
        let start = self.pos;
        self.pos += 1;
        loop {
            match self.peek() {
                None => return Err(self.err("unterminated string")),
                Some(b'"') => {
                    self.pos += 1;
                    break;
                }
                Some(b'\\') => {
                    self.pos += 1;
                    match self.peek() {
                        Some(b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't') => {
                            self.pos += 1;
                        }
                        Some(b'u') => {
                            self.pos += 1;
                            for _ in 0..4 {
                                if !self.peek().is_some_and(|b| b.is_ascii_hexdigit()) {
                                    return Err(self.err("expected four hex digits after \\u"));
                                }
                                self.pos += 1;
                            }
                        }
                        _ => return Err(self.err("invalid escape")),
                    }
                }
                Some(0x00..=0x1F) => return Err(self.err("control character in string")),
                Some(_) => self.pos += 1,
            }
        }
        // Quotes and backslashes are ASCII, so no UTF-8 sequence was cut
        // by the scan; check the text between the quotes as a whole.
        let body = self.src.get(start..self.pos).unwrap_or_default();
        if let Err(e) = std::str::from_utf8(body) {
            return Err(OpError::Json(JsonError::Syntax {
                offset: start + e.valid_up_to(),
                reason: "invalid UTF-8 in string",
            }));
        }
        self.copy_from(start)
    }

    /// One or more ASCII digits.
    fn digits(&mut self) -> Result<(), OpError> {
        if !self.peek().is_some_and(|b| b.is_ascii_digit()) {
            return Err(self.err("expected a digit"));
        }
        while self.peek().is_some_and(|b| b.is_ascii_digit()) {
            self.pos += 1;
        }
        Ok(())
    }

    /// A number, copied verbatim (RFC 8259 §6 grammar).
    fn number(&mut self) -> Result<(), OpError> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => self.pos += 1,
            Some(b'1'..=b'9') => self.digits()?,
            _ => return Err(self.err("expected a digit")),
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            self.digits()?;
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            self.digits()?;
        }
        self.copy_from(start)
    }

    /// `true`, `false` or `null`.
    fn literal(&mut self, word: &'static [u8]) -> Result<(), OpError> {
        let end = self.pos.saturating_add(word.len());
        if self.src.get(self.pos..end) != Some(word) {
            return Err(self.err("expected a value"));
        }
        self.pos = end;
        self.out.push(word)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn min(s: &str) -> Result<String, OpError> {
        reformat(s.as_bytes(), Layout::Minify, usize::MAX).map(|v| String::from_utf8(v).unwrap())
    }

    fn pretty(s: &str) -> Result<String, OpError> {
        reformat(s.as_bytes(), Layout::Pretty(b"  "), usize::MAX)
            .map(|v| String::from_utf8(v).unwrap())
    }

    fn syntax(offset: usize, reason: &'static str) -> OpError {
        OpError::Json(JsonError::Syntax { offset, reason })
    }

    #[test]
    fn beautify_layout() {
        let src = r#"{"b":1,"a":[1,2,{}],"c":{"d":[]},"e":"x"}"#;
        assert_eq!(
            pretty(src).unwrap(),
            "{\n  \"b\": 1,\n  \"a\": [\n    1,\n    2,\n    {}\n  ],\n  \"c\": {\n    \"d\": []\n  },\n  \"e\": \"x\"\n}"
        );
    }

    #[test]
    fn tab_indent() {
        let out = reformat(b"[1,[2]]", Layout::Pretty(b"\t"), usize::MAX).unwrap();
        assert_eq!(out, b"[\n\t1,\n\t[\n\t\t2\n\t]\n]");
    }

    #[test]
    fn minify_strips_whitespace_only() {
        let src = " {\r\n \"a\" : [ 1 , 2 ] ,\t\"b\" : { } , \"c\" : [ ] }\n";
        assert_eq!(min(src).unwrap(), r#"{"a":[1,2],"b":{},"c":[]}"#);
    }

    #[test]
    fn keeps_key_order_duplicates_and_literals_verbatim() {
        let src = r#"{"z":1.0,"a":1e400,"z":123456789012345678901234567890,"s":"\u00e9\/\n","t":-0.5E-3}"#;
        assert_eq!(min(src).unwrap(), src);
        let p = pretty(src).unwrap();
        assert!(p.contains("\"z\": 1.0"));
        assert!(p.contains("\"a\": 1e400"));
        assert!(p.contains("123456789012345678901234567890"));
        assert!(p.contains(r#""s": "\u00e9\/\n""#));
        assert_eq!(min(&p).unwrap(), src);
    }

    #[test]
    fn scalars_and_bom() {
        assert_eq!(min("  42 ").unwrap(), "42");
        assert_eq!(pretty("\"x\"").unwrap(), "\"x\"");
        assert_eq!(
            min("\u{feff}[true,false,null]").unwrap(),
            "[true,false,null]"
        );
        // Offsets count the BOM.
        assert_eq!(min("\u{feff}[1,]"), Err(syntax(6, "expected a value")));
    }

    #[test]
    fn non_ascii_strings_kept() {
        assert_eq!(min("[ \"ß→😀\" ]").unwrap(), "[\"ß→😀\"]");
    }

    #[test]
    fn error_offsets() {
        assert_eq!(min(r#"{"a" 1}"#), Err(syntax(5, "expected ':'")));
        assert_eq!(
            min(r#"{"a":1 "b":2}"#),
            Err(syntax(7, "expected ',' or '}'"))
        );
        assert_eq!(min("[1 2]"), Err(syntax(3, "expected ',' or ']'")));
        assert_eq!(min("{1:2}"), Err(syntax(1, "expected a string key")));
        assert_eq!(min(""), Err(syntax(0, "expected a value")));
        assert_eq!(
            min("[1] x"),
            Err(syntax(4, "unexpected data after the value"))
        );
        assert_eq!(min("01"), Err(syntax(1, "unexpected data after the value")));
        assert_eq!(min("1."), Err(syntax(2, "expected a digit")));
        assert_eq!(min("-"), Err(syntax(1, "expected a digit")));
        assert_eq!(min("1e+"), Err(syntax(3, "expected a digit")));
        assert_eq!(min("\"ab"), Err(syntax(3, "unterminated string")));
        assert_eq!(min("\"a\\q\""), Err(syntax(3, "invalid escape")));
        assert_eq!(
            min("\"\\u12g4\""),
            Err(syntax(5, "expected four hex digits after \\u"))
        );
        assert_eq!(
            min("\"a\tb\""),
            Err(syntax(2, "control character in string"))
        );
        assert_eq!(min("tru"), Err(syntax(0, "expected a value")));
        assert_eq!(min("{\"a\":1,}"), Err(syntax(7, "expected a string key")));
        assert_eq!(min("NaN"), Err(syntax(0, "expected a value")));
        let bad = reformat(b"[\"a\xFFb\"]", Layout::Minify, usize::MAX);
        assert_eq!(bad, Err(syntax(3, "invalid UTF-8 in string")));
    }

    #[test]
    fn depth_cap() {
        let ok = format!("{}{}", "[".repeat(256), "]".repeat(256));
        assert_eq!(min(&ok).unwrap(), ok);
        let deep = format!("{}{}", "[".repeat(257), "]".repeat(257));
        assert_eq!(
            min(&deep),
            Err(OpError::Json(JsonError::TooDeep { max: 256 }))
        );
        assert_eq!(
            JsonError::TooDeep { max: 256 }.to_string(),
            "JSON nested deeper than 256"
        );
    }

    #[test]
    fn output_cap() {
        let src = format!("[{}]", vec!["1"; 1000].join(","));
        assert_eq!(
            reformat(src.as_bytes(), Layout::Pretty(b"    "), 2000),
            Err(OpError::OutputTooLarge { limit: 2000 })
        );
        assert!(reformat(src.as_bytes(), Layout::Minify, src.len()).is_ok());
    }

    #[test]
    fn error_message() {
        assert_eq!(
            min(r#"{"a" 1}"#).unwrap_err().to_string(),
            "invalid JSON at byte 5: expected ':'"
        );
    }

    /// Arbitrary JSON text with random whitespace between tokens.
    fn json_text() -> impl Strategy<Value = String> {
        let ws = prop::sample::select(vec!["", " ", "\n", "\t ", "\r\n  "]);
        let leaf = prop_oneof![
            Just("null".to_owned()),
            Just("true".to_owned()),
            Just("1.0".to_owned()),
            Just("-0".to_owned()),
            Just("12345678901234567890123".to_owned()),
            Just("2.5E+10".to_owned()),
            "[a-zA-Z0-9 ßé😀]{0,6}".prop_map(|s| format!("\"{s}\"")),
            Just(r#""\u00e9\"\\""#.to_owned()),
        ];
        leaf.prop_recursive(4, 32, 4, move |inner| {
            let ws = ws.clone();
            prop_oneof![
                (prop::collection::vec((inner.clone(), ws.clone()), 0..4)).prop_map(|items| {
                    let body: Vec<String> = items
                        .into_iter()
                        .map(|(v, w)| format!("{w}{v}{w}"))
                        .collect();
                    format!("[{}]", body.join(","))
                }),
                (prop::collection::vec(("[a-z]{0,3}", inner, ws), 0..4)).prop_map(|items| {
                    let body: Vec<String> = items
                        .into_iter()
                        .map(|(k, v, w)| format!("{w}\"{k}\"{w}:{w}{v}{w}"))
                        .collect();
                    format!("{{{}}}", body.join(","))
                }),
            ]
        })
    }

    proptest! {
        #[test]
        fn minify_idempotent_and_beautify_inverts(src in json_text()) {
            let m = min(&src).unwrap();
            prop_assert_eq!(min(&m).unwrap(), m.clone());
            let p = pretty(&src).unwrap();
            prop_assert_eq!(min(&p).unwrap(), m.clone());
            prop_assert_eq!(pretty(&m).unwrap(), p);
            // Same document as serde sees it (order preserved).
            let a: serde_json::Value = serde_json::from_str(&src).unwrap();
            let b: serde_json::Value = serde_json::from_str(&m).unwrap();
            prop_assert_eq!(a, b);
        }

        #[test]
        fn never_panics(data in prop::collection::vec(any::<u8>(), 0..256)) {
            let _ = reformat(&data, Layout::Minify, 64);
            let _ = reformat(&data, Layout::Pretty(b"  "), usize::MAX);
        }

        #[test]
        fn agrees_with_serde_on_validity(data in "[\\[\\]{}\",:0-9a-z. \\\\-]{0,24}") {
            // serde_json accepts exactly RFC 8259 for these inputs (no
            // depth or size issues at this length).
            let ours = reformat(data.as_bytes(), Layout::Minify, usize::MAX).is_ok();
            let serde = serde_json::from_str::<serde::de::IgnoredAny>(&data).is_ok();
            prop_assert_eq!(ours, serde, "input {:?}", data);
        }
    }
}
