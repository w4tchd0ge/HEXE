//! XML reading and writing for the flat field model: one root element
//! whose children are leaf elements holding text.
//!
//! Read with `quick-xml`, which never expands a DOCTYPE entity or loads
//! anything; a DOCTYPE, comments, processing instructions, attributes,
//! mixed content and nested elements are refused (the other formats cannot
//! hold them). Line breaks in text are normalised as an XML processor does
//! (XML 1.0 §2.11: CRLF and a lone CR become LF) before references are
//! resolved, so `&#13;` still yields a CR.

use quick_xml::events::Event;
use quick_xml::Reader;

use super::{shown, ConvertError, Field};

fn malformed(reason: &'static str) -> ConvertError {
    ConvertError::Malformed {
        format: "XML",
        reason,
    }
}

/// `raw` with CRLF and lone CR as LF.
fn normalise_line_ends(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while let Some(&b) = raw.get(i) {
        if b == b'\r' {
            out.push(b'\n');
            if raw.get(i + 1) == Some(&b'\n') {
                i += 1;
            }
        } else {
            out.push(b);
        }
        i += 1;
    }
    out
}

/// Escaped character data, line-normalised and unescaped.
fn text_of(raw: &[u8]) -> Result<Vec<u8>, ConvertError> {
    let raw = normalise_line_ends(raw);
    let s = std::str::from_utf8(&raw).map_err(|_| ConvertError::NotUtf8("the XML body".into()))?;
    quick_xml::escape::unescape(s)
        .map(|c| c.into_owned().into_bytes())
        .map_err(|_| malformed("unknown or bad reference"))
}

fn is_blank(raw: &[u8]) -> bool {
    raw.iter()
        .all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
}

/// Where the reader is in the document.
enum At {
    /// Before the root element.
    Prolog,
    /// Inside the root, between children.
    Root,
    /// Inside a child: its name and text so far.
    Child(Vec<u8>, Vec<u8>),
    /// After the root element.
    Done,
}

/// The fields of an XML body: one per child element of the root, named by
/// the element, its text as the value (an empty element is an empty value).
/// The root's own name is not a field and is not kept.
pub(super) fn parse(body: &[u8]) -> Result<Vec<Field>, ConvertError> {
    if std::str::from_utf8(body).is_err() {
        return Err(ConvertError::NotUtf8("the XML body".into()));
    }
    let mut reader = Reader::from_reader(body);
    let mut fields = Vec::new();
    let mut at = At::Prolog;
    loop {
        let event = reader
            .read_event()
            .map_err(|_| malformed("not well-formed"))?;
        at = match (at, event) {
            (At::Done, Event::Eof) => return Ok(fields),
            (_, Event::Eof) => return Err(malformed("unexpected end")),
            (_, Event::DocType(_)) => return Err(ConvertError::XmlStructure("a DOCTYPE")),
            (_, Event::Comment(_)) => return Err(ConvertError::XmlStructure("comments")),
            (_, Event::PI(_)) => return Err(ConvertError::XmlStructure("processing instructions")),
            (At::Prolog, Event::Decl(d)) => {
                let utf8 = match d.encoding() {
                    None => true,
                    Some(Ok(enc)) => {
                        enc.eq_ignore_ascii_case(b"utf-8") || enc.eq_ignore_ascii_case(b"utf8")
                    }
                    Some(Err(_)) => return Err(malformed("bad declaration")),
                };
                if !utf8 {
                    return Err(ConvertError::Charset("declared in the XML".into()));
                }
                At::Prolog
            }
            (_, Event::Decl(_)) => return Err(malformed("misplaced declaration")),
            (a @ (At::Prolog | At::Root | At::Done), Event::Text(t)) => {
                if !is_blank(&t) {
                    return Err(ConvertError::XmlStructure("mixed content"));
                }
                a
            }
            (At::Prolog | At::Root | At::Done, Event::CData(_)) => {
                return Err(ConvertError::XmlStructure("mixed content"))
            }
            (At::Prolog, Event::Start(e)) => {
                if !is_blank(e.attributes_raw()) {
                    return Err(ConvertError::XmlStructure("attributes"));
                }
                At::Root
            }
            (At::Prolog, Event::Empty(e)) => {
                if !is_blank(e.attributes_raw()) {
                    return Err(ConvertError::XmlStructure("attributes"));
                }
                At::Done
            }
            (At::Root, Event::Start(e)) => {
                if !is_blank(e.attributes_raw()) {
                    return Err(ConvertError::XmlStructure("attributes"));
                }
                At::Child(e.name().as_ref().to_vec(), Vec::new())
            }
            (At::Root, Event::Empty(e)) => {
                if !is_blank(e.attributes_raw()) {
                    return Err(ConvertError::XmlStructure("attributes"));
                }
                fields.push(Field::text(e.name().as_ref(), Vec::new()));
                At::Root
            }
            (At::Root, Event::End(_)) => At::Done,
            (At::Child(name, mut value), Event::Text(t)) => {
                value.extend_from_slice(&text_of(&t)?);
                At::Child(name, value)
            }
            (At::Child(name, mut value), Event::CData(c)) => {
                value.extend_from_slice(&normalise_line_ends(&c));
                At::Child(name, value)
            }
            (At::Child(name, value), Event::End(_)) => {
                fields.push(Field::text(name, value));
                At::Root
            }
            (At::Child(name, _), Event::Start(_) | Event::Empty(_)) => {
                return Err(ConvertError::Nested(shown(&name)))
            }
            (At::Done, Event::Start(_) | Event::Empty(_)) => {
                return Err(malformed("more than one root element"))
            }
            (_, Event::End(_)) => return Err(malformed("unexpected end tag")),
        };
    }
}

/// XML 1.0 (fifth edition) `NameStartChar`, without `:`.
fn name_start(c: char) -> bool {
    matches!(c,
        'A'..='Z' | '_' | 'a'..='z'
        | '\u{C0}'..='\u{D6}' | '\u{D8}'..='\u{F6}' | '\u{F8}'..='\u{2FF}'
        | '\u{370}'..='\u{37D}' | '\u{37F}'..='\u{1FFF}' | '\u{200C}'..='\u{200D}'
        | '\u{2070}'..='\u{218F}' | '\u{2C00}'..='\u{2FEF}' | '\u{3001}'..='\u{D7FF}'
        | '\u{F900}'..='\u{FDCF}' | '\u{FDF0}'..='\u{FFFD}' | '\u{10000}'..='\u{EFFFF}')
}

/// XML 1.0 `NameChar`, without `:`.
fn name_char(c: char) -> bool {
    name_start(c)
        || matches!(c, '-' | '.' | '0'..='9' | '\u{B7}' | '\u{300}'..='\u{36F}' | '\u{203F}'..='\u{2040}')
}

/// True if `name` is an element name [`write`] accepts: an XML 1.0 `Name`
/// without `:` (a prefix would need a namespace declaration), not starting
/// with `xml` in any case (reserved).
pub(super) fn element_name_ok(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(name_start)
        && chars.all(name_char)
        && !name.get(..3).is_some_and(|p| p.eq_ignore_ascii_case("xml"))
}

/// Appends `value` as element text: `&`, `<`, `>` escaped, CR as `&#13;`
/// (a raw one would be normalised away); other control characters and
/// U+FFFE/U+FFFF have no place in XML 1.0 and are refused.
fn escape_into(value: &str, name: &[u8], out: &mut Vec<u8>) -> Result<(), ConvertError> {
    for c in value.chars() {
        match c {
            '&' => out.extend_from_slice(b"&amp;"),
            '<' => out.extend_from_slice(b"&lt;"),
            '>' => out.extend_from_slice(b"&gt;"),
            '\r' => out.extend_from_slice(b"&#13;"),
            '\t' | '\n' => out.push(c as u8),
            c if u32::from(c) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' => {
                return Err(ConvertError::NotXmlText(shown(name)));
            }
            c => {
                let mut buf = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            }
        }
    }
    Ok(())
}

/// `fields` as `<?xml version="1.0" encoding="UTF-8"?><root>…</root>`, one
/// element per field (an empty value as `<name/>`). Names must be
/// [`element_name_ok`], values UTF-8 XML text; a file is refused.
pub(super) fn write(fields: &[Field], root: &[u8]) -> Result<Vec<u8>, ConvertError> {
    let root = std::str::from_utf8(root)
        .ok()
        .filter(|r| element_name_ok(r))
        .ok_or_else(|| ConvertError::NotAnXmlName(shown(root)))?;
    let mut out = b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>".to_vec();
    if fields.is_empty() {
        out.extend_from_slice(format!("<{root}/>").as_bytes());
        return Ok(out);
    }
    out.extend_from_slice(format!("<{root}>").as_bytes());
    for f in fields {
        if f.file.is_some() {
            return Err(ConvertError::FilePart(shown(&f.name)));
        }
        let name = std::str::from_utf8(&f.name)
            .ok()
            .filter(|n| element_name_ok(n))
            .ok_or_else(|| ConvertError::NotAnXmlName(shown(&f.name)))?;
        let value =
            std::str::from_utf8(&f.value).map_err(|_| ConvertError::NotUtf8(shown(&f.name)))?;
        if value.is_empty() {
            out.extend_from_slice(format!("<{name}/>").as_bytes());
            continue;
        }
        out.extend_from_slice(format!("<{name}>").as_bytes());
        escape_into(value, &f.name, &mut out)?;
        out.extend_from_slice(format!("</{name}>").as_bytes());
    }
    out.extend_from_slice(format!("</{root}>").as_bytes());
    Ok(out)
}
