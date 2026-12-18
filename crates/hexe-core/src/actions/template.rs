//! Argument templates: one template element is exactly one argv element.
//!
//! An element is literal text with `{placeholder}`s in it
//! (`{scheme}://{host}:{port}/FUZZ`). `{{` and `}}` stand for literal
//! braces. Parsing refuses unknown placeholders, unterminated braces,
//! control characters and two placeholders with nothing between them
//! (`{host}{port}`: the boundary between two values would be the values'
//! to choose; `{origin}{path}` is the one pair allowed, `{path}` starting
//! with `/`). Rendering never splits or adds elements: whatever the
//! values are, element *n* of the template is argv entry *n*.

use std::fmt;

/// A credential field (S6): the picked [`crate::creds::CredentialRef`]'s.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CredField {
    /// `{creds.user}`.
    User,
    /// `{creds.password}`: the secret itself in argv; refused unless the
    /// action sets `secret_in_argv = true` (design §6).
    Password,
    /// `{creds.domain}`.
    Domain,
    /// `{creds.file}`: a 0600 file holding the secret.
    File,
}

/// A value a template can ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Placeholder {
    /// `{host}`: the host's validated name, else its IP.
    Host,
    /// `{ip}`: the address connected to.
    Ip,
    /// `{port}`: the service's port.
    Port,
    /// `{scheme}`: `https` on TLS services, else `http`.
    Scheme,
    /// `{origin}`: `{scheme}://{host}` plus `:{port}` unless it is the
    /// scheme's default (80 for http, 443 for https), so a `Host` header
    /// built from it never carries `:443` (L5).
    Origin,
    /// `{path}`: the folder a run starts in, `/` by default; `Run again
    /// from here…` on a found URL sets its folder (playtest F3). Starts
    /// and ends with `/` ([`super::valid_run_path`]), so `{origin}{path}`
    /// is a URL on the same origin.
    Path,
    /// `{wordlist}`: the path of the action's named wordlist.
    Wordlist,
    /// `{output_file}`: kept literal; the job manager puts a path in the
    /// job's private directory there (S4).
    OutputFile,
    /// `{creds.*}` (S6).
    Creds(CredField),
}

impl Placeholder {
    /// Every placeholder, for docs and error messages.
    pub const ALL: [Placeholder; 12] = [
        Self::Host,
        Self::Ip,
        Self::Port,
        Self::Scheme,
        Self::Origin,
        Self::Path,
        Self::Wordlist,
        Self::OutputFile,
        Self::Creds(CredField::User),
        Self::Creds(CredField::Password),
        Self::Creds(CredField::Domain),
        Self::Creds(CredField::File),
    ];

    /// The name between the braces.
    pub fn name(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::Ip => "ip",
            Self::Port => "port",
            Self::Scheme => "scheme",
            Self::Origin => "origin",
            Self::Path => "path",
            Self::Wordlist => "wordlist",
            Self::OutputFile => "output_file",
            Self::Creds(CredField::User) => "creds.user",
            Self::Creds(CredField::Password) => "creds.password",
            Self::Creds(CredField::Domain) => "creds.domain",
            Self::Creds(CredField::File) => "creds.file",
        }
    }

    /// Inverse of [`Self::name`].
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.name() == name)
    }
}

impl fmt::Display for Placeholder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{{{}}}", self.name())
    }
}

/// A piece of one element.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Part {
    /// Literal text.
    Lit(String),
    /// A value.
    Value(Placeholder),
}

/// One template element: the parts of exactly one argv entry.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Element {
    parts: Vec<Part>,
}

/// Why an element does not parse. `offset` is the byte offset in the
/// element text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateError {
    /// Byte offset in the element.
    pub offset: usize,
    /// What is wrong.
    pub message: String,
}

/// Longest template element (bytes).
pub const MAX_ELEMENT: usize = 1024;

impl Element {
    /// Parses one element.
    pub fn parse(text: &str) -> Result<Self, TemplateError> {
        let err = |offset: usize, message: String| TemplateError { offset, message };
        if text.len() > MAX_ELEMENT {
            return Err(err(
                0,
                format!("element is longer than {MAX_ELEMENT} bytes"),
            ));
        }
        if let Some((i, c)) = text.char_indices().find(|(_, c)| c.is_control()) {
            return Err(err(
                i,
                format!("element contains the control character {:?}", c),
            ));
        }
        let mut parts: Vec<Part> = Vec::new();
        let mut lit = String::new();
        let mut rest = text;
        let mut at = 0usize;
        while let Some(c) = rest.chars().next() {
            let len = c.len_utf8();
            if rest.starts_with("{{") {
                lit.push('{');
                rest = rest.get(2..).unwrap_or_default();
                at += 2;
                continue;
            }
            if rest.starts_with("}}") {
                lit.push('}');
                rest = rest.get(2..).unwrap_or_default();
                at += 2;
                continue;
            }
            match c {
                '{' => {
                    let Some(end) = rest.find('}') else {
                        return Err(err(at, "unterminated '{' (write '{{' for a brace)".into()));
                    };
                    let name = rest.get(1..end).unwrap_or_default();
                    let Some(ph) = Placeholder::parse(name) else {
                        let known: Vec<String> =
                            Placeholder::ALL.iter().map(ToString::to_string).collect();
                        return Err(err(
                            at,
                            format!(
                                "unknown placeholder {{{name}}} (known: {})",
                                known.join(" ")
                            ),
                        ));
                    };
                    if !lit.is_empty() {
                        parts.push(Part::Lit(std::mem::take(&mut lit)));
                    } else if matches!(parts.last(), Some(Part::Value(prev))
                        // F3: `{path}` starts and ends with `/`, so it is its
                        // own separator after `{origin}`.
                        if !(*prev == Placeholder::Origin && ph == Placeholder::Path))
                    {
                        return Err(err(
                            at,
                            "two placeholders need literal text between them".into(),
                        ));
                    }
                    parts.push(Part::Value(ph));
                    rest = rest.get(end + 1..).unwrap_or_default();
                    at += end + 1;
                }
                '}' => {
                    return Err(err(at, "unmatched '}' (write '}}' for a brace)".into()));
                }
                _ => {
                    lit.push(c);
                    rest = rest.get(len..).unwrap_or_default();
                    at += len;
                }
            }
        }
        if !lit.is_empty() || parts.is_empty() {
            parts.push(Part::Lit(lit));
        }
        Ok(Self { parts })
    }

    /// Its parts, in order (never empty).
    pub fn parts(&self) -> &[Part] {
        &self.parts
    }

    /// The placeholders it uses.
    pub fn placeholders(&self) -> impl Iterator<Item = Placeholder> + '_ {
        self.parts.iter().filter_map(|p| match p {
            Part::Value(v) => Some(*v),
            Part::Lit(_) => None,
        })
    }

    /// True if the element is one placeholder and nothing else.
    pub fn is_bare(&self) -> bool {
        matches!(self.parts.as_slice(), [Part::Value(_)])
    }

    /// Builds the argv entry. `value` gives each placeholder's (already
    /// validated) text and whether it stands alone in the element.
    pub fn render<E>(
        &self,
        mut value: impl FnMut(Placeholder, bool) -> Result<String, E>,
    ) -> Result<String, E> {
        let bare = self.is_bare();
        let mut out = String::new();
        for part in &self.parts {
            match part {
                Part::Lit(s) => out.push_str(s),
                Part::Value(p) => out.push_str(&value(*p, bare)?),
            }
        }
        Ok(out)
    }
}

impl fmt::Display for Element {
    /// The element as written in a template (braces escaped).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for part in &self.parts {
            match part {
                Part::Lit(s) => f.write_str(&s.replace('{', "{{").replace('}', "}}"))?,
                Part::Value(p) => write!(f, "{p}")?,
            }
        }
        Ok(())
    }
}

/// A whole argument template.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Template {
    elements: Vec<Element>,
}

impl Template {
    /// From parsed elements.
    pub fn new(elements: Vec<Element>) -> Self {
        Self { elements }
    }

    /// Its elements.
    pub fn elements(&self) -> &[Element] {
        &self.elements
    }

    /// Whether any element uses `p`.
    pub fn uses(&self, p: Placeholder) -> bool {
        self.elements
            .iter()
            .any(|e| e.placeholders().any(|q| q == p))
    }

    /// Every placeholder used, in first-use order, without repeats.
    pub fn placeholders(&self) -> Vec<Placeholder> {
        let mut out: Vec<Placeholder> = Vec::new();
        for p in self.elements.iter().flat_map(Element::placeholders) {
            if !out.contains(&p) {
                out.push(p);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn render(e: &str) -> String {
        Element::parse(e)
            .unwrap()
            .render(|p, bare| Ok::<_, ()>(format!("<{}{}>", p.name(), if bare { "!" } else { "" })))
            .unwrap()
    }

    #[test]
    fn parses_and_renders() {
        assert_eq!(render("-u"), "-u");
        assert_eq!(render(""), "");
        assert_eq!(render("{host}"), "<host!>");
        assert_eq!(
            render("{scheme}://{host}:{port}/FUZZ"),
            "<scheme>://<host>:<port>/FUZZ"
        );
        assert_eq!(render("{origin}/FUZZ"), "<origin>/FUZZ");
        assert_eq!(render("a={{x}}"), "a={x}");
        assert_eq!(render("{{{port}}}"), "{<port>}");
        assert_eq!(render("ünï{ip}"), "ünï<ip>");
        let e = Element::parse("x={creds.file}").unwrap();
        assert_eq!(
            e.placeholders().collect::<Vec<_>>(),
            [Placeholder::Creds(CredField::File)]
        );
        assert_eq!(e.to_string(), "x={creds.file}");
        assert_eq!(Element::parse("a={{b}}").unwrap().to_string(), "a={{b}}");
    }

    #[test]
    fn refuses_bad_elements() {
        for (text, offset) in [
            ("{target}", 0),
            ("-u {nope}", 3),
            ("{host", 0),
            ("a}b", 1),
            ("{host}{port}", 6),
            ("a\nb", 1),
            ("a\x1b", 1),
            ("{HOST}", 0),
            ("{ host }", 0),
        ] {
            let e = Element::parse(text).unwrap_err();
            assert_eq!(e.offset, offset, "{text:?}: {}", e.message);
        }
        assert!(Element::parse(&"a".repeat(MAX_ELEMENT + 1)).is_err());
        assert!(Element::parse("{target}")
            .unwrap_err()
            .message
            .contains("unknown placeholder {target}"));
    }

    #[test]
    fn substituted_text_is_never_reexpanded() {
        let e = Element::parse("{host}").unwrap();
        let out = e
            .render(|_, _| Ok::<_, ()>("{port} {{x}}".to_owned()))
            .unwrap();
        assert_eq!(out, "{port} {{x}}");
    }
}
