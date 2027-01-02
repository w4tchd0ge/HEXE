//! Turning a request into the same request sent as somebody else.
//!
//! The edit is made on the raw bytes: only the named header lines and
//! cookie pairs change, every other byte (order, spacing, casing, the body)
//! stays. The request's own session goes first, or the new identity would
//! be mixed with the old one. Each header and cookie is one of three:
//!
//! - **session**, by its name, by a value that is a credential whatever its
//!   name (a JWT, `Bearer …`), or because an identity of the origin names
//!   it: removed;
//! - **a plain header** no session travels in (`Accept`): left alone;
//! - **anything else**: left, and listed in [`Applied::kept`], because only
//!   the user can say whether it tells who is asking.
//!
//! Only a head that is plain HTTP is edited ([`super::head`]): what servers
//! read in different ways is refused, not guessed at.

use std::collections::{HashMap, HashSet};
use std::fmt;

use super::engine::ReplayError;
use super::fields::{fields, url_fields};
use super::head::{self, is_token};
use super::identity::{framing, Identity};
use crate::apprentice::observer::{percent_decode, secret_name, secretish};
use crate::creds::Secret;
use crate::http::{Header, HttpMessage, Span};
use crate::redact::secret_header_name;

/// Where a change is, or what was kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Place {
    /// A header.
    Header,
    /// A cookie of the `Cookie` header.
    Cookie,
    /// A parameter or a part of the URL.
    Url,
    /// A field of the body.
    Body,
}

/// What happened to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChangeKind {
    /// It was not in the request.
    Added,
    /// It has another value (or the same one, set again).
    Set,
    /// It is gone.
    Removed,
}

/// A header, cookie or field as it may be shown: its name if that is what
/// it is, never its value. `document.cookie = "<token>"` makes a cookie
/// that is only a value, and it is not taken for a name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Item {
    /// Where it stands.
    pub place: Place,
    /// Its name; `None`: it has none, or what stands there may be a value.
    pub name: Option<String>,
    /// Bytes of its value, or of all of it without a name.
    pub len: usize,
}

impl Item {
    pub(super) fn unnamed(place: Place, len: usize) -> Self {
        Self {
            place,
            name: None,
            len,
        }
    }

    /// `name` with the value `value`, unless `name` may be a value itself.
    pub(super) fn named(place: Place, name: &str, value: &[u8]) -> Self {
        let chars = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~[]:".contains(c);
        // `QWxhZGRpbg==` is no name with the value `=`.
        let alone = value.iter().all(|b| *b == b'=');
        let digit = name.contains(|c: char| c.is_ascii_digit());
        let upper = name.contains(|c: char| c.is_ascii_uppercase());
        let lower = name.contains(|c: char| c.is_ascii_lowercase());
        let mixed = name.len() >= 8 && (digit || (upper && lower)) && !secret_name(name);
        let is_name = !name.is_empty()
            && name.len() <= 64
            && name.chars().all(chars)
            && !holds_jwt(name)
            && (secret_name(name) || !random_name(name))
            && !(alone && (mixed || secretish(name) || !value.is_empty()));
        Self {
            place,
            name: is_name.then(|| name.to_owned()),
            len: value.len() + if is_name { 0 } else { name.len() },
        }
    }
}

/// A name that is one made-up word: a token in the place of a name. A hash
/// after a word is a name (`wordpress_logged_in_<md5>`).
fn random_name(name: &str) -> bool {
    let digits = name.bytes().filter(u8::is_ascii_digit).count();
    let word = name.bytes().all(|b| b.is_ascii_alphanumeric());
    let hex = name.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
    let low = name.to_ascii_lowercase();
    // Drupal's session is `SESS<md5>`, over TLS `SSESS<md5>`.
    let drupal = low.starts_with("sess") || low.starts_with("ssess");
    name.len() >= 16 && digits >= 4 && (word || hex) && !drupal
}

impl fmt::Display for Item {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (before, alone) = match self.place {
            Place::Header => ("", "header"),
            Place::Cookie => ("cookie ", "cookie"),
            Place::Url => ("URL ", "URL part"),
            Place::Body => ("body ", "body part"),
        };
        match &self.name {
            Some(n) => write!(f, "{before}{n}"),
            None => write!(f, "a {alone} without a name ({} B)", self.len),
        }
    }
}

/// One header or cookie an identity changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// What happened.
    pub kind: ChangeKind,
    /// To what.
    pub item: Item,
}

/// A request as an identity sends it.
#[derive(Debug, Clone)]
pub struct Applied {
    /// The bytes.
    pub request: HttpMessage,
    /// What differs from the request it was made from.
    pub changes: Vec<Change>,
    /// What stayed and may tell who is asking, each once.
    pub kept: Vec<Item>,
}

/// One header or cookie an identity could take from a request.
#[derive(Debug, Clone)]
pub struct Part {
    /// Header or cookie.
    pub place: Place,
    /// Its name.
    pub name: String,
    /// Its value.
    pub value: Secret,
    /// It looks like the request's session.
    pub session: bool,
}

/// How a header or cookie is treated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Plain,
    Unsure,
    Session,
}

/// A set of names. Every look-up is counted in tests, so that a scan that
/// grows with the square of the cookies shows on any machine.
#[derive(Default)]
struct Names(HashSet<String>);

impl Names {
    fn has(&self, name: &str) -> bool {
        #[cfg(test)]
        steps::add(1);
        self.0.contains(name)
    }

    /// Adds `name`; false if it was there.
    fn add(&mut self, name: impl Into<String>) -> bool {
        #[cfg(test)]
        steps::add(1);
        self.0.insert(name.into())
    }
}

/// Look-ups made on this thread.
#[cfg(test)]
pub(super) mod steps {
    use std::cell::Cell;

    thread_local!(static STEPS: Cell<usize> = const { Cell::new(0) });

    pub(in super::super) fn add(n: usize) {
        STEPS.with(|s| s.set(s.get() + n));
    }

    /// The count since the last call.
    pub(in super::super) fn take() -> usize {
        STEPS.with(Cell::take)
    }
}

/// The names the identities of the origin set or remove.
#[derive(Default)]
struct Known {
    headers: Names,
    cookies: Names,
}

impl Known {
    fn of<'a>(all: impl Iterator<Item = &'a Identity>) -> Self {
        let mut out = Self::default();
        for i in all {
            for n in i.headers.iter().map(|(n, _)| n).chain(&i.remove_headers) {
                out.headers.add(n.to_ascii_lowercase());
            }
            for n in i.cookies.iter().map(|(n, _)| n).chain(&i.remove_cookies) {
                out.cookies.add(n);
            }
        }
        out
    }

    fn header(&self, name: &str) -> bool {
        self.headers.has(&name.to_ascii_lowercase()) || secret_header(name)
    }

    fn cookie(&self, name: &str) -> bool {
        self.cookies.has(name) || secret_name(name)
    }
}

/// A header named like a credential. A few words read like one and are
/// not: `X-Country-Code`, `X-Author`, an idempotency key (one per request,
/// not per user).
fn secret_header(name: &str) -> bool {
    const HARMLESS: &[&str] = &["author", "authority", "authors", "code"];
    let low = name.to_ascii_lowercase();
    if low == "dpop" {
        return true;
    }
    if low.contains("idempotency") || low == "sec-websocket-key" {
        return false;
    }
    let words = name.split(['-', '_', '.']);
    let words: Vec<&str> = words
        .filter(|w| !HARMLESS.contains(&&*w.to_ascii_lowercase()))
        .collect();
    let rest = words.join("-");
    secret_header_name(&rest) || secret_name(&rest)
}

/// Headers every client sends, which carry no session: not worth a line.
fn plain_header(name: &str) -> bool {
    const PLAIN: &[&str] = &[
        "accept",
        "cache-control",
        "date",
        "dnt",
        "keep-alive",
        "max-forwards",
        "pragma",
        "priority",
        "proxy-connection",
        "range",
        "sec-gpc",
        "sec-websocket-extensions",
        "sec-websocket-key",
        "sec-websocket-version",
        "upgrade-insecure-requests",
        "user-agent",
        "via",
        "x-requested-with",
    ];
    const FAMILIES: &[&str] = &["accept-", "content-", "if-", "sec-fetch-", "sec-ch-"];
    let n = name.to_ascii_lowercase();
    framing(&n) || PLAIN.contains(&n.as_str()) || FAMILIES.iter().any(|f| n.starts_with(f))
}

/// `Referer` and `Origin` are plain unless their URL has a part that the
/// request's own URL would be listed for.
fn plain_url(request: &HttpMessage, h: &Header) -> bool {
    let name = request.span_bytes(h.name);
    (name.eq_ignore_ascii_case(b"referer") || name.eq_ignore_ascii_case(b"origin"))
        && url_fields(request, h.value).is_empty()
}

/// A JWT or other base64 JSON stands in `text`.
fn holds_jwt(text: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    text.split(|c| !word(c))
        .any(|w| w.len() >= 8 && w.starts_with("eyJ"))
}

/// `text` is a credential whatever its name: it holds a JWT, or it is an
/// authentication scheme with its parameters.
pub(super) fn sure_value(text: &str) -> bool {
    const SCHEMES: &[&str] = &[
        "apikey",
        "aws4-hmac-sha256",
        "basic",
        "digest",
        "dpop",
        "hawk",
        "negotiate",
        "ntlm",
        "token",
    ];
    let text = percent_decode(text);
    if holds_jwt(&text) {
        return true;
    }
    text.split(',').any(|piece| {
        let piece = piece.trim_matches([' ', '\t', '"', '\'']);
        let Some((scheme, rest)) = piece.split_once([' ', '\t']) else {
            return false;
        };
        let rest = rest.trim();
        let one = !rest.contains([' ', '\t']) || rest.contains('=');
        !rest.is_empty()
            && (scheme.eq_ignore_ascii_case("bearer")
                || (rest.len() >= 8 && one && SCHEMES.contains(&&*scheme.to_ascii_lowercase())))
    })
}

/// Any word of `text` looks made up: too long or too mixed to be a setting.
pub(super) fn made_up(text: &str) -> bool {
    sure_value(text)
        || percent_decode(text)
            .split(|c: char| c.is_whitespace() || ",;\"'()<>".contains(c))
            .any(|w| secretish(w) || w.rsplit_once(['=', ':']).is_some_and(|(_, v)| secretish(v)))
}

/// How the header `h` is treated; never asked about a `Cookie`.
fn header_class(request: &HttpMessage, h: &Header, known: &Known) -> Result<Class, ReplayError> {
    let name = request.span_text(h.name);
    let value = request.span_text(h.value);
    let session = known.header(&name) || holds_jwt(&name) || sure_value(&value);
    if session && framing(&name.to_ascii_lowercase()) {
        return Err(ReplayError::Malformed(format!(
            "a credential stands in its `{name}`"
        )));
    }
    Ok(if session {
        Class::Session
    } else if plain_header(&name) || plain_url(request, h) {
        Class::Plain
    } else {
        Class::Unsure
    })
}

/// The cookies a `;` piece holds for a server that also splits at commas.
fn cookie_pieces(text: &str) -> impl Iterator<Item = (Option<&str>, &str)> {
    let pieces = text.split(',').map(str::trim).filter(|p| !p.is_empty());
    pieces.map(|p| match p.split_once('=') {
        Some((n, v)) => (Some(n.trim()), v.trim()),
        None => (None, p),
    })
}

/// How the cookie at `pair` is treated.
fn cookie_class(request: &HttpMessage, pair: Span, known: &Known) -> Class {
    let text = request.span_text(pair);
    let whole = text.split_once('=').map_or(&*text, |(_, v)| v);
    let session = sure_value(&text)
        || secretish(whole)
        || cookie_pieces(&text).any(|(name, value)| match name {
            Some(n) => known.cookie(n) || secretish(value),
            None => known.cookie(value) || secretish(value),
        });
    if session {
        Class::Session
    } else {
        Class::Unsure
    }
}

/// What a request carries: one class per header and per cookie.
struct Classes {
    headers: Vec<Class>,
    cookies: Vec<Class>,
}

fn is_cookie(request: &HttpMessage, h: &Header) -> bool {
    request.span_bytes(h.name).eq_ignore_ascii_case(b"cookie")
}

fn classes(request: &HttpMessage, known: &Known) -> Result<Classes, ReplayError> {
    head::lines(request)?;
    let headers = request.headers().iter().map(|h| {
        if is_cookie(request, h) {
            // Its cookies are looked at one by one.
            Ok(Class::Plain)
        } else {
            header_class(request, h, known)
        }
    });
    let cookies = request.cookies().iter();
    Ok(Classes {
        headers: headers.collect::<Result<_, _>>()?,
        cookies: cookies
            .map(|c| cookie_class(request, c.pair.span, known))
            .collect(),
    })
}

fn header_item(request: &HttpMessage, h: &Header) -> Item {
    let name = request.span_text(h.name);
    Item::named(Place::Header, &name, request.span_bytes(h.value))
}

/// The cookies in one `;` piece.
fn cookie_items(text: &str) -> Vec<Item> {
    cookie_pieces(text)
        .map(|(name, value)| match name {
            Some(n) => {
                let mut item = Item::named(Place::Cookie, n, value.as_bytes());
                if item.name.is_none() {
                    // The `=` between them is part of the value then.
                    item.len += 1;
                }
                item
            }
            None => Item::unnamed(Place::Cookie, value.len()),
        })
        .collect()
}

/// The headers and cookies of `request` an identity could set, in their
/// order, each name once. `known` are the identities of the origin.
pub fn parts_of(request: &HttpMessage, known: &[Identity]) -> Vec<Part> {
    let known = Known::of(known.iter());
    let (mut headers, mut cookies) = (Names::default(), Names::default());
    let mut out = Vec::new();
    let mut add = |place: Place, name: &str, value: &str, session: bool| {
        // What may be a value would be shown as a name.
        if !is_token(name) || Item::named(place, name, value.as_bytes()).name.is_none() {
            return;
        }
        let new = match place {
            Place::Header => headers.add(name.to_ascii_lowercase()),
            _ => cookies.add(name),
        };
        if new {
            out.push(Part {
                place,
                name: name.to_owned(),
                value: Secret::new(value),
                session,
            });
        }
    };
    for h in request.headers() {
        let name = request.span_text(h.name);
        if is_cookie(request, h) || framing(&name.to_ascii_lowercase()) {
            continue;
        }
        // Bytes that are no text cannot be kept: not offered.
        if let Ok(value) = std::str::from_utf8(request.span_bytes(h.value)) {
            let session = matches!(header_class(request, h, &known), Ok(Class::Session));
            add(Place::Header, &name, value, session);
        }
    }
    for c in request.cookies() {
        let Ok(text) = std::str::from_utf8(request.span_bytes(c.pair.span)) else {
            continue;
        };
        let session = |n: &str, v: &str| known.cookie(n) || secretish(v) || sure_value(v);
        // Several cookies only when each piece is one; else the comma is
        // part of the value.
        if cookie_pieces(text).all(|(n, _)| n.is_some()) {
            for (name, value) in cookie_pieces(text) {
                let name = name.unwrap_or_default();
                add(Place::Cookie, name, value, session(name, value));
            }
        } else if let Some((name, value)) = text.split_once('=') {
            let (name, value) = (name.trim(), value.trim());
            add(Place::Cookie, name, value, session(name, value));
        }
    }
    out
}

/// `request` as `identity` sends it. `known` are the identities of the same
/// origin: what they name is session too, so one identity's header never
/// stays in a request sent as another.
pub fn apply(
    request: &HttpMessage,
    identity: &Identity,
    known: &[Identity],
) -> Result<Applied, ReplayError> {
    let known = Known::of(known.iter().chain(std::iter::once(identity)));
    let classes = classes(request, &known)?;
    let mut changes = Vec::new();
    let mut kept: Vec<Item> = Vec::new();
    let mut edits: Vec<(Span, Vec<u8>)> = Vec::new();
    let mut seen = Names::default();
    for (h, class) in request.headers().iter().zip(&classes.headers) {
        if is_cookie(request, h) {
            continue;
        }
        let name = request.span_text(h.name);
        let set = identity
            .headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(&name));
        match set {
            Some((_, value)) => {
                if seen.add(name.to_ascii_lowercase()) {
                    // The strict head has a colon on every line.
                    let from = h.separator.map_or(h.name.end, |s| s.end);
                    let value = value.expose().as_bytes().to_vec();
                    edits.push((Span::new(from, h.line.end), value));
                    changes.push(change(Place::Header, ChangeKind::Set, &name));
                } else {
                    // A second line of a header it sets would still carry
                    // the old session.
                    edits.push((h.full_span(), Vec::new()));
                }
            }
            None if *class == Class::Session => {
                edits.push((h.full_span(), Vec::new()));
                if seen.add(name.to_ascii_lowercase()) {
                    changes.push(Change {
                        kind: ChangeKind::Removed,
                        item: header_item(request, h),
                    });
                }
            }
            None if *class == Class::Unsure => kept.push(header_item(request, h)),
            None => {}
        }
    }
    let rest = cookies(
        request,
        identity,
        &classes.cookies,
        &mut edits,
        &mut changes,
        &mut kept,
    );
    kept.extend(fields(request).into_iter().map(|(k, _)| k));
    let mut once = HashSet::new();
    kept.retain(|k| once.insert(k.clone()));
    let mut out = request.clone();
    if !edits.is_empty() {
        out.replace_spans(edits)?;
    }
    for (name, value) in &identity.headers {
        if !seen.has(&name.to_ascii_lowercase()) {
            out.add_header(name, value.expose().as_bytes())?;
            changes.push(change(Place::Header, ChangeKind::Added, name));
        }
    }
    if !rest.is_empty() {
        out.add_header("Cookie", &rest)?;
    }
    Ok(Applied {
        request: out,
        changes,
        kept,
    })
}

fn change(place: Place, kind: ChangeKind, name: &str) -> Change {
    // An identity's own names are checked when it is made.
    let item = Item {
        place,
        name: Some(name.to_owned()),
        len: 0,
    };
    Change { kind, item }
}

/// The edits of the `Cookie` headers; returns the value of a new `Cookie`
/// header when none is left to hold the added cookies.
fn cookies(
    request: &HttpMessage,
    identity: &Identity,
    classes: &[Class],
    edits: &mut Vec<(Span, Vec<u8>)>,
    changes: &mut Vec<Change>,
    kept: &mut Vec<Item>,
) -> Vec<u8> {
    let all = request.cookies();
    let sets: HashMap<&str, &Secret> = identity
        .cookies_for(request)
        .map(|(n, v)| (n.as_str(), v))
        .collect();
    let mut seen = Names::default();
    let mut gone: HashSet<Option<String>> = HashSet::new();
    // Per cookie: `None` it goes, `Some(None)` it stays, `Some(Some(v))` a
    // new value.
    let mut fate: Vec<Option<Option<&[u8]>>> = Vec::with_capacity(all.len());
    for (c, class) in all.iter().zip(classes) {
        let name = request.span_text(c.pair.name);
        fate.push(match sets.get(&*name) {
            Some(v) => seen.add(name.clone()).then(|| {
                changes.push(change(Place::Cookie, ChangeKind::Set, &name));
                Some(v.expose().as_bytes())
            }),
            None => {
                let items = cookie_items(&request.span_text(c.pair.span));
                if *class == Class::Session {
                    for item in items {
                        if gone.insert(item.name.clone()) {
                            let kind = ChangeKind::Removed;
                            changes.push(Change { kind, item });
                        }
                    }
                    None
                } else {
                    kept.extend(items);
                    Some(None)
                }
            }
        });
    }
    let mut new = Vec::new();
    for (name, value) in identity.cookies_for(request) {
        if !seen.has(name) {
            if !new.is_empty() {
                new.extend_from_slice(b"; ");
            }
            new.extend_from_slice(name.as_bytes());
            new.push(b'=');
            new.extend_from_slice(value.expose().as_bytes());
            changes.push(change(Place::Cookie, ChangeKind::Added, name));
        }
    }
    let mut at = 0;
    while let Some(first) = all.get(at) {
        let line = first.header_index;
        let n = all
            .iter()
            .skip(at)
            .take_while(|c| c.header_index == line)
            .count();
        let group = all.get(at..at + n).unwrap_or_default();
        let fates = fate.get(at..at + n).unwrap_or_default();
        at += n;
        let Some(last_kept) = fates.iter().rposition(Option::is_some) else {
            // The whole line goes.
            if let Some(h) = request.headers().get(line) {
                edits.push((h.full_span(), Vec::new()));
            }
            continue;
        };
        for (i, (c, f)) in group.iter().zip(fates).enumerate() {
            match f {
                Some(Some(v)) => match c.pair.value {
                    Some(span) => edits.push((span, v.to_vec())),
                    None => {
                        let mut bytes = request.span_bytes(c.pair.name).to_vec();
                        bytes.push(b'=');
                        bytes.extend_from_slice(v);
                        edits.push((c.pair.span, bytes));
                    }
                },
                // With its separator, up to the next cookie.
                None if i < last_kept => {
                    if let Some(next) = group.get(i + 1) {
                        let gone = Span::new(c.pair.span.start, next.pair.span.start);
                        edits.push((gone, Vec::new()));
                    }
                }
                _ => {}
            }
        }
        // What follows the last kept cookie goes; the new ones take its
        // place on the first line that stays.
        if let (Some(kept), Some(end)) = (group.get(last_kept), group.last()) {
            let mut tail = Vec::new();
            if !new.is_empty() {
                tail.extend_from_slice(b"; ");
                tail.append(&mut new);
            }
            let gone = Span::new(kept.pair.span.end, end.pair.span.end);
            if !tail.is_empty() || !gone.is_empty() {
                edits.push((gone, tail));
            }
        }
    }
    new
}

/// `request` for the screen: the value of all that is session or listed as
/// kept is replaced by `••• (n B)`; `known` are the identities of the origin
/// and the one it is sent as. Never sent.
pub fn masked(request: &HttpMessage, known: &[Identity]) -> HttpMessage {
    // Rather nothing than a value.
    let nothing =
        || HttpMessage::request(b"(not shown: the credentials could not be masked)".to_vec());
    let known = Known::of(known.iter());
    let Ok(classes) = classes(request, &known) else {
        return nothing();
    };
    let hide = |s: Span| (s, format!("••• ({} B)", s.len()).into_bytes());
    let mut edits: Vec<(Span, Vec<u8>)> = Vec::new();
    for (h, class) in request.headers().iter().zip(&classes.headers) {
        let named = header_item(request, h).name.is_some();
        let span = if named { h.value } else { h.line };
        if *class != Class::Plain && !span.is_empty() {
            edits.push(hide(span));
        }
    }
    for c in request.cookies() {
        // More than one cookie in it, or none by name: all of it.
        let items = cookie_items(&request.span_text(c.pair.span));
        let named = matches!(items.as_slice(), [one] if one.name.is_some());
        let span = c.pair.value.filter(|_| named).unwrap_or(c.pair.span);
        if !span.is_empty() {
            edits.push(hide(span));
        }
    }
    edits.extend(
        fields(request)
            .into_iter()
            .filter(|(_, s)| !s.is_empty())
            .map(|(_, s)| hide(s)),
    );
    let mut out = request.clone();
    if out.replace_spans(edits).is_err() {
        return nothing();
    }
    out
}

/// `answer` for the screen: the values of the cookies it sets are replaced
/// by `••• (n B)`, their attributes stay.
pub fn masked_answer(answer: &HttpMessage) -> HttpMessage {
    let mut edits: Vec<(Span, Vec<u8>)> = Vec::new();
    for h in answer.headers() {
        let name = answer.span_text(h.name).trim().to_ascii_lowercase();
        if name != "set-cookie" && name != "set-cookie2" {
            continue;
        }
        let value = answer.span_bytes(h.value);
        let end = match value.iter().position(|b| *b == b';') {
            // Where a folded line ends is the reader's guess: all of it.
            Some(n) if !h.folded => n,
            _ => value.len(),
        };
        let pair = value.get(..end).unwrap_or_default();
        let start = match pair.iter().position(|b| *b == b'=') {
            Some(n) if !h.folded => {
                let (name, rest) = pair.split_at(n);
                let name = String::from_utf8_lossy(name);
                let named = Item::named(Place::Cookie, name.trim(), rest.get(1..).unwrap_or(rest));
                named.name.map_or(0, |_| n + 1)
            }
            _ => 0,
        };
        if start < end {
            let text = format!("••• ({} B)", end - start);
            let span = Span::new(h.value.start + start, h.value.start + end);
            edits.push((span, text.into_bytes()));
        }
    }
    let mut out = answer.clone();
    if out.replace_spans(edits).is_err() {
        return HttpMessage::response(b"(not shown: the cookies could not be masked)".to_vec());
    }
    out
}
