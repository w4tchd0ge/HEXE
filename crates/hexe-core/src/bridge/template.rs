//! Link and form templates from HEXE's browser (BX5, `docs/ux/hexglass.md`
//! §8.3): the request a link or a form **would** make, built so Recast or
//! Ritual can open it. Nothing here sends anything (rule 9); the caller
//! opens a preloaded tab.
//!
//! Everything in a body comes from a page and is untrusted: it is parsed
//! with caps ([`MAX_FIELDS`], [`MAX_NAME`], [`MAX_VALUE`], [`MAX_BODY`]),
//! never panics (proptest below), and can only ever land in a request
//! **body** or the URL's query, percent-encoded. A field name, value or
//! file name cannot add a header or a request line.
//!
//! # Encoding (as the browser encodes it, WHATWG HTML "form submission")
//!
//! - **GET** (any `enctype`): the action's query is replaced by the
//!   `application/x-www-form-urlencoded` form of the fields; the fragment is
//!   dropped; no body.
//! - **POST `application/x-www-form-urlencoded`** (also any unknown
//!   `enctype`, as the browser falls back): `a=1&b=x+y`, bytes outside
//!   `A-Za-z0-9*-._` as `%XX`, a space as `+`.
//! - **POST `multipart/form-data`**: one part per field, `name` and
//!   `filename` with `"` CR LF as `%22` `%0D` `%0A`; a file part carries its
//!   `Content-Type` and **no contents** (the extension never reads the
//!   user's files; [`Encoded::files_left_out`] counts them).
//! - **POST `text/plain`**: `name=value` lines ending in CRLF.
//!
//! Newlines in names and values become CRLF first, as the browser does.
//! The charset is always UTF-8 (`accept-charset` is not followed).

use serde_json::Value;

use crate::http::HttpMessage;

/// Most fields a form may carry.
pub const MAX_FIELDS: usize = 256;
/// Longest field name (bytes).
pub const MAX_NAME: usize = 1024;
/// Longest field value or file name (bytes).
pub const MAX_VALUE: usize = 64 * 1024;
/// Largest body (or query) a form may build (bytes).
pub const MAX_BODY: usize = 512 * 1024;
/// Longest link, action or page URL (bytes, as `assets::validate`).
pub const MAX_URL: usize = crate::assets::validate::MAX_URL;
/// The prefix of every multipart boundary HEXE draws (`----HexeFormBoundary`
/// then 16 letters and digits, as Chromium's `----WebKitFormBoundary…`).
pub const BOUNDARY_PREFIX: &str = "----HexeFormBoundary";

/// How the form is sent (`dialog` forms send nothing and are refused).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormMethod {
    /// The fields go in the query.
    Get,
    /// The fields go in the body.
    Post,
}

impl FormMethod {
    /// The request-line method.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
        }
    }
}

/// A form's body encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Enctype {
    /// `application/x-www-form-urlencoded` (the default).
    UrlEncoded,
    /// `multipart/form-data`.
    Multipart,
    /// `text/plain`.
    TextPlain,
}

impl Enctype {
    /// The MIME type (`multipart/form-data` without its boundary).
    pub const fn mime(self) -> &'static str {
        match self {
            Self::UrlEncoded => "application/x-www-form-urlencoded",
            Self::Multipart => "multipart/form-data",
            Self::TextPlain => "text/plain",
        }
    }

    /// The short word the provenance line uses (`multipart`).
    pub const fn word(self) -> &'static str {
        match self {
            Self::UrlEncoded => "urlencoded",
            Self::Multipart => "multipart",
            Self::TextPlain => "text/plain",
        }
    }

    /// The enctype for an attribute value; anything unknown is urlencoded,
    /// as the browser falls back.
    pub fn parse(s: &str) -> Self {
        let s = s.trim();
        if s.eq_ignore_ascii_case(Self::Multipart.mime()) {
            Self::Multipart
        } else if s.eq_ignore_ascii_case(Self::TextPlain.mime()) {
            Self::TextPlain
        } else {
            Self::UrlEncoded
        }
    }
}

/// One field's value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldValue {
    /// Text (inputs, selects, text areas).
    Text(String),
    /// A file input: its file name and type; the contents stay in the
    /// browser.
    File {
        /// The chosen file's name (empty when none was chosen).
        filename: String,
        /// Its MIME type (`application/octet-stream` when unknown or not a
        /// plain `type/subtype`).
        content_type: String,
    },
}

/// One entry of the form's data set, in document order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormField {
    /// The control's name.
    pub name: String,
    /// Its value.
    pub value: FieldValue,
}

/// A form as the extension read it (untrusted).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormSpec {
    /// The resolved absolute action URL.
    pub action: String,
    /// GET or POST.
    pub method: FormMethod,
    /// The body encoding (POST only).
    pub enctype: Enctype,
    /// The data set.
    pub fields: Vec<FormField>,
}

/// Why a link or form body cannot be used (`bad_body` naming `field`, or
/// `too_large`).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TemplateBodyError {
    /// A field is missing or wrong.
    #[error("{message}")]
    Bad {
        /// The offending field (`form.fields`).
        field: &'static str,
        /// What is wrong.
        message: &'static str,
    },
    /// The form builds more than [`MAX_BODY`] bytes or has more than
    /// [`MAX_FIELDS`] fields.
    #[error("the form is too large")]
    TooLarge,
}

fn bad(field: &'static str, message: &'static str) -> TemplateBodyError {
    TemplateBodyError::Bad { field, message }
}

/// A string field of an object, bounded.
fn string_of<'a>(
    v: &'a Value,
    key: &str,
    field: &'static str,
    max: usize,
) -> Result<Option<&'a str>, TemplateBodyError> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.len() <= max => Ok(Some(s)),
        Some(Value::String(_)) => Err(bad(field, "too long")),
        Some(_) => Err(bad(field, "must be a string")),
    }
}

/// `link {url}`: the link's absolute URL (checked further by the caller).
pub fn parse_link(v: &Value) -> Result<String, TemplateBodyError> {
    if !v.is_object() {
        return Err(bad("link", "link must be an object"));
    }
    string_of(v, "url", "link.url", MAX_URL)?
        .map(str::to_owned)
        .ok_or_else(|| bad("link.url", "link.url must be a URL"))
}

/// A MIME type when it is a plain `type/subtype` of token characters, else
/// `application/octet-stream` (a page-chosen type never reaches a header
/// line unchecked).
fn file_type(t: &str) -> String {
    let token = |s: &str| {
        !s.is_empty()
            && s.len() <= 127
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$&^_.+-".contains(&b))
    };
    match t.split_once('/') {
        Some((a, b)) if token(a) && token(b) => t.to_ascii_lowercase(),
        _ => "application/octet-stream".to_owned(),
    }
}

impl FormSpec {
    /// Reads `form {action, method, enctype, fields}` with its caps.
    pub fn from_json(v: &Value) -> Result<Self, TemplateBodyError> {
        if !v.is_object() {
            return Err(bad("form", "form must be an object"));
        }
        let action = string_of(v, "action", "form.action", MAX_URL)?
            .ok_or_else(|| bad("form.action", "form.action must be a URL"))?
            .to_owned();
        let method = match string_of(v, "method", "form.method", 16)? {
            None => FormMethod::Get,
            Some(m) if m.eq_ignore_ascii_case("get") => FormMethod::Get,
            Some(m) if m.eq_ignore_ascii_case("post") => FormMethod::Post,
            Some(_) => return Err(bad("form.method", "form.method is get or post")),
        };
        let enctype = string_of(v, "enctype", "form.enctype", 64)?
            .map_or(Enctype::UrlEncoded, Enctype::parse);
        let list = match v.get("fields") {
            None | Some(Value::Null) => &[][..],
            Some(Value::Array(a)) => a.as_slice(),
            Some(_) => return Err(bad("form.fields", "form.fields must be a list")),
        };
        if list.len() > MAX_FIELDS {
            return Err(TemplateBodyError::TooLarge);
        }
        let mut fields = Vec::with_capacity(list.len());
        for f in list {
            if !f.is_object() {
                return Err(bad("form.fields", "each field must be an object"));
            }
            let name = string_of(f, "name", "form.fields", MAX_NAME)?
                .ok_or_else(|| bad("form.fields", "each field needs a name"))?
                .to_owned();
            let value = match f.get("file") {
                None | Some(Value::Null) => FieldValue::Text(
                    string_of(f, "value", "form.fields", MAX_VALUE)?
                        .unwrap_or_default()
                        .to_owned(),
                ),
                Some(file @ Value::Object(_)) => FieldValue::File {
                    filename: string_of(file, "name", "form.fields", MAX_VALUE)?
                        .unwrap_or_default()
                        .to_owned(),
                    content_type: file_type(
                        string_of(file, "type", "form.fields", 256)?.unwrap_or_default(),
                    ),
                },
                Some(_) => return Err(bad("form.fields", "a field's file must be an object")),
            };
            fields.push(FormField { name, value });
        }
        Ok(Self {
            action,
            method,
            enctype,
            fields,
        })
    }
}

/// `s` with every newline (CR, LF, CRLF) as CRLF.
fn crlf(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\r' => {
                if it.peek() == Some(&'\n') {
                    it.next();
                }
                out.push_str("\r\n");
            }
            '\n' => out.push_str("\r\n"),
            c => out.push(c),
        }
    }
    out
}

/// The text a field sends where only text fits (urlencoded, text/plain): a
/// file sends its file name.
fn text_of(v: &FieldValue) -> &str {
    match v {
        FieldValue::Text(t) => t,
        FieldValue::File { filename, .. } => filename,
    }
}

/// The `application/x-www-form-urlencoded` byte serializer.
fn urlencode_into(out: &mut String, s: &str) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for b in s.bytes() {
        match b {
            b' ' => out.push('+'),
            b if b.is_ascii_alphanumeric() || b"*-._".contains(&b) => out.push(char::from(b)),
            b => {
                out.push('%');
                out.push(char::from(HEX[usize::from(b >> 4)]));
                out.push(char::from(HEX[usize::from(b & 15)]));
            }
        }
    }
}

/// `a=1&b=x+y`: the fields urlencoded (newlines as CRLF first).
pub fn urlencoded(fields: &[FormField]) -> String {
    let mut out = String::new();
    for (i, f) in fields.iter().enumerate() {
        if i > 0 {
            out.push('&');
        }
        urlencode_into(&mut out, &crlf(&f.name));
        out.push('=');
        urlencode_into(&mut out, &crlf(text_of(&f.value)));
    }
    out
}

/// `name=value\r\n` per field (the `text/plain` encoding).
pub fn text_plain(fields: &[FormField]) -> Vec<u8> {
    let mut out = Vec::new();
    for f in fields {
        out.extend_from_slice(crlf(&f.name).as_bytes());
        out.push(b'=');
        out.extend_from_slice(crlf(text_of(&f.value)).as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    out
}

/// A `name` or `filename` in a multipart header: `"` CR LF as `%22` `%0D`
/// `%0A` (so the header line cannot end early).
fn escape_param(s: &str) -> String {
    s.replace('"', "%22")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

/// The `multipart/form-data` body with `boundary` (no contents for files).
pub fn multipart(fields: &[FormField], boundary: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for f in fields {
        out.extend_from_slice(b"--");
        out.extend_from_slice(boundary.as_bytes());
        out.extend_from_slice(b"\r\nContent-Disposition: form-data; name=\"");
        out.extend_from_slice(escape_param(&f.name).as_bytes());
        out.push(b'"');
        match &f.value {
            FieldValue::Text(t) => {
                out.extend_from_slice(b"\r\n\r\n");
                out.extend_from_slice(crlf(t).as_bytes());
            }
            FieldValue::File {
                filename,
                content_type,
            } => {
                out.extend_from_slice(b"; filename=\"");
                out.extend_from_slice(escape_param(filename).as_bytes());
                out.extend_from_slice(b"\"\r\nContent-Type: ");
                out.extend_from_slice(file_type(content_type).as_bytes());
                out.extend_from_slice(b"\r\n\r\n");
            }
        }
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b"--");
    out.extend_from_slice(boundary.as_bytes());
    out.extend_from_slice(b"--\r\n");
    out
}

/// A fresh boundary: [`BOUNDARY_PREFIX`] and 16 random letters and digits;
/// `None` when the system has no randomness to give.
pub fn new_boundary() -> Option<String> {
    use ring::rand::SecureRandom;
    const ALPHABET: &[u8; 62] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut bytes = [0u8; 16];
    ring::rand::SystemRandom::new().fill(&mut bytes).ok()?;
    let tail: String = bytes
        .iter()
        .map(|b| char::from(ALPHABET[usize::from(*b) % ALPHABET.len()]))
        .collect();
    Some(format!("{BOUNDARY_PREFIX}{tail}"))
}

/// The action without its query and fragment (a GET form replaces the
/// query; neither is sent from the fragment).
pub fn action_base(action: &str) -> &str {
    let end = action.find(['?', '#']).unwrap_or(action.len());
    action.get(..end).unwrap_or(action)
}

/// What a form builds before it meets the session's headers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Encoded {
    /// The method.
    pub method: FormMethod,
    /// For GET: the query (`a=1&b=2`, possibly empty) that replaces the
    /// action's.
    pub query: Option<String>,
    /// For POST: `Content-Type` and the body.
    pub body: Option<(String, Vec<u8>)>,
    /// File fields whose contents stayed in the browser.
    pub files_left_out: usize,
}

/// Encodes `spec` (see the module docs); `boundary` is used for multipart
/// and must not occur in the body (the caller draws another if it does:
/// [`Encoded::body`] is checked by [`encode_with_fresh_boundary`]).
pub fn encode(spec: &FormSpec, boundary: &str) -> Result<Encoded, TemplateBodyError> {
    let files_left_out = spec
        .fields
        .iter()
        .filter(|f| matches!(f.value, FieldValue::File { .. }))
        .count();
    let (query, body) = match spec.method {
        FormMethod::Get => (Some(urlencoded(&spec.fields)), None),
        FormMethod::Post => {
            let (ct, bytes) = match spec.enctype {
                Enctype::UrlEncoded => (
                    Enctype::UrlEncoded.mime().to_owned(),
                    urlencoded(&spec.fields).into_bytes(),
                ),
                Enctype::TextPlain => (
                    Enctype::TextPlain.mime().to_owned(),
                    text_plain(&spec.fields),
                ),
                Enctype::Multipart => (
                    format!("{}; boundary={boundary}", Enctype::Multipart.mime()),
                    multipart(&spec.fields, boundary),
                ),
            };
            (None, Some((ct, bytes)))
        }
    };
    let size = query.as_ref().map_or(0, String::len) + body.as_ref().map_or(0, |b| b.1.len());
    if size > MAX_BODY {
        return Err(TemplateBodyError::TooLarge);
    }
    // GET with a file sends its name only, so only multipart leaves a file
    // out.
    let files_left_out = if spec.method == FormMethod::Post && spec.enctype == Enctype::Multipart {
        files_left_out
    } else {
        0
    };
    Ok(Encoded {
        method: spec.method,
        query,
        body,
        files_left_out,
    })
}

/// [`encode`] with a fresh boundary that does not occur in any field
/// (drawn again a few times; `None` when no randomness or no free one).
pub fn encode_with_fresh_boundary(spec: &FormSpec) -> Option<Result<Encoded, TemplateBodyError>> {
    for _ in 0..4 {
        let b = new_boundary()?;
        let clash = spec
            .fields
            .iter()
            .any(|f| f.name.contains(&b) || text_of(&f.value).contains(&b));
        if !clash {
            return Some(encode(spec, &b));
        }
    }
    None
}

/// Whether `t` may stand in a request-target (visible ASCII, no space).
fn target_ok(t: &str) -> bool {
    !t.is_empty() && t.bytes().all(|b| b.is_ascii_graphic())
}

/// `head` (a template request: request line and headers, no body) as
/// `method target` with `body` and its `Content-Type` and `Content-Length`,
/// and `Origin` replaced when given. Headers that describe the old body or
/// framing (`Content-*`, `Transfer-Encoding`) are dropped. `None` when the
/// head has no request line or `target` / `origin` could break a line.
pub fn with_request(
    head: &HttpMessage,
    method: &str,
    target: &str,
    body: Option<(&str, &[u8])>,
    origin: Option<&str>,
) -> Option<HttpMessage> {
    if !target_ok(target)
        || !target_ok(method)
        || origin.is_some_and(|o| !target_ok(o))
        || body.is_some_and(|(ct, _)| ct.bytes().any(|b| b.is_ascii_control()))
    {
        return None;
    }
    let raw = head.as_bytes();
    let line_end = raw.windows(2).position(|w| w == b"\r\n")?;
    let first = raw.get(..line_end)?;
    let version = first
        .rsplit(|b| *b == b' ')
        .next()
        .filter(|v| v.starts_with(b"HTTP/"))
        .unwrap_or(b"HTTP/1.1");
    // The header block ends at the first empty line (the old body, if any,
    // is dropped).
    let headers = match raw.windows(4).position(|w| w == b"\r\n\r\n") {
        Some(end) if end >= line_end => raw.get(line_end + 2..end + 2).unwrap_or_default(),
        _ => raw.get(line_end + 2..).unwrap_or_default(),
    };
    let mut out = Vec::with_capacity(raw.len() + body.map_or(0, |b| b.1.len()) + 64);
    out.extend_from_slice(method.as_bytes());
    out.push(b' ');
    out.extend_from_slice(target.as_bytes());
    out.push(b' ');
    out.extend_from_slice(version);
    out.extend_from_slice(b"\r\n");
    for line in headers.split(|b| *b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() {
            continue;
        }
        let name = line.split(|b| *b == b':').next().unwrap_or_default();
        let drop = name
            .get(..8)
            .is_some_and(|p| p.eq_ignore_ascii_case(b"content-"))
            || name.eq_ignore_ascii_case(b"transfer-encoding")
            || (origin.is_some() && name.eq_ignore_ascii_case(b"origin"));
        if drop {
            continue;
        }
        out.extend_from_slice(line);
        out.extend_from_slice(b"\r\n");
    }
    if let Some(o) = origin {
        out.extend_from_slice(b"Origin: ");
        out.extend_from_slice(o.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    if let Some((ct, bytes)) = body {
        out.extend_from_slice(b"Content-Type: ");
        out.extend_from_slice(ct.as_bytes());
        out.extend_from_slice(b"\r\nContent-Length: ");
        out.extend_from_slice(bytes.len().to_string().as_bytes());
        out.extend_from_slice(b"\r\n\r\n");
        out.extend_from_slice(bytes);
    } else {
        out.extend_from_slice(b"\r\n");
    }
    Some(HttpMessage::request(out))
}

#[cfg(test)]
#[path = "template_tests.rs"]
mod tests;
