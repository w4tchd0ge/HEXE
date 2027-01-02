//! Fields of the URL and the body that may tell who is asking. HEXE never
//! removes them (they may be what is tested); it names them, so the user
//! knows they stayed, and hides their values in the preview.

use super::apply::{made_up, sure_value, Item, Place};
use crate::apprentice::observer::secret_name;
use crate::http::{HttpMessage, Param, Span};

/// Most bytes of a JSON, XML or unknown body that are searched.
const LOOK: usize = 256 * 1024;
/// A longer value of a harmless name is an upload.
const LONG: usize = 8 * 1024;

type Found = (Item, Span);

struct Scan<'a> {
    request: &'a HttpMessage,
    out: Vec<Found>,
}

/// Every such field, with the place of its value (empty: nothing to hide).
pub(super) fn fields(request: &HttpMessage) -> Vec<Found> {
    let mut s = Scan {
        request,
        out: Vec::new(),
    };
    if let Some(target) = request.request_line().and_then(|l| l.target) {
        s.url(target);
    }
    s.body();
    s.out
}

/// The same for a URL that stands in a header.
pub(super) fn url_fields(request: &HttpMessage, url: Span) -> Vec<Found> {
    let mut s = Scan {
        request,
        out: Vec::new(),
    };
    s.url(url);
    s.out
}

impl Scan<'_> {
    fn text(&self, span: Span) -> String {
        self.request.span_text(span).into_owned()
    }

    fn unnamed(&mut self, place: Place, span: Span) {
        self.out.push((Item::unnamed(place, span.len()), span));
    }

    /// Notes `name` when it, or `value`, looks like a credential.
    fn field(&mut self, place: Place, name: &str, value: Span) {
        let bytes = self.request.span_bytes(value);
        let short = bytes.len() <= LONG;
        if secret_name(name) || (short && made_up(&String::from_utf8_lossy(bytes))) {
            self.out.push((Item::named(place, name, bytes), value));
        }
    }

    fn params(&mut self, place: Place, params: &[Param]) {
        for p in params {
            let name = self.text(p.name);
            let value = p.value.filter(|v| {
                Item::named(place, &name, self.request.span_bytes(*v))
                    .name
                    .is_some()
            });
            match value {
                Some(v) => self.field(place, &name, v),
                // Only a value, or not told from one.
                None => self.unnamed(place, p.span),
            }
        }
    }

    /// The parts of the URL, absolute or not, at `url`.
    fn url(&mut self, url: Span) {
        let bytes = self.request.span_bytes(url);
        let find = |from: usize, stop: &[u8]| {
            let rest = bytes.get(from..).unwrap_or_default();
            let n = rest.iter().position(|b| stop.contains(b));
            n.map_or(bytes.len(), |n| from + n)
        };
        let part = |from: usize, to: usize| Span::new(url.start + from, url.start + to.max(from));
        let mut path = 0;
        let scheme = bytes.windows(3).position(|w| w == b"://");
        // One in the query is a value, not this URL's.
        if let Some(n) = scheme.filter(|n| *n < find(0, b"/?#")) {
            path = find(n + 3, b"/?#");
            let authority = bytes.get(n + 3..path).unwrap_or_default();
            if let Some(len) = authority.iter().rposition(|b| *b == b'@') {
                let item = Item {
                    place: Place::Url,
                    name: Some("user:password@".to_owned()),
                    len,
                };
                self.out.push((item, part(n + 3, n + 3 + len)));
            }
        }
        let query = find(path, b"?#");
        let fragment = find(query, b"#");
        let mut at = url.start + path;
        let segments = bytes.get(path..query).unwrap_or_default();
        for segment in segments.split(|b| *b == b'/') {
            let mut part_at = at;
            for (i, part) in segment.split(|b| *b == b';').enumerate() {
                let span = Span::new(part_at, part_at + part.len());
                part_at = span.end + 1;
                let text = self.text(span);
                match text.split_once('=') {
                    // An id in a path is what access control is tested on.
                    _ if i == 0 => {
                        if sure_value(&text) {
                            self.unnamed(Place::Url, span);
                        }
                    }
                    Some((name, _)) => {
                        let eq = part.iter().position(|b| *b == b'=').unwrap_or(0);
                        self.field(Place::Url, name, Span::new(span.start + eq + 1, span.end));
                    }
                    None if !part.is_empty() => self.unnamed(Place::Url, span),
                    None => {}
                }
            }
            at += segment.len() + 1;
        }
        let mut from = query + 1;
        while from < fragment {
            let to = find(from, b"&#").min(fragment);
            let eq = find(from, b"=").min(to);
            if to > from {
                let value = (eq < to).then(|| part(eq + 1, to));
                self.params(
                    Place::Url,
                    &[Param {
                        span: part(from, to),
                        name: part(from, eq),
                        eq: value.map(|_| part(eq, eq + 1)),
                        value,
                    }],
                );
            }
            from = to + 1;
        }
        if fragment + 1 < bytes.len() {
            self.unnamed(Place::Url, part(fragment + 1, bytes.len()));
        }
    }

    fn body(&mut self) {
        let request = self.request;
        let body = request.body_span();
        let bytes = request.body();
        if bytes.is_empty() {
            return;
        }
        let whole = |what: &str| Item {
            place: Place::Body,
            name: Some(what.to_owned()),
            len: bytes.len(),
        };
        if request.header("content-encoding").is_some() {
            let item = whole("compressed, not searched");
            self.out.push((item, Span::new(body.start, body.start)));
            return;
        }
        let first = bytes.iter().find(|b| !b.is_ascii_whitespace());
        let end = body.start + bytes.len().min(LOOK);
        match first {
            Some(b'{' | b'[' | b'"') => self.json(body.start, end),
            Some(b'<') => self.xml(body.start, end),
            _ if !request.body_params().is_empty() => {
                self.params(Place::Body, request.body_params());
                return;
            }
            _ => {
                let looked = Span::new(body.start, end);
                if made_up(&self.text(looked)) {
                    self.unnamed(Place::Body, looked);
                }
            }
        }
        if end < body.end {
            let item = whole("past the first 256 KiB, not searched");
            self.out.push((item, Span::new(end, end)));
        }
    }

    /// JSON by its tokens, without a parser: a broken body counts too. A
    /// value belongs to the last key before it, so the items of
    /// `"tokens": [..]` do as well.
    fn json(&mut self, start: usize, end: usize) {
        let raw = self.request.as_bytes().get(..end).unwrap_or_default();
        let get = |i: usize| raw.get(i).copied();
        let mut key = String::new();
        let mut i = start;
        while let Some(b) = get(i) {
            let from = i;
            if b == b'"' {
                i += 1;
                while let Some(c) = get(i).filter(|c| *c != b'"') {
                    i += if c == b'\\' { 2 } else { 1 };
                }
                let text = Span::new(from + 1, i.min(end));
                i += 1;
                let mut next = i;
                while get(next).is_some_and(|c| c.is_ascii_whitespace()) {
                    next += 1;
                }
                if get(next) == Some(b':') {
                    key = self.text(text);
                } else if self.holds_json(text) {
                    let bytes = self.request.span_bytes(text);
                    let item = Item::named(Place::Body, &key, bytes);
                    self.out.push((item, text));
                } else {
                    self.field(Place::Body, &key, text);
                }
            } else if b.is_ascii_alphanumeric() || b == b'-' {
                while get(i).is_some_and(|c| c.is_ascii_alphanumeric() || b"+-._".contains(&c)) {
                    i += 1;
                }
                self.field(Place::Body, &key, Span::new(from, i));
            } else {
                i += 1;
            }
        }
    }

    /// JSON inside a JSON string that names a credential.
    fn holds_json(&self, text: Span) -> bool {
        let text = self.text(text);
        let mut inner = text.split("\\\"").skip(1);
        inner.any(|w| w.len() <= 64 && secret_name(w))
    }

    /// Elements and attributes of XML, by their local names.
    fn xml(&mut self, start: usize, end: usize) {
        let raw = self.request.as_bytes().get(..end).unwrap_or_default();
        let find = |from: usize, b: u8| {
            let rest = raw.get(from..).unwrap_or_default();
            rest.iter()
                .position(|x| *x == b)
                .map_or(end, |n| (from + n).min(end))
        };
        let local = |s: &str| s.rsplit(':').next().unwrap_or_default().to_owned();
        let mut name = String::new();
        let mut at = start;
        while at < end {
            let open = find(at, b'<');
            let text = Span::new(at, open);
            if !self.request.span_bytes(text).trim_ascii().is_empty() {
                self.field(Place::Body, &name, text);
            }
            if open >= end {
                return;
            }
            let close = find(open, b'>');
            let tag = Span::new(open + 1, close.max(open + 1).min(end));
            at = close + 1;
            if self.request.span_bytes(tag).starts_with(b"![CDATA[") {
                self.field(Place::Body, &name, tag);
                continue;
            }
            let words = self.text(tag);
            let first = words.split(|c: char| c.is_whitespace() || c == '/').next();
            name = local(first.unwrap_or_default());
            // `a="b"`: the name is the word before the quote.
            let mut i = tag.start;
            let mut from = i;
            while i < tag.end {
                match raw.get(i) {
                    Some(q @ (b'"' | b'\'')) => {
                        let stop = find(i + 1, *q).min(tag.end);
                        let before = self.text(Span::new(from, i));
                        let before = before.trim_end().trim_end_matches('=').trim_end();
                        let attr = before.rsplit(char::is_whitespace).next();
                        let attr = local(attr.unwrap_or_default());
                        self.field(Place::Body, &attr, Span::new(i + 1, stop.max(i + 1)));
                        i = stop + 1;
                        from = i;
                    }
                    _ => i += 1,
                }
            }
        }
    }
}
