//! API descriptions (OPENAPI): an OpenAPI 3.x or Swagger 2.0 file, in JSON
//! or YAML, as a list of operations with a ready example request each.
//!
//! This module only reads. It opens no file and sends nothing; a `$ref`
//! that leaves the file is never fetched, only counted. What it returns is
//! filed as discovered URLs of the asset store
//! ([`crate::assets::AssetStore::import_api`]), so there is no second list
//! of endpoints.
//!
//! The file is hostile input. Size, values, depth, operations, path length,
//! parameters, the work spent on `$ref`s and examples and the text kept for
//! all operations together are bounded (the `MAX_*` constants here and in
//! [`example`]),
//! a `$ref` cycle ends where it closes, and every part of a request built
//! from it is encoded or checked, so no value can add a header line
//! ([`request`]). Titles and summaries are the file's words: untrusted text
//! for whoever draws them.

mod example;
pub mod request;
mod yaml;

#[cfg(test)]
mod tests;

use std::collections::HashSet;

use serde_json::Value;

use example::{Samples, Spent};
pub use request::{build, has_placeholder, Built, Sketch};

/// Largest file read.
pub const MAX_FILE: usize = 16 * 1024 * 1024;
/// Most values (objects, lists, scalars) in a file, aliases expanded.
pub const MAX_NODES: usize = 2_000_000;
/// Deepest nesting of a file.
pub const MAX_DEPTH: usize = 120;
/// Most operations taken from one file.
pub const MAX_OPERATIONS: usize = 5_000;
/// Longest path of an operation: no longer URL is stored or sent.
pub const MAX_PATH: usize = crate::assets::validate::MAX_URL;
/// Most servers offered.
pub const MAX_SERVERS: usize = 20;
/// Longest title, version or summary kept, in characters.
const MAX_LABEL: usize = 160;
/// Text looked at for a label: it may be shared by every operation.
const MAX_LABEL_LOOK: usize = 8 * MAX_LABEL;
/// Most parameters of one operation, the path item's included.
const MAX_PARAMS: usize = 100;
/// Longest server address read.
const MAX_SERVER: usize = 2_048;

/// Why a file is not an API description hexe can use.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ApiSpecError {
    /// Over [`MAX_FILE`].
    #[error("the file is larger than {} MiB", MAX_FILE / (1024 * 1024))]
    TooLarge,
    /// Neither UTF-8 nor UTF-16.
    #[error("the file is not text")]
    NotText,
    /// Nothing in it.
    #[error("the file is empty")]
    Empty,
    /// Neither JSON nor YAML; the parser's own words.
    #[error("not valid JSON or YAML: {0}")]
    Syntax(String),
    /// Over [`MAX_NODES`] (an alias bomb ends here).
    #[error("the file expands to too many values")]
    TooManyValues,
    /// Over [`MAX_DEPTH`].
    #[error("the file is nested too deeply")]
    TooDeep,
    /// JSON or YAML without an `openapi` or `swagger` version.
    #[error("not an OpenAPI or Swagger description")]
    NotADescription,
    /// A version hexe does not read (Swagger 1.x).
    #[error("version {0} is not supported (OpenAPI 3.x or Swagger 2.0)")]
    Version(String),
    /// No operation that could be used.
    #[error("the description lists no operations")]
    NoOperations,
}

/// What the reader left out or could not follow.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Notes {
    /// Distinct `$ref`s to another file or address; never fetched.
    pub remote_refs: usize,
    /// Distinct `$ref`s that point at nothing.
    pub broken_refs: usize,
    /// Operations over [`MAX_OPERATIONS`].
    pub over_cap: usize,
    /// Operations whose path does not start with `/`, or that repeat one.
    pub unusable: usize,
    /// Operations whose path is over [`MAX_PATH`].
    pub long_paths: usize,
    /// Paths whose `$ref` was not followed for want of budget: their
    /// operations are missing.
    pub items_left_out: usize,
    /// Operations that name servers of their own (the chosen address is
    /// used for them too).
    pub own_servers: usize,
    /// Example bodies left out for their size.
    pub bodies_left_out: usize,
    /// Parameters left out for their number or size.
    pub params_left_out: usize,
    /// An example was cut short, or the work budget ran out and the later
    /// ones are thin.
    pub incomplete: bool,
}

/// One operation of a description.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Operation {
    /// The method, in capitals.
    pub method: &'static str,
    /// The path, starting with `/`, its `{parameters}` in place and every
    /// other byte that a URL cannot hold percent-encoded.
    pub path: String,
    /// The file's one-line summary (untrusted), or empty.
    pub summary: String,
    /// The values its request opens with.
    pub sketch: Sketch,
}

/// A description that was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiDescription {
    /// The API's title (untrusted), or empty.
    pub title: String,
    /// The API's own version (untrusted), or empty.
    pub version: String,
    /// `OpenAPI 3.1.0`, `Swagger 2.0`.
    pub format: String,
    /// The server addresses the file gives, variables filled with their
    /// defaults. They may be relative (`/v1`), or still hold a `{variable}`
    /// without a default.
    pub servers: Vec<String>,
    /// The operations, in file order.
    pub operations: Vec<Operation>,
    /// What was left out.
    pub notes: Notes,
}

/// The methods an operation can have, as the file spells them.
const METHODS: [(&str, &str); 8] = [
    ("get", "GET"),
    ("post", "POST"),
    ("put", "PUT"),
    ("patch", "PATCH"),
    ("delete", "DELETE"),
    ("head", "HEAD"),
    ("options", "OPTIONS"),
    ("trace", "TRACE"),
];

/// Reads `bytes` as an API description. Blocking (up to a few seconds for
/// the largest file): run it off the UI thread.
pub fn parse(bytes: &[u8]) -> Result<ApiDescription, ApiSpecError> {
    if bytes.len() > MAX_FILE {
        return Err(ApiSpecError::TooLarge);
    }
    let text = text_of(bytes)?;
    // A panic of the YAML parser on a crafted file costs this import, not
    // the session.
    let root = crate::contain::contained(|| value_of(&text))
        .unwrap_or_else(|m| Err(ApiSpecError::Syntax(m)))?;
    describe(&root)
}

fn text_of(bytes: &[u8]) -> Result<String, ApiSpecError> {
    use crate::assets::sniff::{decode_utf16, text_encoding, Encoding};
    let text = match text_encoding(bytes) {
        Encoding::Utf16 { big_endian } => decode_utf16(bytes, big_endian),
        _ => std::str::from_utf8(bytes).ok().map(str::to_owned),
    }
    .ok_or(ApiSpecError::NotText)?;
    let text = text.trim_start_matches('\u{feff}');
    if text.trim().is_empty() {
        return Err(ApiSpecError::Empty);
    }
    Ok(text.to_owned())
}

fn value_of(text: &str) -> Result<Value, ApiSpecError> {
    if !text.trim_start().starts_with('{') {
        return yaml::parse(text);
    }
    // serde_json bounds the depth itself; the values are bounded by what can
    // separate them, before any of them is built. An object counts twice: it
    // takes more memory than any other value.
    let values: usize = text
        .bytes()
        .map(|b| match b {
            b',' | b'[' => 1,
            b'{' => 2,
            _ => 0,
        })
        .sum();
    if values > MAX_NODES {
        return Err(ApiSpecError::TooManyValues);
    }
    serde_json::from_str(text).or_else(|json| {
        // `{a: 1}` is YAML; for anything else the JSON error is the useful one.
        yaml::parse(text).map_err(|e| match e {
            ApiSpecError::Syntax(_) => ApiSpecError::Syntax(json.to_string()),
            other => other,
        })
    })
}

/// A file's text as one clean line of at most [`MAX_LABEL`] characters.
fn label(v: Option<&Value>) -> String {
    let text = match v {
        Some(Value::String(s)) => s.as_str(),
        Some(Value::Number(n)) => return n.to_string(),
        _ => return String::new(),
    };
    let end = text.char_indices().nth(MAX_LABEL_LOOK);
    let text = end.and_then(|(i, _)| text.get(..i)).unwrap_or(text);
    let mut out = String::new();
    for word in text.split(|c: char| c.is_whitespace() || c.is_control()) {
        if word.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        let room = MAX_LABEL.saturating_sub(out.chars().count());
        out.extend(word.chars().take(room));
        if room == 0 {
            break;
        }
    }
    out.trim_end().to_owned()
}

fn describe(root: &Value) -> Result<ApiDescription, ApiSpecError> {
    let (d, spent) = read(root)?;
    tracing::debug!(
        operations = d.operations.len(),
        steps = spent.steps,
        kept = spent.kept,
        "API description read"
    );
    Ok(d)
}

/// The description, and what reading it cost.
fn read(root: &Value) -> Result<(ApiDescription, Spent), ApiSpecError> {
    let word = |k: &str| match root.get(k) {
        // `swagger: 2.0` is a number in YAML.
        Some(Value::Number(n)) => Some(n.to_string()),
        Some(Value::String(_)) => Some(label(root.get(k))),
        _ => None,
    };
    let (v2, format) = match (word("openapi"), word("swagger")) {
        (Some(v), _) if v.starts_with("3.") => (false, format!("OpenAPI {v}")),
        (None, Some(v)) if v.starts_with("2.") => (true, format!("Swagger {v}")),
        (Some(v), _) | (None, Some(v)) => return Err(ApiSpecError::Version(v)),
        (None, None) => return Err(ApiSpecError::NotADescription),
    };
    let mut notes = Notes::default();
    let mut samples = Samples::new(root, v2);
    let mut operations = Vec::new();
    let mut seen: HashSet<(&'static str, String)> = HashSet::new();
    for (path, item) in root
        .get("paths")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        if path.starts_with("x-") {
            continue;
        }
        let Some(item) = samples.path_item(item) else {
            continue;
        };
        // Once for all methods, and not at all when it is too long as it is.
        let long = path.len() > MAX_PATH;
        let clean = (!long).then(|| request::clean_path(path)).flatten();
        for (key, method) in METHODS {
            let Some(op) = item.get(key).filter(|o| o.is_object()) else {
                continue;
            };
            // Escapes make it longer.
            if long || clean.as_ref().is_some_and(|p| p.len() > MAX_PATH) {
                notes.long_paths += 1;
                continue;
            }
            let Some(path) = clean.clone() else {
                notes.unusable += 1;
                continue;
            };
            if operations.len() >= MAX_OPERATIONS {
                notes.over_cap += 1;
                continue;
            }
            if !seen.insert((method, path.clone())) {
                notes.unusable += 1;
                continue;
            }
            if op.get("servers").or_else(|| item.get("servers")).is_some() {
                notes.own_servers += 1;
            }
            let summary = label(op.get("summary").or_else(|| op.get("operationId")));
            samples.keep_always(path.len() + summary.len());
            let sketch = samples.sketch(&path, item, op);
            operations.push(Operation {
                method,
                path,
                summary,
                sketch,
            });
        }
    }
    if operations.is_empty() {
        return Err(ApiSpecError::NoOperations);
    }
    samples.note(&mut notes);
    let info = root.get("info");
    let description = ApiDescription {
        title: label(info.and_then(|i| i.get("title"))),
        version: label(info.and_then(|i| i.get("version"))),
        format,
        servers: if v2 {
            servers_v2(root)
        } else {
            servers_v3(root)
        },
        operations,
        notes,
    };
    Ok((description, samples.spent()))
}

/// A server address worth offering: one short line without spaces.
fn server_text(s: &str) -> Option<String> {
    let s = s.trim();
    (!s.is_empty()
        && s.len() <= MAX_SERVER
        && !s.chars().any(|c| c.is_control() || c.is_whitespace()))
    .then(|| s.to_owned())
}

fn servers_v3(root: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let list = root.get("servers").and_then(Value::as_array);
    for s in list.into_iter().flatten().take(MAX_SERVERS) {
        let Some(mut url) = s.get("url").and_then(Value::as_str).and_then(server_text) else {
            continue;
        };
        let vars = s.get("variables").and_then(Value::as_object);
        for (name, var) in vars.into_iter().flatten().take(MAX_SERVERS) {
            let value = var
                .get("default")
                .or_else(|| var.get("enum").and_then(|e| e.get(0)))
                .and_then(example::scalar_text);
            if let Some(value) = value {
                // Bounded: a value that grows the address past the limit
                // drops it below.
                if value.len() <= MAX_SERVER && url.len() <= MAX_SERVER {
                    url = url.replacen(&format!("{{{name}}}"), &value, 4);
                }
            }
        }
        if let Some(url) = server_text(&url) {
            if !out.contains(&url) {
                out.push(url);
            }
        }
    }
    out
}

fn servers_v2(root: &Value) -> Vec<String> {
    let text = |k: &str| root.get(k).and_then(Value::as_str).and_then(server_text);
    let base = text("basePath").unwrap_or_default();
    let Some(host) = text("host") else {
        return server_text(&base).into_iter().collect();
    };
    let mut schemes: Vec<&str> = root
        .get("schemes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|s| matches!(*s, "http" | "https"))
        .take(4)
        .collect();
    if schemes.is_empty() {
        schemes = vec!["https", "http"];
    }
    let slash = if base.is_empty() || base.starts_with('/') {
        ""
    } else {
        "/"
    };
    let mut out: Vec<String> = Vec::new();
    for s in schemes {
        let url = format!("{s}://{host}{slash}{base}");
        if !out.contains(&url) {
            out.push(url);
        }
    }
    out
}

/// The addresses to offer for `servers`, best first. `served_from` is the
/// URL the description was read from, if it came from traffic: that origin
/// answers for sure, so it comes first with the base path the file gives,
/// and relative addresses resolve against it. Without it a relative address
/// is returned as `https://` plus its path, for the user to add the host.
pub fn server_choices(servers: &[String], served_from: Option<&str>) -> Vec<String> {
    let from = served_from.and_then(|u| crate::assets::validate::http_url(u).ok());
    let origin = from.as_ref().map(|u| {
        let whole = u.to_string();
        let cut = whole.len().saturating_sub(u.target.len());
        whole.get(..cut).unwrap_or_default().to_owned()
    });
    let mut out: Vec<String> = Vec::new();
    let mut push = |s: String| {
        let s = s.trim_end_matches('/').to_owned();
        if !out.contains(&s) {
            out.push(s);
        }
    };
    let path_of = |s: &str| -> String {
        match s.split_once("://") {
            Some((_, rest)) => rest
                .find('/')
                .and_then(|i| rest.get(i..))
                .unwrap_or("")
                .to_owned(),
            None => s.to_owned(),
        }
    };
    if let (Some(o), Some(u)) = (&origin, &from) {
        let first = servers.first().map(|s| path_of(s)).unwrap_or_default();
        push(join(o, &u.target, &first));
    }
    for s in servers {
        if let Some(rest) = s.strip_prefix("//") {
            push(format!("https://{rest}"));
        } else if s.contains("://") {
            push(s.clone());
        } else {
            match (&origin, &from) {
                (Some(o), Some(u)) => push(join(o, &u.target, s)),
                _ => push(format!("https://{}", join("", "/", s))),
            }
        }
    }
    out
}

/// `reference` (a path) against a document at `at` on `origin`.
fn join(origin: &str, at: &str, reference: &str) -> String {
    if reference.is_empty() || reference.starts_with('/') {
        return format!("{origin}{reference}");
    }
    let at = at.split('?').next().unwrap_or_default();
    let mut parts: Vec<&str> = at.split('/').collect();
    parts.pop();
    for seg in reference.split('/') {
        match seg {
            "." => {}
            ".." => {
                if parts.len() > 1 {
                    parts.pop();
                }
            }
            s => parts.push(s),
        }
    }
    format!("{origin}{}", parts.join("/"))
}
