//! Scan-time check parameters (SC5.a, ideas E7): values a check asks for
//! when it is started (`[check.params.<name>]`), read in its payloads,
//! template steps and rewrites as `{{params.<name>}}`. The insertion dropdown
//! opens a short form for them; the Apprentice passes them with `run_check`.
//!
//! The runner refuses a run whose required parameter has no value before
//! anything is sent ([`ScanError::MissingParams`](super::ScanError)); an empty
//! value is no value. A value that is an absolute `http(s)` URL must be in
//! scope (and on the scanned origin) or the run is refused before any send.
//! A value with a line break never splits a request head: the step that
//! would carry it in its head is not sent.

use std::collections::BTreeMap;

/// The longest value one parameter may carry, in bytes (the params form and
/// the Apprentice refuse longer values; the runner refuses them too).
pub const MAX_PARAM_BYTES: usize = 2048;

/// The most parameters one check may declare.
pub const MAX_PARAMS: usize = 16;

/// The values given for a check's parameters at scan time, by name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckParams {
    values: BTreeMap<String, Vec<u8>>,
}

impl CheckParams {
    /// No values.
    pub fn new() -> Self {
        Self::default()
    }

    /// These values plus `name = value`.
    #[must_use]
    pub fn with(mut self, name: impl Into<String>, value: impl Into<Vec<u8>>) -> Self {
        self.set(name, value);
        self
    }

    /// Sets `name = value` (replacing an earlier value).
    pub fn set(&mut self, name: impl Into<String>, value: impl Into<Vec<u8>>) {
        self.values.insert(name.into(), value.into());
    }

    /// Removes `name`'s value.
    pub fn remove(&mut self, name: &str) {
        self.values.remove(name);
    }

    /// The value given for `name`, if any.
    pub fn get(&self, name: &str) -> Option<&[u8]> {
        self.values.get(name).map(Vec::as_slice)
    }

    /// True when no value is given.
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// How many values are given.
    pub fn len(&self) -> usize {
        self.values.len()
    }

    /// The given values in name order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &[u8])> {
        self.values.iter().map(|(k, v)| (k.as_str(), v.as_slice()))
    }

    /// The values a run uses for `specs`: each declared parameter's given
    /// value when it is non-empty, else its default (when it has one).
    /// Values for undeclared names are dropped.
    pub fn effective(&self, specs: &[ParamSpec]) -> CheckParams {
        let mut out = CheckParams::new();
        for spec in specs {
            match self.get(&spec.name).filter(|v| !v.is_empty()) {
                Some(v) => out.set(spec.name.clone(), v.to_vec()),
                None => {
                    if let Some(d) = spec.default.as_deref().filter(|d| !d.is_empty()) {
                        out.set(spec.name.clone(), d.as_bytes().to_vec());
                    }
                }
            }
        }
        out
    }
}

/// One declared parameter (`[check.params.<name>]`), as the params form and
/// the Apprentice see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamSpec {
    /// The name payloads and steps read as `{{params.<name>}}`.
    pub name: String,
    /// The form label (defaults to the name).
    pub label: String,
    /// A run without a value (and without a default) is refused before any
    /// send.
    pub required: bool,
    /// The value used when none is given.
    pub default: Option<String>,
    /// The value is a secret (a token, a password): masked in the form, the
    /// Ran card and the Apprentice's card, never remembered and never kept
    /// with a scan task.
    pub secret: bool,
}

/// Why a parameter value is refused (the params form shows these words
/// under the field; the engine and the Apprentice refuse with them too).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParamProblem {
    /// Required and empty.
    Required,
    /// Contains CR, LF or NUL.
    LineBreak,
    /// Longer than [`MAX_PARAM_BYTES`].
    TooLong,
    /// Starts with `http://` or `https://` but does not parse.
    NotAUrl,
}

impl ParamProblem {
    /// The lowercase message shown under a field.
    pub fn message(&self) -> String {
        match self {
            Self::Required => "required".to_owned(),
            Self::LineBreak => "no line breaks · a value cannot add a header line".to_owned(),
            Self::TooLong => format!("too long · {MAX_PARAM_BYTES} bytes at most"),
            Self::NotAUrl => "not a URL".to_owned(),
        }
    }
}

/// Name fragments that make a parameter a secret whatever its
/// `secret` flag says (QA-2649: fail safe).
pub const SECRET_NAME_PARTS: [&str; 8] = [
    "token", "password", "passwd", "secret", "key", "auth", "cookie", "session",
];

/// True when a parameter named `name` is masked by its name alone (any of
/// [`SECRET_NAME_PARTS`], case-insensitive): `api_key`, `X-Auth`, …
pub fn secret_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    SECRET_NAME_PARTS.iter().any(|p| lower.contains(p))
}

/// True when `value` reads as an absolute `http(s)` URL or a
/// scheme-relative `//host…` one, leading whitespace ignored (the scope
/// rule applies to it).
pub fn looks_like_url(value: &[u8]) -> bool {
    let start = value
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(value.len());
    let lower = value
        .get(start..)
        .unwrap_or_default()
        .iter()
        .take(8)
        .map(u8::to_ascii_lowercase)
        .collect::<Vec<u8>>();
    lower.starts_with(b"http://") || lower.starts_with(b"https://") || lower.starts_with(b"//")
}

/// A URL-looking value as an absolute URL to parse and scope-check: trimmed,
/// and a scheme-relative `//host…` given `scheme` (the scanned target's).
pub fn absolute_url(value: &[u8], scheme: &str) -> String {
    let text = String::from_utf8_lossy(value);
    let text = text.trim();
    match text.strip_prefix("//") {
        Some(rest) => format!("{scheme}://{rest}"),
        None => text.to_owned(),
    }
}

/// The scope-independent problem with one value for `spec`, if any (the
/// scope state of a URL value is the caller's: it needs the project scope).
pub fn value_problem(spec: &ParamSpec, value: &[u8]) -> Option<ParamProblem> {
    if value.is_empty() {
        let has_default = spec.default.as_deref().is_some_and(|d| !d.is_empty());
        return (spec.required && !has_default).then_some(ParamProblem::Required);
    }
    if value.iter().any(|b| matches!(b, b'\r' | b'\n' | 0)) {
        return Some(ParamProblem::LineBreak);
    }
    if value.len() > MAX_PARAM_BYTES {
        return Some(ParamProblem::TooLong);
    }
    if looks_like_url(value) {
        let text = absolute_url(value, "http");
        if crate::scope::UrlParts::parse(&text).is_none_or(|u| u.host.is_empty()) {
            return Some(ParamProblem::NotAUrl);
        }
    }
    None
}

/// The `{{params.<name>}}` names `text` reads.
pub(super) fn referenced(text: &[u8]) -> Vec<String> {
    crate::send::placeholders(text)
        .into_iter()
        .filter_map(|p| p.name.strip_prefix("params.").map(str::to_owned))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(required: bool, default: Option<&str>) -> ParamSpec {
        ParamSpec {
            name: "read_url".into(),
            label: "Read URL".into(),
            required,
            default: default.map(str::to_owned),
            secret: false,
        }
    }

    #[test]
    fn effective_prefers_a_given_value_then_the_default() {
        let specs = [spec(true, None), {
            let mut s = spec(false, Some("DEF"));
            s.name = "marker".into();
            s
        }];
        let given = CheckParams::new()
            .with("read_url", "/w")
            .with("marker", "")
            .with("other", "x");
        let eff = given.effective(&specs);
        assert_eq!(eff.get("read_url"), Some(&b"/w"[..]));
        assert_eq!(eff.get("marker"), Some(&b"DEF"[..]));
        assert_eq!(eff.get("other"), None);
    }

    #[test]
    fn problems_are_named() {
        assert_eq!(
            value_problem(&spec(true, None), b""),
            Some(ParamProblem::Required)
        );
        assert_eq!(value_problem(&spec(true, Some("d")), b""), None);
        assert_eq!(value_problem(&spec(false, None), b""), None);
        assert_eq!(
            value_problem(&spec(false, None), b"a\r\nb"),
            Some(ParamProblem::LineBreak)
        );
        assert_eq!(
            value_problem(&spec(false, None), &[b'a'; MAX_PARAM_BYTES + 1]),
            Some(ParamProblem::TooLong)
        );
        assert_eq!(
            value_problem(&spec(false, None), b"http://"),
            Some(ParamProblem::NotAUrl)
        );
        assert_eq!(value_problem(&spec(false, None), b"http://h.test/p"), None);
        assert!(ParamProblem::TooLong.message().contains("2048"));
    }

    #[test]
    fn references_are_found() {
        assert_eq!(
            referenced(b"GET {{params.read_url}} {{nonce}} {{params.x}}"),
            ["read_url", "x"]
        );
    }
}
