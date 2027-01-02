//! Smart paste: turning pasted text (a raw HTTP request or a curl command)
//! into a request and, where it can be inferred, a target.
//!
//! **Raw requests.** Leading blank lines are skipped; bare `LF` line endings
//! in the *head* become `CRLF` (terminals and editors often lose the `CR`);
//! the body after the blank line is kept byte for byte. A paste without a
//! blank line is all head and gets one appended. The target comes from an
//! absolute-form request-target, else the `Host` header; the scheme from an
//! explicit `:443`/`:80`, an `Origin`/`Referer` on the same host, or
//! `HTTP/2` (implies TLS in practice), else with a warning `https` for a
//! bare host or a TLS-like port (`*443`) and `http` for any other explicit
//! port (local dev servers).
//!
//! **curl commands** are parsed by [`super::curl`]; see there for the
//! supported options and dialects.

use super::curl;
use super::shell::ShellError;
use super::tab::{RecastTab, RedirectPolicy};
use crate::http::{HttpMessage, HttpVersion};
use crate::net::{parse_authority, Scheme, Target};

/// What kind of text was pasted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PasteFormat {
    /// A raw HTTP request.
    RawHttp,
    /// A curl command line.
    Curl,
}

/// Send-option hints from a curl command.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct PasteHints {
    /// `-L`/`--location` was given.
    pub follow_redirects: bool,
    /// `--max-redirs N`.
    pub max_redirects: Option<u32>,
    /// `-k`/`--insecure` was given (certificate checks are a client-wide
    /// setting, so this is informational).
    pub insecure: bool,
}

/// The result of [`parse_pasted`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pasted {
    /// The request.
    pub request: HttpMessage,
    /// The target, if it could be inferred.
    pub target: Option<Target>,
    /// What was recognised.
    pub format: PasteFormat,
    /// Option hints (curl only).
    pub hints: PasteHints,
    /// Things that were ignored or guessed, for the status line.
    pub warnings: Vec<String>,
}

impl Pasted {
    /// A new Recast tab with this request, target and hints applied.
    /// Never sends (rule 9).
    pub fn into_tab(self) -> RecastTab {
        let mut tab = RecastTab::new(self.request, self.target);
        // A pasted request is what change marks compare against (Q3).
        tab.set_original(Some(tab.draft().clone()));
        if self.hints.follow_redirects {
            tab.options_mut().follow_redirects = RedirectPolicy::Always;
        }
        if let Some(n) = self.hints.max_redirects {
            tab.options_mut().max_redirects = n;
        }
        tab
    }
}

/// Why pasted text could not be turned into a request.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PasteError {
    /// Nothing but whitespace.
    #[error("nothing to paste")]
    Empty,
    /// Neither a request line nor a curl command.
    #[error("not an HTTP request or curl command")]
    Unrecognised,
    /// The curl command line could not be split into words.
    #[error("cannot parse the curl command: {0}")]
    Shell(ShellError),
    /// The curl command has no URL.
    #[error("the curl command has no URL")]
    NoUrl,
    /// The URL could not be parsed (or is not http/https).
    #[error("unsupported or malformed URL {0:?}")]
    BadUrl(String),
}

/// Parses pasted text: a raw HTTP request, or a curl command (bash, `$'…'`
/// quoting, Windows `^` continuations; "Copy as cURL" from Chrome
/// and Firefox). The user pasted it, so its `{{name}}`s are variables
/// ([`HttpMessage::typed`]).
pub fn parse_pasted(input: impl AsRef<[u8]>) -> Result<Pasted, PasteError> {
    let mut pasted = parse(input.as_ref())?;
    pasted.request = pasted.request.typed();
    Ok(pasted)
}

fn parse(input: &[u8]) -> Result<Pasted, PasteError> {
    let input = input.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(input);
    let trimmed = input.trim_ascii_start();
    if trimmed.is_empty() {
        return Err(PasteError::Empty);
    }
    if is_curl(trimmed) {
        return curl::parse(trimmed);
    }
    parse_raw(trimmed)
}

/// True if the text starts with the word `curl` (or `curl.exe`).
fn is_curl(s: &[u8]) -> bool {
    let word_end = s
        .iter()
        .position(|b| b.is_ascii_whitespace())
        .unwrap_or(s.len());
    let word = s.get(..word_end).unwrap_or_default();
    word.eq_ignore_ascii_case(b"curl") || word.eq_ignore_ascii_case(b"curl.exe")
}

/// True for an RFC 9110 token character.
fn is_tchar(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)
}

/// Normalises a raw pasted request; `s` has no leading whitespace.
fn parse_raw(s: &[u8]) -> Result<Pasted, PasteError> {
    let mut warnings = Vec::new();
    let first_line = s.split(|&b| b == b'\n').next().unwrap_or_default();
    let first_line = first_line.strip_suffix(b"\r").unwrap_or(first_line);
    let mut parts = first_line.split(|&b| b == b' ').filter(|p| !p.is_empty());
    let method_ok = parts.next().is_some_and(|m| m.iter().all(|&b| is_tchar(b)));
    let target = parts.next();
    let has_version = parts.next().is_some_and(|v| v.starts_with(b"HTTP/"));
    // Without a version, only accept something shaped like a request-target
    // so that ordinary prose is not taken for a request.
    let target_ok = target.is_some_and(|t| {
        has_version || t.starts_with(b"/") || t == b"*" || t.windows(3).any(|w| w == b"://")
    });
    if !method_ok || !target_ok {
        return Err(PasteError::Unrecognised);
    }
    if !has_version {
        warnings.push("the request line has no HTTP version".into());
    }

    // Find the blank line ending the head: the first line that is empty
    // (or just `\r`).
    let mut head_end = None;
    let mut pos = 0;
    for line in s.split_inclusive(|&b| b == b'\n') {
        let content = line.strip_suffix(b"\n").unwrap_or(line);
        let content = content.strip_suffix(b"\r").unwrap_or(content);
        if content.is_empty() && pos > 0 {
            head_end = Some((pos, pos + line.len()));
            break;
        }
        pos += line.len();
    }
    let (head, body) = match head_end {
        Some((h, b)) => (
            s.get(..h).unwrap_or_default(),
            s.get(b..).unwrap_or_default(),
        ),
        None => (s.trim_ascii_end(), &b""[..]),
    };
    let mut out = Vec::with_capacity(s.len() + 32);
    for line in head.split(|&b| b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() {
            continue;
        }
        out.extend_from_slice(line);
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b"\r\n");
    out.extend_from_slice(body);
    let request = HttpMessage::request(out);
    let target = infer_target(&request, &mut warnings);
    Ok(Pasted {
        request,
        target,
        format: PasteFormat::RawHttp,
        hints: PasteHints::default(),
        warnings,
    })
}

/// The target of a pasted raw request, see the module docs.
fn infer_target(req: &HttpMessage, warnings: &mut Vec<String>) -> Option<Target> {
    let line = req.request_line()?;
    if let (Some(scheme), Some(authority)) = (line.scheme, line.authority) {
        let scheme = Scheme::from_bytes(req.span_bytes(scheme))?;
        let (host, port) = parse_authority(req.span_bytes(authority), scheme.default_port())?;
        return Some(Target::new(scheme, host, port));
    }
    let Some(host_value) = req.header_value("host") else {
        warnings.push("no Host header; set the target before sending".into());
        return None;
    };
    // Port 0 is never valid in a Host header, so it marks "no port given".
    let Some((host, port)) = parse_authority(host_value, 0) else {
        warnings.push(format!(
            "cannot parse Host {:?}; set the target before sending",
            String::from_utf8_lossy(host_value)
        ));
        return None;
    };
    // Scheme guesses go first among the warnings: the Recast toast shows
    // only the first one, and a wrong scheme is the one that matters.
    let scheme = match port {
        443 | 8443 => Scheme::Https,
        80 | 8080 => Scheme::Http,
        _ => scheme_hint(req, &host).unwrap_or_else(|| {
            if req.version() == Some(HttpVersion::Http2) {
                Scheme::Https
            } else if port == 0 || tls_like_port(port) {
                // A bare host name: today's sites are https on 443. Ports
                // ending in 443 (4443, 6443 for Kubernetes, 9443, …) are TLS
                // by convention; guessing http there would send cookies and
                // tokens in clear text (QA C4/D1 review).
                warnings.insert(0, "scheme guessed as https; check the target".into());
                Scheme::Https
            } else {
                // An explicit odd port (`127.0.0.1:3000`) is far more often a
                // plain-HTTP dev server than TLS, and a wrong https guess
                // makes the first send fail with a handshake error (QA-19).
                warnings.insert(0, "scheme guessed as http; check the target".into());
                Scheme::Http
            }
        }),
    };
    let port = if port == 0 {
        scheme.default_port()
    } else {
        port
    };
    Some(Target::new(scheme, host, port))
}

/// True for ports that are TLS by convention: 443 and any port whose
/// decimal form ends in `443` (`4443`, `6443`, `8443`, `9443`, `10443`).
pub fn tls_like_port(port: u16) -> bool {
    port % 1000 == 443
}

/// The scheme of an `Origin` or `Referer` header naming the same host.
fn scheme_hint(req: &HttpMessage, host: &str) -> Option<Scheme> {
    ["origin", "referer"].iter().find_map(|name| {
        let v = req.header_value(name)?;
        let i = v.windows(3).position(|w| w == b"://")?;
        let scheme = Scheme::from_bytes(v.get(..i)?)?;
        let rest = v.get(i + 3..)?;
        let end = rest
            .iter()
            .position(|&b| matches!(b, b'/' | b'?' | b'#'))
            .unwrap_or(rest.len());
        let (h, _) = parse_authority(rest.get(..end)?, scheme.default_port())?;
        h.eq_ignore_ascii_case(host).then_some(scheme)
    })
}
