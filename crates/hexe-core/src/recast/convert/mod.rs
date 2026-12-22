//! Recast conversions (D6): a request body between
//! `application/x-www-form-urlencoded`, `multipart/form-data`, JSON and XML
//! ([`convert_body`]), a file part appended to a body ([`add_file_part`]),
//! and a method change that moves parameters between the
//! query and a body of a chosen format ([`change_method_to`]).
//!
//! Every conversion goes through one model, an ordered list of [`Field`]s
//! (name, value bytes, optional file metadata). A reader turns the source
//! body into fields, a writer turns fields into the target body. Whatever a
//! target cannot hold without losing data (a file in JSON, a nested JSON
//! object in a form, a field name that is no XML name, bytes that are not
//! UTF-8 in JSON) is refused with a typed [`ConvertError`] and the request is
//! left untouched; harmless normalisations are reported as [`ConvertNote`]s.
//! The mapping table is in `docs/ux/recast.md` §G.
//!
//! Rule 2: the result is a new [`HttpMessage`] built by byte edits on the
//! raw buffer (body, one `Content-Type`, optionally `Content-Length`); every
//! other byte of the head stays as written and the parsed view is recomputed
//! from the new bytes, so its spans are valid. Nothing here panics on
//! hostile input: all four readers are linear, bounded by the body, and
//! index only through checked accessors.

mod form;
mod json;
mod multipart;
mod xml;

#[cfg(test)]
mod tests;

pub use form::{form_decode, form_encode};
pub use multipart::{build_multipart, new_boundary, valid_boundary, MAX_BOUNDARY_LEN};

use super::method::{
    carries, encode_high, target_safe, validate_method, Carries, MethodChange, MethodError,
};
use crate::http::body::ContentCoding;
use crate::http::{HttpError, HttpMessage, Span};

/// A body format the conversions read and write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BodyFormat {
    /// `application/x-www-form-urlencoded`.
    Form,
    /// `multipart/form-data`.
    Multipart,
    /// `application/json` (one object).
    Json,
    /// `application/xml` (one root element of leaf elements).
    Xml,
}

impl BodyFormat {
    /// Every format, in menu order.
    pub const ALL: [BodyFormat; 4] = [
        BodyFormat::Form,
        BodyFormat::Multipart,
        BodyFormat::Json,
        BodyFormat::Xml,
    ];

    /// A short name for menus and toasts.
    pub fn label(self) -> &'static str {
        match self {
            BodyFormat::Form => "URL-encoded form",
            BodyFormat::Multipart => "multipart form",
            BodyFormat::Json => "JSON",
            BodyFormat::Xml => "XML",
        }
    }

    /// The media type written for this format (multipart adds its boundary).
    pub fn media_type(self) -> &'static str {
        match self {
            BodyFormat::Form => "application/x-www-form-urlencoded",
            BodyFormat::Multipart => "multipart/form-data",
            BodyFormat::Json => "application/json",
            BodyFormat::Xml => "application/xml",
        }
    }
}

/// One field of a body, in body order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    /// The field name (decoded).
    pub name: Vec<u8>,
    /// The field value (decoded); a file part's contents.
    pub value: Vec<u8>,
    /// Set for a file part of a multipart body.
    pub file: Option<FileMeta>,
}

impl Field {
    /// A text field.
    pub fn text(name: impl Into<Vec<u8>>, value: impl Into<Vec<u8>>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
            file: None,
        }
    }

    /// A file field (a multipart part with a `filename`).
    pub fn file(
        name: impl Into<Vec<u8>>,
        filename: impl Into<Vec<u8>>,
        content_type: Option<Vec<u8>>,
        data: impl Into<Vec<u8>>,
    ) -> Self {
        Self {
            name: name.into(),
            value: data.into(),
            file: Some(FileMeta {
                filename: filename.into(),
                content_type,
            }),
        }
    }
}

/// The metadata of a file part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileMeta {
    /// The `filename` parameter of `Content-Disposition`.
    pub filename: Vec<u8>,
    /// The part's `Content-Type`; [`build_multipart`] writes
    /// `application/octet-stream` when it is `None`.
    pub content_type: Option<Vec<u8>>,
}

/// A normalisation a conversion made; none of them loses a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConvertNote {
    /// JSON numbers, booleans or `null` became text (`1`, `true`, empty):
    /// a form, multipart or XML value has no type.
    TypesFlattened,
    /// Fields sharing a name became one JSON array, so their place among
    /// the other fields may move (their own order is kept).
    DuplicatesGrouped,
    /// A form field without `=` was read as an empty value.
    BareKey,
    /// Empty form segments (`&&`, a leading or trailing `&`) were dropped.
    EmptySegments,
}

/// What [`convert_body`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conversion {
    /// The format the body was read as.
    pub from: BodyFormat,
    /// The format written; equal to `from` means nothing changed.
    pub to: BodyFormat,
    /// Normalisations made, each at most once.
    pub notes: Vec<ConvertNote>,
}

/// Settings of one conversion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConvertOptions {
    /// Rewrite `Content-Length` to the new body length (the tab's Auto
    /// length). Off leaves it as written.
    pub fix_length: bool,
    /// The multipart boundary to use; `None` draws a random one. A given
    /// boundary that occurs in the content is refused
    /// ([`ConvertError::BoundaryCollides`]).
    pub boundary: Option<Vec<u8>>,
    /// The root element name of a written XML body.
    pub xml_root: Vec<u8>,
}

impl Default for ConvertOptions {
    fn default() -> Self {
        Self {
            fix_length: true,
            boundary: None,
            xml_root: b"root".to_vec(),
        }
    }
}

/// The longest field name an error message quotes.
const NAME_IN_ERROR: usize = 40;

/// `name` as text for an error message: lossy UTF-8, cut short. Target
/// text: the UI escapes it like any other.
fn shown(name: &[u8]) -> String {
    let s = String::from_utf8_lossy(name);
    match s.char_indices().nth(NAME_IN_ERROR) {
        Some((at, _)) => format!("{}…", s.get(..at).unwrap_or_default()),
        None => s.into_owned(),
    }
}

/// Why a conversion was refused; the request is unchanged.
#[derive(Debug, thiserror::Error)]
pub enum ConvertError {
    /// There is no body to convert.
    #[error("the body is empty")]
    EmptyBody,
    /// `Transfer-Encoding` frames the body; its bytes are not the content.
    #[error("the body is framed by Transfer-Encoding")]
    Framed,
    /// `Content-Encoding` compresses the body; its bytes are not the content.
    #[error("the body is encoded ({0})")]
    Encoded(String),
    /// More than one `Content-Type`, and they disagree.
    #[error("the request has several different Content-Type headers")]
    AmbiguousContentType,
    /// The body's type is none of the four formats.
    #[error("cannot convert a {0} body")]
    UnsupportedSource(String),
    /// A charset other than UTF-8 (or ASCII).
    #[error("only UTF-8 bodies convert (charset {0})")]
    Charset(String),
    /// The body is not well-formed in its own format.
    #[error("the {format} body is malformed: {reason}")]
    Malformed {
        /// The format it was read as.
        format: &'static str,
        /// What is wrong.
        reason: &'static str,
    },
    /// The body holds more multipart parts or part headers than are modelled.
    #[error("the multipart body has too many parts")]
    Truncated,
    /// A value or name is not UTF-8, which JSON and XML need.
    #[error("{0:?} is not UTF-8 text")]
    NotUtf8(String),
    /// A JSON value nests an object or array the target cannot hold.
    #[error("{0:?} holds a nested object or array")]
    Nested(String),
    /// A JSON array is empty, so its field would vanish.
    #[error("{0:?} is an empty array")]
    EmptyArray(String),
    /// A file part has no place in the target format.
    #[error("{0:?} is a file; only multipart holds files")]
    FilePart(String),
    /// A multipart part has no `name`.
    #[error("a multipart part has no name")]
    UnnamedPart,
    /// A multipart part carries headers or parameters the target loses.
    #[error("part {0:?} has headers only multipart keeps")]
    PartHeaders(String),
    /// A name or filename cannot be written into a multipart header.
    #[error("{0:?} cannot be a multipart name (quote, backslash or control byte)")]
    NotAPartName(String),
    /// A file part's content type cannot be written into a header.
    #[error("part {0:?} has a content type with control bytes")]
    BadPartContentType(String),
    /// A boundary given in the options is not a valid boundary.
    #[error("not a usable multipart boundary")]
    BadBoundary,
    /// The boundary occurs in the content, or no random one could be drawn
    /// that does not.
    #[error("the multipart boundary occurs in the content")]
    BoundaryCollides,
    /// The system random source failed.
    #[error("no random boundary could be drawn")]
    Random,
    /// A field name is not an XML element name.
    #[error("{0:?} is not an XML element name")]
    NotAnXmlName(String),
    /// A value holds characters XML 1.0 cannot carry.
    #[error("{0:?} holds characters XML cannot carry")]
    NotXmlText(String),
    /// The XML has structure a flat field list cannot hold (attributes,
    /// mixed content, comments, a DOCTYPE, …).
    #[error("the XML has {0}, which the other formats cannot hold")]
    XmlStructure(&'static str),
    /// The target has a `#fragment`, after which a query cannot be appended.
    #[error("the target has a fragment")]
    Fragment,
    /// The method part of [`change_method_to`] was refused.
    #[error(transparent)]
    Method(#[from] MethodError),
    /// A byte edit failed.
    #[error(transparent)]
    Http(#[from] HttpError),
}

/// Collects notes, each once.
#[derive(Debug, Default)]
pub(crate) struct Notes(Vec<ConvertNote>);

impl Notes {
    fn add(&mut self, note: ConvertNote) {
        if !self.0.contains(&note) {
            self.0.push(note);
        }
    }
}

/// The trimmed value of every `Content-Type` header.
fn content_types(msg: &HttpMessage) -> Vec<&[u8]> {
    msg.headers_named("content-type")
        .map(|h| msg.span_bytes(h.value).trim_ascii())
        .collect()
}

/// The media type of a `Content-Type` value, lowercased.
fn media_of(value: &[u8]) -> String {
    let main = value.split(|b| *b == b';').next().unwrap_or(value);
    String::from_utf8_lossy(main.trim_ascii()).to_ascii_lowercase()
}

/// The `charset` parameter of a `Content-Type` value, lowercased, unquoted.
fn charset_of(value: &[u8]) -> Option<String> {
    value.split(|b| *b == b';').skip(1).find_map(|p| {
        let p = p.trim_ascii();
        let (k, v) = p.split_at(p.iter().position(|b| *b == b'=')?);
        let v = v.get(1..)?.trim_ascii();
        let v = v
            .strip_prefix(b"\"")
            .and_then(|v| v.strip_suffix(b"\""))
            .unwrap_or(v);
        k.trim_ascii()
            .eq_ignore_ascii_case(b"charset")
            .then(|| String::from_utf8_lossy(v).to_ascii_lowercase())
    })
}

/// The format a media type names, if one of ours.
fn format_of_media(media: &str) -> Option<BodyFormat> {
    match media {
        "application/x-www-form-urlencoded" => Some(BodyFormat::Form),
        "multipart/form-data" => Some(BodyFormat::Multipart),
        "application/json" | "text/json" => Some(BodyFormat::Json),
        "application/xml" | "text/xml" => Some(BodyFormat::Xml),
        m if m.ends_with("+json") => Some(BodyFormat::Json),
        m if m.ends_with("+xml") => Some(BodyFormat::Xml),
        _ => None,
    }
}

/// The format `msg`'s body is in: from its `Content-Type` (several must
/// agree), else sniffed (JSON, XML or a form; a multipart body needs the
/// header's boundary). Refuses framed and encoded bodies and a charset
/// other than UTF-8.
pub fn source_format(msg: &HttpMessage) -> Result<BodyFormat, ConvertError> {
    if msg.names_transfer_encoding() {
        return Err(ConvertError::Framed);
    }
    let detection = msg.body_detection();
    if let Some(coding) = detection.content_encoding.first() {
        return Err(ConvertError::Encoded(coding_name(coding)));
    }
    let types = content_types(msg);
    let Some(first) = types.first() else {
        use crate::http::body::BodyKind;
        return match detection.sniffed.as_ref() {
            Some(BodyKind::Json) => Ok(BodyFormat::Json),
            Some(BodyKind::Xml) => Ok(BodyFormat::Xml),
            Some(BodyKind::FormUrlEncoded) => Ok(BodyFormat::Form),
            _ => Err(ConvertError::UnsupportedSource("untyped".into())),
        };
    };
    if types.iter().any(|t| !t.eq_ignore_ascii_case(first)) {
        return Err(ConvertError::AmbiguousContentType);
    }
    if let Some(cs) = charset_of(first) {
        if !matches!(cs.as_str(), "utf-8" | "utf8" | "us-ascii") {
            return Err(ConvertError::Charset(cs));
        }
    }
    let media = media_of(first);
    format_of_media(&media).ok_or(ConvertError::UnsupportedSource(media))
}

fn coding_name(coding: &ContentCoding) -> String {
    match coding {
        ContentCoding::Gzip => "gzip".into(),
        ContentCoding::Deflate => "deflate".into(),
        ContentCoding::Brotli => "br".into(),
        ContentCoding::Zstd => "zstd".into(),
        ContentCoding::Compress => "compress".into(),
        ContentCoding::Other(name) => shown(name.as_bytes()),
    }
}

/// Reads `body` (the body of `msg`) as `format`.
fn read(
    msg: &HttpMessage,
    format: BodyFormat,
    notes: &mut Notes,
) -> Result<Vec<Field>, ConvertError> {
    let body = msg.body();
    match format {
        BodyFormat::Form => Ok(form::parse(body, notes)),
        BodyFormat::Multipart => multipart::read(msg),
        BodyFormat::Json => json::parse(body, notes),
        BodyFormat::Xml => xml::parse(body),
    }
}

/// Writes `fields` as `format`: the body and its `Content-Type` value.
fn write(
    fields: &[Field],
    format: BodyFormat,
    options: &ConvertOptions,
    notes: &mut Notes,
) -> Result<(Vec<u8>, Vec<u8>), ConvertError> {
    let media = format.media_type().as_bytes().to_vec();
    match format {
        BodyFormat::Form => Ok((form::write(fields)?, media)),
        BodyFormat::Multipart => {
            let (body, boundary) = build_multipart(fields, options.boundary.as_deref())?;
            let mut ct = media;
            ct.extend_from_slice(b"; boundary=");
            ct.extend_from_slice(&boundary);
            Ok((body, ct))
        }
        BodyFormat::Json => Ok((json::write(fields, notes)?, media)),
        BodyFormat::Xml => Ok((xml::write(fields, &options.xml_root)?, media)),
    }
}

/// Reads `msg`'s body into fields: the model the later UI shows and the
/// converters share.
pub fn read_fields(
    msg: &HttpMessage,
) -> Result<(BodyFormat, Vec<Field>, Vec<ConvertNote>), ConvertError> {
    let from = source_format(msg)?;
    let mut notes = Notes::default();
    let fields = read(msg, from, &mut notes)?;
    Ok((from, fields, notes.0))
}

/// `msg` with its body converted to `to`: the body rewritten, exactly one
/// `Content-Type` (the first one's place and name spelling kept, later
/// duplicates removed), `Content-Length` rewritten when
/// [`ConvertOptions::fix_length`] is on. A body already in `to` is returned
/// unchanged. An empty body is refused ([`ConvertError::EmptyBody`]): there
/// is nothing to convert, and a bodyless request carries no `Content-Type`.
pub fn convert_body(
    msg: &HttpMessage,
    to: BodyFormat,
    options: &ConvertOptions,
) -> Result<(HttpMessage, Conversion), ConvertError> {
    if msg.body().is_empty() {
        return Err(ConvertError::EmptyBody);
    }
    let from = source_format(msg)?;
    if from == to {
        return Ok((
            msg.clone(),
            Conversion {
                from,
                to,
                notes: Vec::new(),
            },
        ));
    }
    let mut notes = Notes::default();
    let fields = read(msg, from, &mut notes)?;
    let (body, content_type) = write(&fields, to, options, &mut notes)?;
    let mut out = msg.clone();
    out.set_body(&body)?;
    set_single_header(&mut out, "Content-Type", &content_type)?;
    if options.fix_length {
        set_single_header(
            &mut out,
            "Content-Length",
            body.len().to_string().as_bytes(),
        )?;
    }
    Ok((
        out,
        Conversion {
            from,
            to,
            notes: notes.0,
        },
    ))
}

/// What [`add_file_part`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartAdded {
    /// The body's format before; `None` for an empty body. Anything but
    /// [`BodyFormat::Multipart`] was converted first (§G.1).
    pub before: Option<BodyFormat>,
    /// Normalisations of that conversion.
    pub notes: Vec<ConvertNote>,
}

/// `msg` with `part` (usually a [`Field::file`]; the `Add a file part…`
/// dialog of `docs/ux/recast.md` §G.4) appended as the last part of a
/// `multipart/form-data` body:
///
/// - a multipart body keeps every byte and its boundary; the part is
///   inserted before the close delimiter (refused if the boundary occurs
///   in the part);
/// - a form, JSON or XML body is converted to multipart first (§G.1, same
///   refusals as [`convert_body`]) and the part appended;
/// - an empty body becomes a multipart body holding only the part (the
///   caller decides whether the method should carry a body).
///
/// Exactly one `Content-Type` remains; `Content-Length` follows
/// [`ConvertOptions::fix_length`]. Names, filenames and content types that
/// no part header can hold are refused; a filename is otherwise written as
/// given (`../x.php` is a legitimate test).
pub fn add_file_part(
    msg: &HttpMessage,
    part: Field,
    options: &ConvertOptions,
) -> Result<(HttpMessage, PartAdded), ConvertError> {
    multipart::check_part(&part)?;
    let mut notes = Notes::default();
    let (before, body, content_type) = if msg.body().is_empty() {
        if msg.names_transfer_encoding() {
            return Err(ConvertError::Framed);
        }
        // A Content-Encoding would label the new plain body as compressed.
        if let Some(coding) = msg.body_detection().content_encoding.first() {
            return Err(ConvertError::Encoded(coding_name(coding)));
        }
        let (body, ct) = write(&[part], BodyFormat::Multipart, options, &mut notes)?;
        (None, body, Some(ct))
    } else {
        match source_format(msg)? {
            BodyFormat::Multipart => (
                Some(BodyFormat::Multipart),
                multipart::append(msg, &part)?,
                None,
            ),
            from => {
                let mut fields = read(msg, from, &mut notes)?;
                fields.push(part);
                let (body, ct) = write(&fields, BodyFormat::Multipart, options, &mut notes)?;
                (Some(from), body, Some(ct))
            }
        }
    };
    let mut out = msg.clone();
    out.set_body(&body)?;
    match content_type {
        Some(ct) => set_single_header(&mut out, "Content-Type", &ct)?,
        None => {
            // Several identical Content-Types (source_format checked they
            // agree) collapse to the first.
            if let Some(first) = content_types(&out).first().map(|v| v.to_vec()) {
                if out.headers_named("content-type").nth(1).is_some() {
                    set_single_header(&mut out, "Content-Type", &first)?;
                }
            }
        }
    }
    if options.fix_length {
        set_single_header(
            &mut out,
            "Content-Length",
            body.len().to_string().as_bytes(),
        )?;
    }
    Ok((
        out,
        PartAdded {
            before,
            notes: notes.0,
        },
    ))
}

/// Sets the first header named `name` to `value` (its place and spelling
/// kept) and removes any later one; adds it when there is none.
fn set_single_header(msg: &mut HttpMessage, name: &str, value: &[u8]) -> Result<(), HttpError> {
    let later: Vec<(Span, Vec<u8>)> = msg
        .headers_named(name)
        .skip(1)
        .map(|h| (h.full_span(), Vec::new()))
        .collect();
    if !later.is_empty() {
        msg.replace_spans(later)?;
    }
    msg.set_header(name, value)
}

/// `request` with its method replaced by `method`, moving parameters the
/// way the method/body matrix of `docs/ux/recast.md` §G.2 says:
///
/// - **query → body method** (`GET`, `HEAD`, `OPTIONS`, `DELETE` → `POST`,
///   `PUT`, `PATCH`), empty body, non-empty query: the query becomes a body
///   in `body_format` (a form body takes the query bytes verbatim), the
///   query is removed, exactly one `Content-Type` is written.
/// - **body → query method**, non-empty body in any of the four formats:
///   the body's fields are appended to the query (a form body whose bytes a
///   target may hold verbatim, bytes 0x80-0xFF percent-encoded; anything
///   else re-encoded as a form), the body and every `Content-Type` are
///   removed. A file part, a nested JSON value or a target with a fragment
///   is refused, the request unchanged.
/// - **body → query method**, empty body: every `Content-Type` is removed
///   (a bodyless request carries none).
/// - **body → query method**, a body none of the four formats hold (plain
///   text, encoded, another charset, disagreeing types) or an `OPTIONS *`
///   target: the body stays ([`MethodChange::BodyKept`]).
/// - Anything else (a non-empty body on the way to a body method, a query
///   method with nothing in the query, same-class or unknown methods, a
///   `Transfer-Encoding` request): the token only.
///
/// `Content-Length` is written or removed with the body when `fix_length`
/// (the tab's Auto length) is on; off, a moved body may have no length
/// (the pane's length cue says so). The notes are those of the field
/// conversion (`TypesFlattened` when JSON numbers went into the query).
pub fn change_method_to(
    request: &HttpMessage,
    method: &[u8],
    body_format: BodyFormat,
    fix_length: bool,
) -> Result<(HttpMessage, MethodChange, Vec<ConvertNote>), ConvertError> {
    validate_method(method)?;
    let old = request
        .request_line()
        .map(|l| request.span_bytes(l.method).to_vec())
        .filter(|m| !m.is_empty())
        .ok_or(MethodError::NoRequestLine)?;
    if old == method {
        return Ok((request.clone(), MethodChange::Unchanged, Vec::new()));
    }
    let mut out = request.clone();
    let mut notes = Notes::default();
    let change = if out.names_transfer_encoding() {
        MethodChange::TokenOnly
    } else {
        match (carries(&old), carries(method)) {
            (Carries::Query, Carries::Body) => {
                query_to_body(&mut out, body_format, fix_length, &mut notes)?
            }
            (Carries::Body, Carries::Query) => body_to_query(&mut out, fix_length, &mut notes)?,
            _ => MethodChange::TokenOnly,
        }
    };
    let span = out
        .request_line()
        .map(|l| l.method)
        .ok_or(MethodError::NoRequestLine)?;
    out.replace_span(span, method)?;
    Ok((out, change, notes.0))
}

fn query_to_body(
    out: &mut HttpMessage,
    format: BodyFormat,
    fix_length: bool,
    notes: &mut Notes,
) -> Result<MethodChange, ConvertError> {
    let line = out.request_line().ok_or(MethodError::NoRequestLine)?;
    let (Some(delimiter), Some(query)) = (line.query_delimiter, line.query) else {
        return Ok(MethodChange::TokenOnly);
    };
    if query.is_empty() || !out.body().is_empty() {
        return Ok(MethodChange::TokenOnly);
    }
    let raw_query = out.span_bytes(query).to_vec();
    let (body, content_type) = if format == BodyFormat::Form {
        (raw_query, format.media_type().as_bytes().to_vec())
    } else {
        let fields = form::parse(&raw_query, notes);
        write(&fields, format, &ConvertOptions::default(), notes)?
    };
    // Tail first: the body and headers sit after the target.
    out.set_body(&body)?;
    set_single_header(out, "Content-Type", &content_type)?;
    if fix_length {
        set_single_header(out, "Content-Length", body.len().to_string().as_bytes())?;
    }
    out.replace_span(Span::new(delimiter.start, query.end), b"")?;
    Ok(MethodChange::QueryToBody)
}

fn body_to_query(
    out: &mut HttpMessage,
    fix_length: bool,
    notes: &mut Notes,
) -> Result<MethodChange, ConvertError> {
    if out.body().is_empty() {
        out.remove_header("content-type")?;
        if fix_length {
            out.remove_header("content-length")?;
        }
        return Ok(MethodChange::TokenOnly);
    }
    // A body none of the four formats hold (plain text, an encoded or
    // non-UTF-8 body, disagreeing types) stays where it is, as in K1.
    let format = match source_format(out) {
        Ok(f) => f,
        Err(
            ConvertError::UnsupportedSource(_)
            | ConvertError::Encoded(_)
            | ConvertError::Charset(_)
            | ConvertError::AmbiguousContentType,
        ) => return Ok(MethodChange::BodyKept),
        Err(e) => return Err(e),
    };
    let line = out.request_line().ok_or(MethodError::NoRequestLine)?;
    if line.fragment.is_some() {
        return Err(ConvertError::Fragment);
    }
    // The asterisk-form (`OPTIONS *`) takes no query.
    if line.target.is_some_and(|t| out.span_bytes(t) == b"*") {
        return Ok(MethodChange::BodyKept);
    }
    let at = match (line.query, line.query_delimiter, line.target) {
        (Some(q), ..) => (q.end, !q.is_empty() && !out.span_bytes(q).ends_with(b"&")),
        (None, Some(d), _) => (d.end, false),
        (None, None, Some(t)) => (t.end, false),
        (None, None, None) => return Err(MethodError::NoRequestLine.into()),
    };
    let has_delimiter = line.query_delimiter.is_some();
    let raw = encode_high(out.body());
    let query = if format == BodyFormat::Form && target_safe(&raw) {
        raw
    } else {
        let fields = read(out, format, notes)?;
        form::write(&fields)?
    };
    let mut add = Vec::with_capacity(query.len() + 1);
    if at.1 && !query.is_empty() {
        add.push(b'&');
    } else if !has_delimiter && !query.is_empty() {
        add.push(b'?');
    }
    add.extend_from_slice(&query);
    // Tail first, so the target's offset stays valid.
    out.set_body(b"")?;
    out.remove_header("content-type")?;
    if fix_length {
        out.remove_header("content-length")?;
    }
    out.replace_span(Span::empty(at.0), &add)?;
    Ok(MethodChange::BodyToQuery)
}
