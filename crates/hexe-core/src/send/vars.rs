//! The step variable namespace and `{{name}}` interpolation.
//!
//! Variables are raw byte values so a captured token that is not valid UTF-8
//! still substitutes byte-for-byte. The namespace seeds `target.*` for every
//! plan and grows as steps `capture` from their responses; `payload.*` is
//! seeded by the scanner layer (not this crate module) when it drives a check.

use std::collections::HashMap;

use crate::http::{HttpMessage, Span};
use crate::net::Target;

/// Longest a `{{…}}` name may be before the scan gives up on it (guards
/// against a stray `{{` in a body being treated as an open placeholder).
const MAX_NAME: usize = 128;

/// A map of step-variable names to their raw byte values.
#[derive(Debug, Clone, Default)]
pub struct Vars {
    map: HashMap<String, Vec<u8>>,
}

impl Vars {
    /// An empty namespace.
    pub fn new() -> Self {
        Self::default()
    }

    /// A namespace pre-seeded with `target.host`, `target.port`,
    /// `target.authority` and `target.origin`.
    pub fn for_target(target: &Target) -> Self {
        let mut v = Self::new();
        v.seed_target(target);
        v
    }

    /// (Re)binds the `target.*` names to `target`, keeping every other
    /// variable (a step with its own target, Q3).
    pub fn seed_target(&mut self, target: &Target) {
        self.set("target.host", target.host.clone().into_bytes());
        self.set("target.port", target.port.to_string().into_bytes());
        self.set("target.authority", target.authority().into_bytes());
        self.set("target.origin", target.to_string().into_bytes());
    }

    /// Binds `name` to `value` (overwriting any previous value).
    pub fn set(&mut self, name: impl Into<String>, value: impl Into<Vec<u8>>) {
        self.map.insert(name.into(), value.into());
    }

    /// Every name and value (unordered).
    pub fn iter(&self) -> impl Iterator<Item = (&str, &[u8])> {
        self.map.iter().map(|(k, v)| (k.as_str(), v.as_slice()))
    }

    /// The value bound to `name`, if any.
    pub fn get(&self, name: &str) -> Option<&[u8]> {
        self.map.get(name).map(Vec::as_slice)
    }

    /// Binds every name of `other` over this namespace's (a name in both
    /// takes `other`'s value).
    pub fn extend(&mut self, other: &Vars) {
        for (name, value) in &other.map {
            self.map.insert(name.clone(), value.clone());
        }
    }

    /// True once `name` is bound.
    pub fn contains(&self, name: &str) -> bool {
        self.map.contains_key(name)
    }

    /// Replaces every `{{name}}` in `input` with its bound value. An unknown
    /// or malformed placeholder is left untouched (so a literal `{{` in a body
    /// is preserved, and a check that forgot to capture sees its placeholder
    /// rather than an empty string). Names are trimmed of surrounding ASCII
    /// whitespace.
    pub fn interpolate(&self, input: &[u8]) -> Vec<u8> {
        // `head_end == 0`: no placeholder sits in a head, nothing is refused.
        self.interpolate_checked(input, 0).unwrap_or_default()
    }

    /// [`interpolate`](Self::interpolate), refusing (with the variable's
    /// name) a value holding `\r` or `\n` for a placeholder that starts
    /// before `head_end` — a captured value from a hostile response must not
    /// split a request line or a header into new ones (QA-1840). Substituted
    /// values are never re-scanned for placeholders.
    pub fn interpolate_checked(&self, input: &[u8], head_end: usize) -> Result<Vec<u8>, String> {
        let mut out = Vec::with_capacity(input.len());
        let mut i = 0;
        while i < input.len() {
            if input[i] == b'{' && input.get(i + 1) == Some(&b'{') {
                if let Some((name, after)) = parse_placeholder(&input[i + 2..]) {
                    if let Some(value) = self.get(name) {
                        if i < head_end && value.iter().any(|b| matches!(b, b'\r' | b'\n')) {
                            return Err(name.to_owned());
                        }
                        out.extend_from_slice(value);
                        i += 2 + after;
                        continue;
                    }
                    // Known syntax, unknown name: keep it verbatim.
                    out.extend_from_slice(&input[i..i + 2 + after]);
                    i += 2 + after;
                    continue;
                }
            }
            out.push(input[i]);
            i += 1;
        }
        Ok(out)
    }

    /// [`interpolate_checked`](Self::interpolate_checked) over a request:
    /// only the `{{name}}`s the user wrote
    /// ([`HttpMessage::variables`](crate::http::HttpMessage::variables)) are
    /// filled; every other byte, and what the user wrote around them, stays.
    pub fn fill_request(
        &self,
        request: &HttpMessage,
        head_end: usize,
    ) -> Result<HttpMessage, String> {
        let mut edits = Vec::new();
        if !request.typed_spans().is_empty() {
            for p in scan(request.as_bytes(), |at| request.is_typed(at), usize::MAX) {
                let Some(value) = self.get(p.name) else {
                    continue;
                };
                if p.span.start < head_end && value.iter().any(|b| matches!(b, b'\r' | b'\n')) {
                    return Err(p.name.to_owned());
                }
                edits.push((Span::new(p.span.start, p.span.end), value.to_vec()));
            }
        }
        let mut filled = request.clone();
        // In bounds and apart by construction.
        if !edits.is_empty() && filled.replace_spans(edits).is_err() {
            return Ok(request.clone());
        }
        Ok(filled)
    }
}

/// Most placeholders [`placeholders`] reports for one buffer.
pub const MAX_PLACEHOLDERS: usize = 1024;

/// One `{{name}}` placeholder found by [`placeholders`]: where it sits (the
/// braces included) and its trimmed name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placeholder<'a> {
    /// Byte range of `{{ … }}` in the buffer.
    pub span: std::ops::Range<usize>,
    /// The name, trimmed of surrounding ASCII whitespace (as substituted).
    pub name: &'a str,
}

/// Every `{{name}}` placeholder in `input` that [`Vars::interpolate`] would
/// substitute if `name` were bound, read by exactly its rule (one line, at
/// most 128 bytes, valid UTF-8, no nested `{{`), in order; at most
/// [`MAX_PLACEHOLDERS`]. Display only (the Recast editor's highlighting):
/// nothing here changes bytes.
pub fn placeholders(input: &[u8]) -> Vec<Placeholder<'_>> {
    scan(input, |_| true, MAX_PLACEHOLDERS)
}

/// The [`placeholders`] whose range (the braces included) `keep` accepts.
pub(crate) fn placeholders_where(
    input: &[u8],
    keep: impl Fn(&std::ops::Range<usize>) -> bool,
) -> Vec<Placeholder<'_>> {
    scan(input, keep, MAX_PLACEHOLDERS)
}

fn scan(
    input: &[u8],
    keep: impl Fn(&std::ops::Range<usize>) -> bool,
    max: usize,
) -> Vec<Placeholder<'_>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < input.len() && out.len() < max {
        if input[i] == b'{' && input[i + 1] == b'{' {
            if let Some((name, after)) = input.get(i + 2..).and_then(parse_placeholder) {
                let span = i..i + 2 + after;
                if keep(&span) {
                    out.push(Placeholder { span, name });
                }
                i += 2 + after;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// True for a name the engine seeds for every step (`target.host`, …).
pub fn is_seeded(name: &str) -> bool {
    matches!(
        name,
        "target.host" | "target.port" | "target.authority" | "target.origin"
    )
}

/// Parses `name}}…` at the start of `rest`, returning the trimmed name and the
/// number of bytes consumed up to and including the closing `}}`.
fn parse_placeholder(rest: &[u8]) -> Option<(&str, usize)> {
    let mut j = 0;
    while j + 1 < rest.len() && j <= MAX_NAME {
        if rest[j] == b'}' && rest[j + 1] == b'}' {
            let raw = std::str::from_utf8(&rest[..j]).ok()?;
            let name = raw.trim_matches(|c: char| c.is_ascii_whitespace());
            if name.is_empty() {
                return None;
            }
            return Some((name, j + 2));
        }
        // A nested `{{` or a newline means this was not a placeholder.
        if rest[j] == b'{' || rest[j] == b'\n' {
            return None;
        }
        j += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::Scheme;

    #[test]
    fn placeholders_follow_the_interpolation_rule() {
        let p = placeholders(b"a={{csrf}}&b={{ tok }}&c={{}}&d={{x\n}}&e={{a{{b}}");
        let got: Vec<(std::ops::Range<usize>, &str)> =
            p.iter().map(|p| (p.span.clone(), p.name)).collect();
        assert_eq!(got, vec![(2..10, "csrf"), (13..22, "tok"), (44..49, "b")]);
        // Unterminated, lone braces, too long, not UTF-8: none.
        assert!(placeholders(b"{{csrf").is_empty());
        assert!(placeholders(b"{").is_empty());
        assert!(placeholders(b"}}{{").is_empty());
        let long = format!("{{{{{}}}}}", "a".repeat(200));
        assert!(placeholders(long.as_bytes()).is_empty());
        assert!(placeholders(b"{{\xff\xfe}}").is_empty());
        // Hostile but valid names are reported as written (escaped by the UI).
        let p = placeholders("{{\u{202e}evil}} {{<b>}}".as_bytes());
        assert_eq!(p.len(), 2);
        assert_eq!(p[1].name, "<b>");
        // Bounded.
        let many = "{{a}}".repeat(MAX_PLACEHOLDERS + 10);
        assert_eq!(placeholders(many.as_bytes()).len(), MAX_PLACEHOLDERS);
        // What interpolation substitutes is what is found.
        let mut v = Vars::new();
        v.set("tok", b"X".to_vec());
        assert_eq!(v.interpolate(b"{{ tok }}"), b"X");
        assert!(is_seeded("target.host") && !is_seeded("target.x"));
    }

    #[test]
    fn interpolates_known_leaves_unknown() {
        let mut v = Vars::new();
        v.set("csrf", b"TOK123".to_vec());
        let out = v.interpolate(b"token={{csrf}} other={{missing}}");
        assert_eq!(out, b"token=TOK123 other={{missing}}");
    }

    #[test]
    fn trims_name_whitespace() {
        let mut v = Vars::new();
        v.set("a", b"X".to_vec());
        assert_eq!(v.interpolate(b"{{ a }}"), b"X");
    }

    #[test]
    fn preserves_stray_braces() {
        let v = Vars::new();
        assert_eq!(v.interpolate(b"{ not }} {{"), b"{ not }} {{");
        assert_eq!(v.interpolate(b"{{un\nclosed}}"), b"{{un\nclosed}}");
    }

    #[test]
    fn binary_values_substitute_raw() {
        let mut v = Vars::new();
        v.set("b", vec![0xff, 0x00, 0xfe]);
        assert_eq!(
            v.interpolate(b"x{{b}}y"),
            vec![b'x', 0xff, 0x00, 0xfe, b'y']
        );
    }

    #[test]
    fn target_namespace_is_seeded() {
        let t = Target::new(Scheme::Https, "api.example", 8443);
        let v = Vars::for_target(&t);
        assert_eq!(v.get("target.host"), Some(&b"api.example"[..]));
        assert_eq!(v.get("target.port"), Some(&b"8443"[..]));
        assert_eq!(v.get("target.authority"), Some(&b"api.example:8443"[..]));
        assert_eq!(
            v.get("target.origin"),
            Some(&b"https://api.example:8443"[..])
        );
    }
}
