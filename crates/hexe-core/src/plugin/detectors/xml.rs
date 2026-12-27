//! SC7.c `xml`: `body.xml.text` points on element text (named by the
//! element), `body.xml.attr` points on attribute values (named
//! `<element>@<attr>`) and one empty `body.xml.prolog` point between the
//! XML declaration and the root element (the body start without one), on a
//! body declared `*/xml` or `*/*+xml` (plan §8). Read with `quick-xml`;
//! entities are never expanded (a value keeps its references as written).
//! A body that is not well-formed XML has no points.

use quick_xml::events::Event;
use quick_xml::Reader;

use crate::http::{HttpMessage, Span};
use crate::insertion::{Context, DiscoverOptions, Encoding};
use crate::plugin::scanner::{DetectedPoint, MAX_DETECTED_POINTS};

use super::{body_usable, leaf_round_trips, media_type, MAX_XML_BODY};

/// True for an XML media type (`application/xml`, `text/xml`,
/// `application/soap+xml`, `application/vnd.x+xml`).
pub(crate) fn is_xml_type(media: &str) -> bool {
    media.ends_with("/xml") || media.ends_with("+xml")
}

/// The XML points of `msg`.
pub(crate) fn detect(msg: &HttpMessage, _options: DiscoverOptions) -> Vec<DetectedPoint> {
    if !media_type(msg).is_some_and(|m| is_xml_type(&m)) || !body_usable(msg) {
        return Vec::new();
    }
    let body_at = msg.body_span().start;
    let body = msg.body();
    if body.len() > MAX_XML_BODY {
        return Vec::new();
    }
    walk(body).map_or_else(Vec::new, |found| {
        found
            .into_iter()
            .filter_map(|(range, context, name)| {
                let encoding = match context {
                    Context::BodyXmlProlog => Encoding::None,
                    _ => Encoding::Xml,
                };
                // A value that would not re-encode to its own bytes (a
                // stray `>`, a character reference) is left alone.
                if !leaf_round_trips(&encoding, body.get(range.clone())?) {
                    return None;
                }
                let span = Span::new(body_at + range.start, body_at + range.end);
                Some(DetectedPoint::new(span, context, name).with_encoding(encoding))
            })
            .collect()
    })
}

/// Longest point name (the element's, or the element's and the
/// attribute's) in bytes. A value with a longer one gets no point: the name
/// is never cut, and it is not copied to find that out.
const MAX_NAME: usize = 1024;

/// A point found in the body: body-relative range, context, name.
type Found = (std::ops::Range<usize>, Context, String);

/// Walks `body`; `None` unless it is one well-formed element tree.
fn walk(body: &[u8]) -> Option<Vec<Found>> {
    let mut reader = Reader::from_reader(body);
    let mut found: Vec<Found> = Vec::new();
    let mut open: Vec<std::ops::Range<usize>> = Vec::new();
    let mut prolog: Option<usize> = None;
    let mut doctype = false;
    let mut root_seen = false;
    let offset = |bytes: &[u8]| -> Option<usize> {
        let at = (bytes.as_ptr() as usize).checked_sub(body.as_ptr() as usize)?;
        (body.get(at..at + bytes.len())? == bytes).then_some(at)
    };
    let push = |found: &mut Vec<Found>, item: Found| {
        if found.len() < MAX_DETECTED_POINTS {
            found.push(item);
        }
    };
    loop {
        let before = usize::try_from(reader.buffer_position()).ok()?;
        let event = reader.read_event().ok()?;
        match event {
            Event::Decl(_) => {
                prolog.get_or_insert(usize::try_from(reader.buffer_position()).ok()?);
            }
            Event::DocType(_) => doctype = true,
            Event::Start(_) | Event::Empty(_) => {
                let (e, start) = match event {
                    Event::Start(e) => (e, true),
                    Event::Empty(e) => (e, false),
                    _ => return None,
                };
                if open.is_empty() && root_seen {
                    return None; // a second root element
                }
                if !root_seen {
                    root_seen = true;
                    let at = *prolog.get_or_insert(before);
                    if !doctype {
                        push(
                            &mut found,
                            (at..at, Context::BodyXmlProlog, "prolog".to_owned()),
                        );
                    }
                }
                let raw: &[u8] = &e;
                let at = offset(raw)?;
                let name_len = e.name().as_ref().len();
                let element = at..at + name_len;
                for (attr, value) in attributes(raw, name_len) {
                    // Checked before the name is built: a long element name
                    // times many attributes is quadratic.
                    if found.len() >= MAX_DETECTED_POINTS {
                        break;
                    }
                    if name_len.saturating_add(attr.len()) >= MAX_NAME {
                        continue;
                    }
                    let name = format!(
                        "{}@{}",
                        String::from_utf8_lossy(body.get(element.clone()).unwrap_or_default()),
                        String::from_utf8_lossy(raw.get(attr).unwrap_or_default())
                    );
                    let range = at + value.start..at + value.end;
                    push(&mut found, (range, Context::BodyXmlAttr, name));
                }
                if start {
                    open.push(element);
                }
            }
            Event::End(_) => {
                open.pop()?;
            }
            Event::Text(t) => {
                let raw: &[u8] = &t;
                if raw.iter().all(u8::is_ascii_whitespace) {
                    continue;
                }
                let element = open.last()?.clone();
                if found.len() >= MAX_DETECTED_POINTS || element.len() > MAX_NAME {
                    continue;
                }
                let at = offset(raw)?;
                let name = String::from_utf8_lossy(body.get(element).unwrap_or_default());
                push(
                    &mut found,
                    (at..at + raw.len(), Context::BodyXmlText, name.into_owned()),
                );
            }
            Event::Eof => break,
            _ => {}
        }
    }
    (root_seen && open.is_empty()).then_some(found)
}

/// The attributes of a start tag's content `raw` (name and attributes,
/// no `<`, `>` or `/`) after the element name: `(name range, value range)`
/// relative to `raw`, quotes excluded. Namespace declarations are skipped;
/// a malformed attribute ends the list.
fn attributes(
    raw: &[u8],
    name_len: usize,
) -> Vec<(std::ops::Range<usize>, std::ops::Range<usize>)> {
    let mut out = Vec::new();
    let mut i = name_len;
    let ws = |i: &mut usize| {
        while raw.get(*i).is_some_and(u8::is_ascii_whitespace) {
            *i += 1;
        }
    };
    loop {
        ws(&mut i);
        let name_start = i;
        while raw
            .get(i)
            .is_some_and(|&b| !b.is_ascii_whitespace() && b != b'=')
        {
            i += 1;
        }
        if i == name_start {
            break;
        }
        let name = name_start..i;
        ws(&mut i);
        if raw.get(i) != Some(&b'=') {
            break;
        }
        i += 1;
        ws(&mut i);
        let Some(&quote) = raw.get(i).filter(|&&q| q == b'"' || q == b'\'') else {
            break;
        };
        let value_start = i + 1;
        let Some(len) = raw
            .get(value_start..)
            .and_then(|r| r.iter().position(|&b| b == quote))
        else {
            break;
        };
        let value = value_start..value_start + len;
        i = value.end + 1;
        let n = raw.get(name.clone()).unwrap_or_default();
        if n != b"xmlns" && !n.starts_with(b"xmlns:") {
            out.push((name, value));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attributes_are_spanned_and_namespaces_skipped() {
        let raw = br#"order id="7" xmlns:a="u" b = 'x y'"#;
        let a = attributes(raw, 5);
        let got: Vec<(&[u8], &[u8])> = a
            .iter()
            .map(|(n, v)| (&raw[n.clone()], &raw[v.clone()]))
            .collect();
        assert_eq!(got, vec![(&b"id"[..], &b"7"[..]), (&b"b"[..], &b"x y"[..])]);
    }

    #[test]
    fn walk_refuses_malformed_documents() {
        assert!(walk(b"<a><b></a>").is_none());
        assert!(walk(b"<a>").is_none());
        assert!(walk(b"<a/><b/>").is_none());
        assert!(walk(b"text").is_none());
        let w = walk(b"<?xml version=\"1.0\"?><a x=\"1\">t</a>").unwrap();
        assert_eq!(w.len(), 3);
    }
}
