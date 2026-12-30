//! The request an operation opens with: fresh bytes from a [`Sketch`].
//!
//! Every value comes from the file, so each one is made safe where it is
//! written: path and query values are percent-encoded, a header needs a
//! token as its name and a value without control characters, framing headers
//! are never the file's, a `{{name}}` of the file cannot reach a project
//! variable when the request is cast, and `Content-Length` is counted from the body that
//! is really there.

use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::http::HttpMessage;
use crate::insertion::{discover, Context};
use crate::recast::template::UrlSpot;

/// Most insertion points offered with a request.
const MAX_POINTS: usize = 100;
/// Headers the file cannot set: they frame or route the message.
const NOT_FROM_FILE: [&str; 9] = [
    "host",
    "content-length",
    "transfer-encoding",
    "connection",
    "te",
    "trailer",
    "upgrade",
    "expect",
    "keep-alive",
];
/// Every placeholder credential ends with this.
pub(super) const PLACEHOLDER: &str = "_HERE";

/// Whether a built request still holds a placeholder credential.
pub fn has_placeholder(raw: &[u8]) -> bool {
    let p = PLACEHOLDER.as_bytes();
    raw.windows(p.len()).any(|w| w == p)
}

/// The values of an operation's example request, as they are before any
/// encoding.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sketch {
    /// One value per `{parameter}` of the path, in order.
    pub path: Vec<String>,
    /// Query parameters.
    pub query: Vec<(String, String)>,
    /// Headers, `Content-Type` and `Cookie` included.
    pub headers: Vec<(String, String)>,
    /// The body, if the operation takes one.
    pub body: Option<String>,
}

/// A request that was built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Built {
    /// The request.
    pub request: HttpMessage,
    /// Its path parameters, query values and body values, in order and
    /// apart: what Ritual can take as positions.
    pub points: Vec<Range<usize>>,
}

/// `path` as a request target that keeps its `{parameters}`, or `None` when
/// it does not start with `/`. A fragment is dropped.
pub(super) fn clean_path(path: &str) -> Option<String> {
    let path = path.split('#').next().unwrap_or_default();
    if !path.starts_with('/') {
        return None;
    }
    let mut out = String::with_capacity(path.len());
    for b in path.bytes() {
        match b {
            b'"' | b'<' | b'>' | b'\\' | b'^' | b'`' | b'|' => escape(b, &mut out),
            0x21..=0x7e => out.push(char::from(b)),
            _ => escape(b, &mut out),
        }
    }
    Some(out)
}

fn escape(b: u8, out: &mut String) {
    const HEX: [char; 16] = [
        '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', 'A', 'B', 'C', 'D', 'E', 'F',
    ];
    out.push('%');
    out.extend(HEX.get(usize::from(b >> 4)));
    out.extend(HEX.get(usize::from(b & 15)));
}

/// `s` with everything but unreserved characters percent-encoded.
pub(super) fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(char::from(b));
        } else {
            escape(b, &mut out);
        }
    }
    out
}

/// The `{…}` spans of a path (braces included).
pub(super) fn parameters(path: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut open = None;
    for (i, b) in path.bytes().enumerate() {
        match b {
            b'{' => open = Some(i),
            b'}' => {
                if let Some(start) = open.take() {
                    out.push(start..i + 1);
                }
            }
            _ => {}
        }
    }
    out
}

/// Whether a path still has a `{parameter}`: no request can go there as is.
pub fn is_templated(url: &str) -> bool {
    !parameters(url).is_empty()
}

/// Whether `name` can be a header the file sets.
pub(super) fn header_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 256
        && name.bytes().all(crate::recast::template::is_tchar)
        && !NOT_FROM_FILE.iter().any(|h| name.eq_ignore_ascii_case(h))
}

/// Path text between parameters: a brace that opens none is encoded.
fn literal(s: &str, out: &mut Vec<u8>) {
    for b in s.bytes() {
        match b {
            b'{' => out.extend_from_slice(b"%7B"),
            b'}' => out.extend_from_slice(b"%7D"),
            b => out.push(b),
        }
    }
}

/// `s` without `{{`, which hexe would fill with a project variable when the
/// request is cast ([`crate::vars`]): a file must not be able to ask for
/// one. The second brace of a pair is written as `instead`.
fn no_variables(s: &str, instead: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut open = false;
    for c in s.chars() {
        if c == '{' && open {
            out.push_str(instead);
        } else {
            out.push(c);
        }
        open = c == '{';
    }
    out
}

/// Builds the request of `method` for `spot` from `sketch`. A method that is
/// not a token becomes `GET`. Sends nothing.
pub fn build(method: &str, spot: &UrlSpot, sketch: &Sketch) -> Built {
    let method = if !method.is_empty()
        && method.len() <= 32
        && method.bytes().all(crate::recast::template::is_tchar)
    {
        method
    } else {
        "GET"
    };
    let mut out = format!("{method} ").into_bytes();
    let mut points: Vec<Range<usize>> = Vec::new();
    let mut at = 0;
    for (i, p) in parameters(&spot.path).into_iter().enumerate() {
        literal(spot.path.get(at..p.start).unwrap_or_default(), &mut out);
        let value = sketch.path.get(i).map(|v| encode(v)).unwrap_or_default();
        let value = if value.is_empty() { "1" } else { &value };
        let start = out.len();
        out.extend_from_slice(value.as_bytes());
        points.push(start..out.len());
        at = p.end;
    }
    literal(spot.path.get(at..).unwrap_or_default(), &mut out);
    for (i, (name, value)) in sketch.query.iter().enumerate() {
        let first = i == 0 && !spot.path.contains('?');
        out.push(if first { b'?' } else { b'&' });
        out.extend_from_slice(encode(name).as_bytes());
        out.push(b'=');
        out.extend_from_slice(encode(value).as_bytes());
    }
    out.extend_from_slice(format!(" HTTP/1.1\r\nHost: {}\r\n", spot.authority()).as_bytes());
    for (name, value) in &sketch.headers {
        if !header_name(name) {
            continue;
        }
        let value: String = value.chars().filter(|c| !c.is_control()).collect();
        let value = no_variables(value.trim(), " {");
        out.extend_from_slice(format!("{name}: {value}\r\n").as_bytes());
    }
    let json = sketch.headers.iter().any(|(n, v)| {
        n.eq_ignore_ascii_case("content-type") && v.to_ascii_lowercase().contains("json")
    });
    let escaped = if json { "\\u007b" } else { " {" };
    let body = sketch.body.as_deref().map(|b| no_variables(b, escaped));
    let body = body.as_deref();
    if body.is_some() || matches!(method, "POST" | "PUT" | "PATCH") {
        let len = body.map_or(0, str::len);
        out.extend_from_slice(format!("Content-Length: {len}\r\n").as_bytes());
    }
    out.extend_from_slice(b"\r\n");
    out.extend_from_slice(body.unwrap_or_default().as_bytes());
    let request = HttpMessage::request(out);
    for p in discover(&request).points {
        let wanted = matches!(
            p.context,
            Context::ParamValue
                | Context::BodyFormValue
                | Context::BodyMultipartValue
                | Context::BodyJsonValue(_)
        );
        let range = p.span.start..p.span.end;
        let bytes = request.as_bytes().get(range.clone()).unwrap_or_default();
        if wanted
            && !bytes.is_empty()
            && !bytes.ends_with(PLACEHOLDER.as_bytes())
            && points.last().is_none_or(|l| l.end < range.start)
        {
            points.push(range);
        }
    }
    points.truncate(MAX_POINTS);
    Built { request, points }
}
