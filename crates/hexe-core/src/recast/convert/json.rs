//! JSON reading and writing for the flat field model: one object whose
//! members are scalars or arrays of scalars.
//!
//! The reader is our own small strict parser (RFC 8259) rather than
//! `serde_json`, so that a number keeps its literal text (`1.0e3` stays
//! `1.0e3`), duplicate keys stay separate fields in order, and the parse
//! never recurses: a nested object or array is refused where it starts.

use std::collections::HashMap;

use super::{shown, ConvertError, ConvertNote, Field, Notes};

fn malformed(reason: &'static str) -> ConvertError {
    ConvertError::Malformed {
        format: "JSON",
        reason,
    }
}

/// A cursor over the body.
struct Parser<'a> {
    b: &'a [u8],
    i: usize,
    /// Bytes of array names copied so far, one copy per element.
    copied: usize,
}

/// Most bytes the repeated names of array elements may take together.
const MAX_REPEATED_NAMES: usize = 8 * 1024 * 1024;

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.i += 1;
        }
    }

    fn eat(&mut self, byte: u8) -> bool {
        if self.peek() == Some(byte) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, byte: u8, reason: &'static str) -> Result<(), ConvertError> {
        if self.eat(byte) {
            Ok(())
        } else {
            Err(malformed(reason))
        }
    }

    /// A string after its opening quote, unescaped.
    fn string(&mut self) -> Result<Vec<u8>, ConvertError> {
        let mut out = Vec::new();
        loop {
            let b = self.peek().ok_or_else(|| malformed("unclosed string"))?;
            self.i += 1;
            match b {
                b'"' => return Ok(out),
                b'\\' => self.escape(&mut out)?,
                0x00..=0x1f => return Err(malformed("control character in a string")),
                _ => out.push(b),
            }
        }
    }

    fn escape(&mut self, out: &mut Vec<u8>) -> Result<(), ConvertError> {
        let e = self.peek().ok_or_else(|| malformed("unclosed string"))?;
        self.i += 1;
        let simple = match e {
            b'"' => b'"',
            b'\\' => b'\\',
            b'/' => b'/',
            b'b' => 0x08,
            b'f' => 0x0c,
            b'n' => b'\n',
            b'r' => b'\r',
            b't' => b'\t',
            b'u' => {
                let hi = self.hex4()?;
                let code = if (0xD800..0xDC00).contains(&hi) {
                    if !(self.eat(b'\\') && self.eat(b'u')) {
                        return Err(malformed("lone surrogate escape"));
                    }
                    let lo = self.hex4()?;
                    if !(0xDC00..0xE000).contains(&lo) {
                        return Err(malformed("lone surrogate escape"));
                    }
                    0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)
                } else {
                    hi
                };
                let c = char::from_u32(code).ok_or_else(|| malformed("lone surrogate escape"))?;
                let mut buf = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                return Ok(());
            }
            _ => return Err(malformed("unknown escape")),
        };
        out.push(simple);
        Ok(())
    }

    fn hex4(&mut self) -> Result<u32, ConvertError> {
        let digits = self
            .b
            .get(self.i..self.i + 4)
            .ok_or_else(|| malformed("short \\u escape"))?;
        let mut v = 0u32;
        for d in digits {
            let n = char::from(*d)
                .to_digit(16)
                .ok_or_else(|| malformed("bad \\u escape"))?;
            v = v << 4 | n;
        }
        self.i += 4;
        Ok(v)
    }

    /// A number's literal text (RFC 8259 grammar).
    fn number(&mut self) -> Result<Vec<u8>, ConvertError> {
        let start = self.i;
        self.eat(b'-');
        match self.peek() {
            Some(b'0') => self.i += 1,
            Some(b'1'..=b'9') => self.digits(),
            _ => return Err(malformed("bad number")),
        }
        if self.eat(b'.') {
            if !self.peek().is_some_and(|b| b.is_ascii_digit()) {
                return Err(malformed("bad number"));
            }
            self.digits();
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.i += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if !self.peek().is_some_and(|b| b.is_ascii_digit()) {
                return Err(malformed("bad number"));
            }
            self.digits();
        }
        Ok(self.b.get(start..self.i).unwrap_or_default().to_vec())
    }

    fn digits(&mut self) {
        while self.peek().is_some_and(|b| b.is_ascii_digit()) {
            self.i += 1;
        }
    }

    fn literal(&mut self, word: &'static [u8]) -> Result<(), ConvertError> {
        if self.b.get(self.i..self.i + word.len()) == Some(word) {
            self.i += word.len();
            Ok(())
        } else {
            Err(malformed("unknown literal"))
        }
    }

    /// A scalar value as field text. `Ok(None)` when the value starts an
    /// object or array (the caller decides).
    fn scalar(&mut self, notes: &mut Notes) -> Result<Option<Vec<u8>>, ConvertError> {
        let flat = |notes: &mut Notes, v: Vec<u8>| {
            notes.add(ConvertNote::TypesFlattened);
            Ok(Some(v))
        };
        match self.peek() {
            Some(b'"') => {
                self.i += 1;
                self.string().map(Some)
            }
            Some(b'-' | b'0'..=b'9') => {
                let n = self.number()?;
                flat(notes, n)
            }
            Some(b't') => {
                self.literal(b"true")?;
                flat(notes, b"true".to_vec())
            }
            Some(b'f') => {
                self.literal(b"false")?;
                flat(notes, b"false".to_vec())
            }
            Some(b'n') => {
                self.literal(b"null")?;
                flat(notes, Vec::new())
            }
            Some(b'{' | b'[') => Ok(None),
            Some(_) => Err(malformed("unexpected character")),
            None => Err(malformed("unexpected end")),
        }
    }
}

/// The fields of a JSON body: one object, each member a scalar (a field) or
/// an array of scalars (a field per element, same name). Numbers keep their
/// literal text, `true`/`false` their word, `null` becomes empty
/// ([`ConvertNote::TypesFlattened`]).
pub(super) fn parse(body: &[u8], notes: &mut Notes) -> Result<Vec<Field>, ConvertError> {
    if std::str::from_utf8(body).is_err() {
        return Err(ConvertError::NotUtf8("the JSON body".into()));
    }
    let mut p = Parser {
        b: body,
        i: 0,
        copied: 0,
    };
    p.skip_ws();
    if !p.eat(b'{') {
        return Err(malformed("not an object"));
    }
    let mut fields = Vec::new();
    p.skip_ws();
    if !p.eat(b'}') {
        loop {
            p.skip_ws();
            p.expect(b'"', "expected a member name")?;
            let name = p.string()?;
            p.skip_ws();
            p.expect(b':', "expected ':'")?;
            p.skip_ws();
            if let Some(value) = p.scalar(notes)? {
                fields.push(Field::text(name, value));
            } else if p.eat(b'[') {
                array(&mut p, name, &mut fields, notes)?;
            } else {
                return Err(ConvertError::Nested(shown(&name)));
            }
            p.skip_ws();
            if p.eat(b'}') {
                break;
            }
            p.expect(b',', "expected ',' or '}'")?;
        }
    }
    p.skip_ws();
    if p.peek().is_some() {
        return Err(malformed("data after the object"));
    }
    Ok(fields)
}

/// The elements of an array (after `[`) as fields named `name`.
fn array(
    p: &mut Parser<'_>,
    name: Vec<u8>,
    fields: &mut Vec<Field>,
    notes: &mut Notes,
) -> Result<(), ConvertError> {
    p.skip_ws();
    if p.eat(b']') {
        return Err(ConvertError::EmptyArray(shown(&name)));
    }
    loop {
        p.skip_ws();
        let value = p
            .scalar(notes)?
            .ok_or_else(|| ConvertError::Nested(shown(&name)))?;
        p.copied = p.copied.saturating_add(name.len());
        if p.copied > MAX_REPEATED_NAMES {
            return Err(malformed("its arrays repeat a long name too often"));
        }
        fields.push(Field::text(name.clone(), value));
        p.skip_ws();
        if p.eat(b']') {
            return Ok(());
        }
        p.expect(b',', "expected ',' or ']'")?;
    }
}

/// `s` as the inside of a JSON string: `"` and `\` escaped, control
/// characters as `\n`-style or `\u00XX` escapes, everything else as it is.
pub(super) fn escape_into(s: &str, out: &mut Vec<u8>) {
    for c in s.chars() {
        match c {
            '"' => out.extend_from_slice(b"\\\""),
            '\\' => out.extend_from_slice(b"\\\\"),
            '\n' => out.extend_from_slice(b"\\n"),
            '\r' => out.extend_from_slice(b"\\r"),
            '\t' => out.extend_from_slice(b"\\t"),
            '\u{8}' => out.extend_from_slice(b"\\b"),
            '\u{c}' => out.extend_from_slice(b"\\f"),
            c if u32::from(c) < 0x20 => {
                out.extend_from_slice(format!("\\u{:04x}", u32::from(c)).as_bytes());
            }
            c => {
                let mut buf = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            }
        }
    }
}

fn utf8<'a>(bytes: &'a [u8], name: &[u8]) -> Result<&'a str, ConvertError> {
    std::str::from_utf8(bytes).map_err(|_| ConvertError::NotUtf8(shown(name)))
}

/// `fields` as one JSON object of strings; fields sharing a name become one
/// array in their order ([`ConvertNote::DuplicatesGrouped`]). Names and
/// values must be UTF-8; a file is refused.
pub(super) fn write(fields: &[Field], notes: &mut Notes) -> Result<Vec<u8>, ConvertError> {
    let mut order: Vec<(&str, Vec<&str>)> = Vec::new();
    let mut index: HashMap<&[u8], usize> = HashMap::new();
    for f in fields {
        if f.file.is_some() {
            return Err(ConvertError::FilePart(shown(&f.name)));
        }
        let name = utf8(&f.name, &f.name)?;
        let value = utf8(&f.value, &f.name)?;
        match index.get(f.name.as_slice()) {
            Some(&at) => {
                notes.add(ConvertNote::DuplicatesGrouped);
                if let Some((_, values)) = order.get_mut(at) {
                    values.push(value);
                }
            }
            None => {
                index.insert(&f.name, order.len());
                order.push((name, vec![value]));
            }
        }
    }
    let mut out = Vec::new();
    out.push(b'{');
    for (i, (name, values)) in order.iter().enumerate() {
        if i > 0 {
            out.push(b',');
        }
        out.push(b'"');
        escape_into(name, &mut out);
        out.extend_from_slice(b"\":");
        let many = values.len() > 1;
        if many {
            out.push(b'[');
        }
        for (j, v) in values.iter().enumerate() {
            if j > 0 {
                out.push(b',');
            }
            out.push(b'"');
            escape_into(v, &mut out);
            out.push(b'"');
        }
        if many {
            out.push(b']');
        }
    }
    out.push(b'}');
    Ok(out)
}
