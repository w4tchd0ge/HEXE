//! SC7.c `graphql`: `graphql.field` points on the argument literals of a
//! GraphQL document, named `<field>.<arg>` (`user.id`, `orders.status`)
//! (plan §8). Carriers: a JSON body's top-level `query` string, a `query`
//! URL or form parameter, and an `application/graphql` body. Variables
//! (`$id`), lists and input objects are not literals.
//!
//! Each point is layered: its span is the carrier value, its
//! [`Encoding::Chain`] splices the literal into the document as written —
//! a string GraphQL-escaped, then JSON-escaped inside a JSON string — and
//! re-encodes the percent layer of a URL carrier. A text that does not
//! parse as an executable GraphQL document (`red shoes size(42)`, SQL) is
//! no carrier.

use std::ops::Range;

use crate::http::{HttpMessage, Span};
use crate::insertion::{discover_with, Context, DiscoverOptions, Encoding};
use crate::plugin::scanner::{DetectedPoint, MAX_DETECTED_POINTS};

use super::{body_usable, chain, leaf_round_trips, media_type, url_layer, MAX_GRAPHQL_DOC};

/// The deepest selection / value nesting parsed.
const MAX_DEPTH: usize = 64;

/// The GraphQL argument points of `msg`.
pub(crate) fn detect(msg: &HttpMessage, options: DiscoverOptions) -> Vec<DetectedPoint> {
    let mut out = Vec::new();
    let graphql_body = media_type(msg).as_deref() == Some("application/graphql");
    if graphql_body && body_usable(msg) {
        let span = msg.body_span();
        let doc = msg.span_bytes(span);
        emit(&mut out, span, doc, doc, &[], false, None);
        return out;
    }
    let carriers = discover_with(
        msg,
        DiscoverOptions {
            structural: false,
            host: false,
            ..options
        },
    )
    .points;
    for p in carriers {
        if out.len() >= MAX_DETECTED_POINTS {
            break;
        }
        let raw = p.base_value.as_slice();
        if raw.len() > MAX_GRAPHQL_DOC * 3 {
            continue;
        }
        match &p.context {
            Context::BodyJsonValue(path)
                if path == "query" && p.encoding == Encoding::JsonString =>
            {
                let Some((doc, map)) = json_unescape_mapped(raw) else {
                    continue;
                };
                emit(&mut out, p.span, raw, &doc, &[], true, Some(&map));
            }
            Context::ParamValue | Context::BodyFormValue if p.name == "query" => {
                let Some((doc, step)) = url_layer(raw) else {
                    continue;
                };
                emit(&mut out, p.span, raw, &doc, &[step], false, None);
            }
            _ => {}
        }
    }
    out
}

/// Parses `doc` and pushes one point per argument literal. `inner` is the
/// document as the chain splices it: `doc` itself, or (with `map`, a JSON
/// carrier) the escaped string contents, `map` turning a `doc` offset
/// into an `inner` one.
fn emit(
    out: &mut Vec<DetectedPoint>,
    span: Span,
    carrier: &[u8],
    doc: &[u8],
    layers: &[crate::transmuter::Transform],
    json: bool,
    map: Option<&[usize]>,
) {
    if doc.len() > MAX_GRAPHQL_DOC {
        return;
    }
    let Some(literals) = parse(doc) else {
        return;
    };
    let inner = if map.is_some() { carrier } else { doc };
    for lit in literals {
        if out.len() >= MAX_DETECTED_POINTS {
            return;
        }
        let (start, end) = match map {
            Some(m) => match (m.get(lit.range.start), m.get(lit.range.end)) {
                (Some(&s), Some(&e)) => (s, e),
                _ => continue,
            },
            None => (lit.range.start, lit.range.end),
        };
        let encoding = match (lit.string, json) {
            (true, _) => Encoding::GraphqlString { json },
            // A raw literal in a JSON string still needs JSON escaping.
            (false, true) => Encoding::JsonString,
            (false, false) => Encoding::None,
        };
        let written = inner.get(start..end).unwrap_or_default();
        if !leaf_round_trips(&encoding, written) {
            continue;
        }
        if let Some(e) = chain(carrier, inner, start, end, encoding, layers) {
            out.push(DetectedPoint::new(span, Context::GraphqlField, lit.name).with_encoding(e));
        }
    }
}

/// The inside of a JSON string, unescaped, with `map[k]` the offset in
/// `raw` where decoded byte `k` comes from (`map[len]` = `raw.len()`).
/// `None` on a malformed escape or a lone surrogate.
fn json_unescape_mapped(raw: &[u8]) -> Option<(Vec<u8>, Vec<usize>)> {
    let mut out = Vec::with_capacity(raw.len());
    let mut map = Vec::with_capacity(raw.len() + 1);
    let mut i = 0;
    while let Some(&b) = raw.get(i) {
        if b != b'\\' {
            out.push(b);
            map.push(i);
            i += 1;
            continue;
        }
        let (bytes, width): (Vec<u8>, usize) = match *raw.get(i + 1)? {
            b'"' => (vec![b'"'], 2),
            b'\\' => (vec![b'\\'], 2),
            b'/' => (vec![b'/'], 2),
            b'n' => (vec![b'\n'], 2),
            b't' => (vec![b'\t'], 2),
            b'r' => (vec![b'\r'], 2),
            b'b' => (vec![0x08], 2),
            b'f' => (vec![0x0c], 2),
            b'u' => {
                let hex = std::str::from_utf8(raw.get(i + 2..i + 6)?).ok()?;
                let c = char::from_u32(u32::from_str_radix(hex, 16).ok()?)?;
                let mut buf = [0u8; 4];
                (c.encode_utf8(&mut buf).as_bytes().to_vec(), 6)
            }
            _ => return None,
        };
        for byte in bytes {
            out.push(byte);
            map.push(i);
        }
        i += width;
    }
    map.push(raw.len());
    Some((out, map))
}

/// An argument literal: its point name, range in the document (a string's
/// contents without quotes) and whether it is a string.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Literal {
    name: String,
    range: Range<usize>,
    string: bool,
}

/// One lexical token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tok {
    /// A punctuator (`{`, `(`, `:`, `$`, `@`, `!`, `=`, `[`, `]`, `|`, `&`,
    /// `)`, `}`) or `.` for `...`.
    Punct(u8),
    /// A name.
    Name,
    /// An int or float.
    Number,
    /// A string (`"…"`).
    Str,
    /// A block string (`"""…"""`).
    Block,
}

/// Tokenizes `doc` (ignoring whitespace, commas and comments). `None` on a
/// byte no token starts with or an unterminated string.
fn lex(doc: &[u8]) -> Option<Vec<(Tok, Range<usize>)>> {
    let mut out = Vec::new();
    let mut i = 0;
    if doc.starts_with(b"\xEF\xBB\xBF") {
        i = 3;
    }
    while let Some(&b) = doc.get(i) {
        let start = i;
        match b {
            b' ' | b'\t' | b'\r' | b'\n' | b',' => i += 1,
            b'#' => {
                while doc.get(i).is_some_and(|&c| c != b'\n' && c != b'\r') {
                    i += 1;
                }
            }
            b'{' | b'}' | b'(' | b')' | b'[' | b']' | b':' | b'$' | b'@' | b'!' | b'=' | b'|'
            | b'&' => {
                i += 1;
                out.push((Tok::Punct(b), start..i));
            }
            b'.' => {
                if doc.get(i..i + 3) != Some(b"...") {
                    return None;
                }
                i += 3;
                out.push((Tok::Punct(b'.'), start..i));
            }
            b'_' | b'A'..=b'Z' | b'a'..=b'z' => {
                while doc
                    .get(i)
                    .is_some_and(|&c| c == b'_' || c.is_ascii_alphanumeric())
                {
                    i += 1;
                }
                out.push((Tok::Name, start..i));
            }
            b'-' | b'0'..=b'9' => {
                i += 1;
                while doc.get(i).is_some_and(|&c| {
                    c.is_ascii_digit() || matches!(c, b'.' | b'e' | b'E' | b'+' | b'-')
                }) {
                    i += 1;
                }
                // A number runs straight into a name only when malformed.
                if doc
                    .get(i)
                    .is_some_and(|&c| c == b'_' || c.is_ascii_alphabetic())
                {
                    return None;
                }
                out.push((Tok::Number, start..i));
            }
            b'"' if doc.get(i..i + 3) == Some(b"\"\"\"") => {
                i += 3;
                loop {
                    match doc.get(i..i + 3)? {
                        b"\"\"\"" => break,
                        [b'\\', b'"', _] if doc.get(i..i + 4) == Some(b"\\\"\"\"") => i += 4,
                        _ => i += 1,
                    }
                }
                i += 3;
                out.push((Tok::Block, start..i));
            }
            b'"' => {
                i += 1;
                loop {
                    match *doc.get(i)? {
                        b'"' => break,
                        b'\\' => i += 2,
                        b'\n' | b'\r' => return None,
                        _ => i += 1,
                    }
                }
                i += 1;
                out.push((Tok::Str, start..i));
            }
            _ => return None,
        }
    }
    Some(out)
}

/// The recursive-descent parser over the tokens (depth-capped).
struct Parser<'a> {
    doc: &'a [u8],
    toks: Vec<(Tok, Range<usize>)>,
    at: usize,
    found: Vec<Literal>,
}

/// Parses `doc` as an executable GraphQL document and returns its field
/// argument literals (at most [`MAX_DETECTED_POINTS`]). `None` when it is
/// not one.
fn parse(doc: &[u8]) -> Option<Vec<Literal>> {
    let toks = lex(doc)?;
    let mut p = Parser {
        doc,
        toks,
        at: 0,
        found: Vec::new(),
    };
    if p.toks.is_empty() {
        return None;
    }
    while p.at < p.toks.len() {
        p.definition()?;
    }
    Some(p.found)
}

impl Parser<'_> {
    fn peek(&self) -> Option<Tok> {
        self.toks.get(self.at).map(|t| t.0)
    }

    fn text(&self) -> &[u8] {
        self.toks
            .get(self.at)
            .and_then(|t| self.doc.get(t.1.clone()))
            .unwrap_or_default()
    }

    fn bump(&mut self) -> Option<(Tok, Range<usize>)> {
        let t = self.toks.get(self.at).cloned();
        self.at += 1;
        t
    }

    fn expect(&mut self, p: u8) -> Option<()> {
        (self.bump()?.0 == Tok::Punct(p)).then_some(())
    }

    fn name(&mut self) -> Option<Range<usize>> {
        match self.bump()? {
            (Tok::Name, r) => Some(r),
            _ => None,
        }
    }

    fn definition(&mut self) -> Option<()> {
        match self.peek()? {
            Tok::Punct(b'{') => self.selection_set(0),
            Tok::Name => match self.text() {
                b"query" | b"mutation" | b"subscription" => {
                    self.bump();
                    if self.peek() == Some(Tok::Name) {
                        self.bump();
                    }
                    if self.peek() == Some(Tok::Punct(b'(')) {
                        self.variable_definitions()?;
                    }
                    self.directives(0)?;
                    self.selection_set(0)
                }
                b"fragment" => {
                    self.bump();
                    self.name()?;
                    if self.bump()?.0 != Tok::Name {
                        return None;
                    }
                    self.name()?; // the type condition after `on`
                    self.directives(0)?;
                    self.selection_set(0)
                }
                _ => None,
            },
            _ => None,
        }
    }

    fn variable_definitions(&mut self) -> Option<()> {
        self.expect(b'(')?;
        loop {
            if self.peek()? == Tok::Punct(b')') {
                self.bump();
                return Some(());
            }
            self.expect(b'$')?;
            self.name()?;
            self.expect(b':')?;
            self.ty(0)?;
            if self.peek() == Some(Tok::Punct(b'=')) {
                self.bump();
                self.value(0, None)?;
            }
            self.directives(0)?;
        }
    }

    fn ty(&mut self, depth: usize) -> Option<()> {
        if depth > MAX_DEPTH {
            return None;
        }
        match self.bump()?.0 {
            Tok::Name => {}
            Tok::Punct(b'[') => {
                self.ty(depth + 1)?;
                self.expect(b']')?;
            }
            _ => return None,
        }
        if self.peek() == Some(Tok::Punct(b'!')) {
            self.bump();
        }
        Some(())
    }

    fn directives(&mut self, depth: usize) -> Option<()> {
        while self.peek() == Some(Tok::Punct(b'@')) {
            self.bump();
            self.name()?;
            if self.peek() == Some(Tok::Punct(b'(')) {
                self.arguments(depth, None)?;
            }
        }
        Some(())
    }

    fn selection_set(&mut self, depth: usize) -> Option<()> {
        if depth > MAX_DEPTH {
            return None;
        }
        self.expect(b'{')?;
        let mut any = false;
        loop {
            match self.peek()? {
                Tok::Punct(b'}') => {
                    self.bump();
                    return any.then_some(());
                }
                Tok::Punct(b'.') => {
                    self.bump();
                    if self.peek() == Some(Tok::Name) && self.text() != b"on" {
                        self.bump(); // a fragment spread
                        self.directives(depth)?;
                    } else {
                        if self.peek() == Some(Tok::Name) {
                            self.bump();
                            self.name()?;
                        }
                        self.directives(depth)?;
                        self.selection_set(depth + 1)?;
                    }
                }
                Tok::Name => self.field(depth)?,
                _ => return None,
            }
            any = true;
        }
    }

    fn field(&mut self, depth: usize) -> Option<()> {
        let mut field = self.name()?;
        if self.peek() == Some(Tok::Punct(b':')) {
            self.bump();
            field = self.name()?; // after an alias, the field itself
        }
        if self.peek() == Some(Tok::Punct(b'(')) {
            self.arguments(depth, Some(field))?;
        }
        self.directives(depth)?;
        if self.peek() == Some(Tok::Punct(b'{')) {
            self.selection_set(depth + 1)?;
        }
        Some(())
    }

    /// `( name: value … )`; with `field`, literals become points.
    fn arguments(&mut self, depth: usize, field: Option<Range<usize>>) -> Option<()> {
        self.expect(b'(')?;
        let mut any = false;
        loop {
            if self.peek()? == Tok::Punct(b')') {
                self.bump();
                return any.then_some(());
            }
            let arg = self.name()?;
            self.expect(b':')?;
            let label = field.as_ref().map(|f| {
                format!(
                    "{}.{}",
                    String::from_utf8_lossy(self.doc.get(f.clone()).unwrap_or_default()),
                    String::from_utf8_lossy(self.doc.get(arg.clone()).unwrap_or_default())
                )
            });
            self.value(depth, label)?;
            any = true;
        }
    }

    /// A value; with `label`, a literal (not a variable, list or object)
    /// becomes a point.
    fn value(&mut self, depth: usize, label: Option<String>) -> Option<()> {
        if depth > MAX_DEPTH {
            return None;
        }
        let (tok, range) = self.bump()?;
        let literal = match tok {
            Tok::Punct(b'$') => {
                self.name()?;
                None
            }
            Tok::Punct(b'[') => {
                while self.peek()? != Tok::Punct(b']') {
                    self.value(depth + 1, None)?;
                }
                self.bump();
                None
            }
            Tok::Punct(b'{') => {
                while self.peek()? != Tok::Punct(b'}') {
                    self.name()?;
                    self.expect(b':')?;
                    self.value(depth + 1, None)?;
                }
                self.bump();
                None
            }
            Tok::Str => Some((range.start + 1..range.end - 1, true)),
            Tok::Number | Tok::Name => Some((range, false)),
            // A block string is a literal, but not one we re-escape.
            Tok::Block => None,
            Tok::Punct(_) => return None,
        };
        if let (Some(name), Some((range, string))) = (label, literal) {
            if self.found.len() < MAX_DETECTED_POINTS {
                self.found.push(Literal {
                    name,
                    range,
                    string,
                });
            }
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(doc: &str) -> Option<Vec<String>> {
        parse(doc.as_bytes()).map(|l| l.into_iter().map(|l| l.name).collect())
    }

    #[test]
    fn literals_and_lookalikes() {
        assert_eq!(
            names(r#"query Q($v: [ID!]! = [1]) { a: user(id: 5, v: $v) @include(if: true) { ...F orders(s: "x", o: {k: 1}, e: OPEN) { id } } } fragment F on User { name }"#)
                .unwrap(),
            ["user.id", "orders.s", "orders.e"]
        );
        assert_eq!(names("{user(id:5){name}}").unwrap(), ["user.id"]);
        for bad in [
            "red shoes size(42)",
            "SELECT count(1) FROM t",
            "hello",
            "{ }",
            "{ user(id: 5 }",
            "{ a(b: \"x) }",
            "",
        ] {
            assert!(names(bad).is_none(), "{bad}");
        }
        let deep = format!("{}x{}", "{a".repeat(1000), "}".repeat(1000));
        assert!(names(&deep).is_none());
    }

    #[test]
    fn json_unescape_maps_offsets() {
        let (doc, map) = json_unescape_mapped(br#"a\"b\u00e9c"#).unwrap();
        assert_eq!(doc, "a\"béc".as_bytes());
        assert_eq!(map, vec![0, 1, 3, 4, 4, 10, 11]);
        assert!(json_unescape_mapped(br"\ud800").is_none());
        assert!(json_unescape_mapped(br"\q").is_none());
    }
}
