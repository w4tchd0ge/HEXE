//! Redirect following for Recast: resolving `Location` against the request
//! URL and deriving the next hop's request from the previous one.
//!
//! The next request is an edit of the previous request's bytes (method,
//! request-target, `Host`), so headers the user crafted survive the hop.
//! Rules follow RFC 9110 §15.4 as browsers and curl apply them: `303` (and
//! `301`/`302` after a `POST`) switch to `GET` and drop the body and its
//! framing headers; `307`/`308` keep method and body. Credentials
//! (`Authorization`, `Cookie`, `Proxy-Authorization`) are dropped when the
//! origin (scheme, host or port) changes, as curl does since CVE-2022-27776,
//! so a downgrade to `http` or a hop to another port never leaks them.
//! Cookies set by the redirect response are not carried over. The resolved
//! request-target is percent-encoded where it holds whitespace, control or
//! non-ASCII bytes, so a hostile `Location` cannot split the request line.
//!
//! **Hops that need a yes (QA-1849).** A hop to another host than the one
//! cast to, or to loopback, a private range, link-local or a cloud-metadata
//! address ([`hop_risk`]), is never followed silently: auto-follow stops
//! there (the attempt keeps the `3xx` and says why), and a hand follow asks
//! first, naming the address. A confirmed hop to a *name* is still dialled
//! through a guard ([`consent_guard`]) that refuses any resolved address
//! that is not public unless the confirm named that very address, so a
//! public name resolving to a private address asks again.

use std::net::{IpAddr, SocketAddr};

use crate::browser::policy::{classify_host, classify_ip, AddrClass};
use crate::http::{HttpError, HttpMessage, Span};
use crate::net::{parse_authority, AddrGuard, ConnectPolicy, Scheme, Target};

/// Why a redirect hop is not followed without a confirm (QA-1849).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum HopRisk {
    /// The hop names or resolves to an internal address.
    Internal {
        /// The hop's target.
        target: Target,
        /// The address, as shown (`10.0.0.5`, `169.254.169.254`, a metadata
        /// name).
        address: String,
        /// The resolved IP, when the address was resolved or is a literal.
        ip: Option<IpAddr>,
        /// What it is: `loopback or private network`, `link-local or cloud metadata`.
        kind: &'static str,
    },
    /// The hop goes to another host than the one cast to.
    OtherHost {
        /// The hop's target.
        target: Target,
    },
}

impl HopRisk {
    /// The hop's target.
    pub fn target(&self) -> &Target {
        match self {
            Self::Internal { target, .. } | Self::OtherHost { target } => target,
        }
    }

    /// The consent a "yes" to this risk gives: the target, and the IP the
    /// confirm named, if any.
    pub fn consent(&self) -> HopConsent {
        HopConsent {
            target: self.target().clone(),
            ip: match self {
                Self::Internal { ip, .. } => *ip,
                Self::OtherHost { .. } => None,
            },
        }
    }
}

impl std::fmt::Display for HopRisk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Internal {
                target,
                address,
                kind,
                ..
            } if *address == target.host => write!(f, "{target} is {kind}"),
            Self::Internal {
                target,
                address,
                kind,
                ..
            } => write!(f, "{target} resolves to {address} ({kind})"),
            Self::OtherHost { target } => write!(f, "{target} is another host"),
        }
    }
}

/// The user's yes to one risky hop: follow to `target`, and accept `ip`
/// among its resolved addresses (the address the confirm named).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HopConsent {
    /// The hop's target.
    pub target: Target,
    /// The internal address the confirm named, if any.
    pub ip: Option<IpAddr>,
}

fn bare_host(t: &Target) -> String {
    let h = t.host.strip_suffix('.').unwrap_or(&t.host);
    h.trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase()
}

/// True when `a` and `b` name the same host (any scheme or port).
pub fn same_host(a: &Target, b: &Target) -> bool {
    bare_host(a) == bare_host(b)
}

fn kind_of(class: AddrClass) -> Option<&'static str> {
    match class {
        AddrClass::Public => None,
        AddrClass::Private => Some("loopback or private network"),
        AddrClass::LinkLocal => Some("link-local or cloud metadata"),
    }
}

/// Why the hop from a cast to `cast` onward to `hop` needs a confirm, if
/// it does: a hop to the same host is followed as before; one to an
/// internal address (by literal or a metadata/`localhost` name) or to any
/// other host is not. Pure: names are not resolved here (see
/// [`consent_guard`]).
pub fn hop_risk(cast: &Target, hop: &Target) -> Option<HopRisk> {
    if same_host(cast, hop) {
        return None;
    }
    if let Some(kind) = classify_host(&hop.host).and_then(kind_of) {
        let bare = bare_host(hop);
        return Some(HopRisk::Internal {
            target: hop.clone(),
            address: hop.host.clone(),
            ip: bare.parse().ok(),
            kind,
        });
    }
    Some(HopRisk::OtherHost {
        target: hop.clone(),
    })
}

/// The connect policy a confirmed hop is dialled with: `base` first (so a
/// loopback-only client stays loopback-only), then every resolved address
/// must be public or the very IP `consent` named. The refusal text names
/// the address; [`refused_risk`] turns it back into a [`HopRisk`].
pub fn consent_guard(base: &ConnectPolicy, consent: &HopConsent) -> ConnectPolicy {
    let (loopback_only, inner) = match base {
        ConnectPolicy::Any => (false, None),
        ConnectPolicy::LoopbackOnly => (true, None),
        ConnectPolicy::Guarded {
            loopback_only,
            guard,
        } => (*loopback_only, Some(guard.clone())),
    };
    let ok_ip = consent.ip;
    let guard = AddrGuard::new(move |host: &str, addr: SocketAddr| {
        if let Some(g) = &inner {
            g.check(host, addr).map_err(|e| e.to_string())?;
        }
        let ip = addr.ip().to_canonical();
        match kind_of(classify_ip(ip)) {
            Some(kind) if ok_ip.map(|i| i.to_canonical()) != Some(ip) => {
                Err(format!("{HELD_TAG}{ip}\t{kind}"))
            }
            _ => Ok(()),
        }
    });
    ConnectPolicy::Guarded {
        loopback_only,
        guard,
    }
}

/// Marks a [`consent_guard`] refusal so it can be told from others.
const HELD_TAG: &str = "redirect-held\t";

/// The [`HopRisk`] behind a [`consent_guard`] refusal of a hop to `target`
/// (the message of a `NetError::Refused`), if it was one.
pub fn refused_risk(target: &Target, message: &str) -> Option<HopRisk> {
    let at = message.find(HELD_TAG)?;
    let rest = message.get(at + HELD_TAG.len()..)?;
    let (ip, kind) = rest.split_once('\t')?;
    let ip: IpAddr = ip.trim().parse().ok()?;
    let kind = match kind.trim() {
        k if k.starts_with("link-local") => "link-local or cloud metadata",
        _ => "loopback or private network",
    };
    Some(HopRisk::Internal {
        target: target.clone(),
        address: ip.to_string(),
        ip: Some(ip),
        kind,
    })
}

/// True for the redirect statuses that are followed.
pub(crate) fn is_redirect(status: u16) -> bool {
    matches!(status, 301 | 302 | 303 | 307 | 308)
}

/// Where a redirect points: the new target and origin-form request-target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Location {
    pub(crate) target: Target,
    pub(crate) path: Vec<u8>,
}

/// Resolves `location` against the request `req` sent to `base`. Returns
/// `None` for non-HTTP schemes or unparseable authorities.
pub(crate) fn resolve(base: &Target, req: &HttpMessage, location: &[u8]) -> Option<Location> {
    let loc = location.trim_ascii();
    let loc = loc
        .iter()
        .position(|&b| b == b'#')
        .map_or(loc, |i| loc.get(..i).unwrap_or(loc));
    if let Some((scheme, rest)) = split_scheme(loc) {
        let scheme = Scheme::from_bytes(scheme)?;
        let rest = rest.strip_prefix(b"//")?;
        return absolute(scheme, rest, base);
    }
    if let Some(rest) = loc.strip_prefix(b"//") {
        return absolute(base.scheme, rest, base);
    }
    let base_path = origin_path(req);
    let path = if loc.is_empty() {
        base_path
    } else if loc.starts_with(b"/") {
        remove_dot_segments(loc)
    } else if loc.starts_with(b"?") {
        let mut p = strip_query(&base_path).to_vec();
        p.extend_from_slice(loc);
        p
    } else {
        let dir = strip_query(&base_path);
        let dir = dir
            .iter()
            .rposition(|&b| b == b'/')
            .map_or(&b"/"[..], |i| dir.get(..=i).unwrap_or(b"/"));
        let mut p = dir.to_vec();
        p.extend_from_slice(loc);
        remove_dot_segments(&p)
    };
    Some(Location {
        target: base.clone(),
        path: encode_target(&path),
    })
}

/// Percent-encodes the bytes that may not appear in a request-target
/// (whitespace, controls including CR/LF, `DEL` and non-ASCII), as browsers
/// do; everything else, including existing `%XX`, is kept verbatim.
fn encode_target(path: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(path.len());
    for &b in path {
        if b <= b' ' || b >= 0x7f {
            out.extend_from_slice(format!("%{b:02X}").as_bytes());
        } else {
            out.push(b);
        }
    }
    out
}

/// True if `a` and `b` are the same origin: scheme, host (ASCII
/// case-insensitive, trailing dot ignored) and port.
pub(crate) fn same_origin(a: &Target, b: &Target) -> bool {
    let host = |t: &Target| {
        let h = t.host.strip_suffix('.').unwrap_or(&t.host);
        h.to_ascii_lowercase()
    };
    a.scheme == b.scheme && a.port == b.port && host(a) == host(b)
}

/// `scheme:` prefix of an absolute URL, if `s` has one.
fn split_scheme(s: &[u8]) -> Option<(&[u8], &[u8])> {
    let colon = s.iter().position(|&b| b == b':')?;
    let (scheme, rest) = (s.get(..colon)?, s.get(colon + 1..)?);
    let first = *scheme.first()?;
    (first.is_ascii_alphabetic()
        && scheme
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.')))
    .then_some((scheme, rest))
}

/// `authority[/path]` after `scheme://`.
fn absolute(scheme: Scheme, rest: &[u8], base: &Target) -> Option<Location> {
    let end = rest
        .iter()
        .position(|&b| matches!(b, b'/' | b'?'))
        .unwrap_or(rest.len());
    let (authority, path) = rest.split_at(end);
    let (host, port) = parse_authority(authority, scheme.default_port())?;
    let mut target = Target::new(scheme, host, port);
    if target.host.eq_ignore_ascii_case(&base.host) {
        target.sni_override.clone_from(&base.sni_override);
    }
    let path = if path.is_empty() {
        b"/".to_vec()
    } else if path.starts_with(b"?") {
        let mut p = b"/".to_vec();
        p.extend_from_slice(path);
        p
    } else {
        remove_dot_segments(path)
    };
    Some(Location {
        target,
        path: encode_target(&path),
    })
}

/// The request's path and query in origin form (absolute-form targets are
/// reduced to their path).
fn origin_path(req: &HttpMessage) -> Vec<u8> {
    let Some(line) = req.request_line() else {
        return b"/".to_vec();
    };
    let target = line.target.map(|t| req.span_bytes(t)).unwrap_or_default();
    let target = match line.authority {
        Some(_) => {
            let after_scheme = target
                .windows(3)
                .position(|w| w == b"://")
                .map_or(target, |i| target.get(i + 3..).unwrap_or_default());
            after_scheme
                .iter()
                .position(|&b| matches!(b, b'/' | b'?'))
                .map_or(&b""[..], |i| after_scheme.get(i..).unwrap_or_default())
        }
        None => target,
    };
    if target.is_empty() {
        b"/".to_vec()
    } else {
        target.to_vec()
    }
}

fn strip_query(path: &[u8]) -> &[u8] {
    path.iter()
        .position(|&b| b == b'?')
        .map_or(path, |i| path.get(..i).unwrap_or(path))
}

/// RFC 3986 §5.2.4 on the path part; the query is kept verbatim.
fn remove_dot_segments(input: &[u8]) -> Vec<u8> {
    let (path, query) = match input.iter().position(|&b| b == b'?') {
        Some(i) => input.split_at(i),
        None => (input, &b""[..]),
    };
    let mut out: Vec<&[u8]> = Vec::new();
    let segments: Vec<&[u8]> = path.split(|&b| b == b'/').collect();
    let last = segments.len().saturating_sub(1);
    let mut trailing_slash = false;
    for (i, seg) in segments.iter().enumerate() {
        match *seg {
            b"." => trailing_slash = i == last,
            b".." => {
                if out.len() > 1 {
                    out.pop();
                }
                trailing_slash = i == last;
            }
            s => {
                out.push(s);
                trailing_slash = false;
            }
        }
    }
    let mut p = out.join(&b'/');
    if trailing_slash {
        p.push(b'/');
    }
    if !p.starts_with(b"/") {
        p.insert(0, b'/');
    }
    p.extend_from_slice(query);
    p
}

/// The request for the next hop: `prev` re-targeted at `loc` after a
/// `status` redirect from `from`.
pub(crate) fn next_request(
    prev: &HttpMessage,
    status: u16,
    from: &Target,
    loc: &Location,
) -> Result<HttpMessage, HttpError> {
    let Some(line) = prev.request_line() else {
        return Ok(prev.clone());
    };
    let method = prev.span_bytes(line.method);
    let to_get = (status == 303 && !method.eq_ignore_ascii_case(b"HEAD"))
        || (matches!(status, 301 | 302) && method.eq_ignore_ascii_case(b"POST"));
    let mut edits: Vec<(Span, Vec<u8>)> = Vec::new();
    if to_get {
        edits.push((line.method, b"GET".to_vec()));
    }
    match line.target {
        Some(t) => edits.push((t, loc.path.clone())),
        None => {
            let mut p = b" ".to_vec();
            p.extend_from_slice(&loc.path);
            edits.push((Span::empty(line.method.end), p));
        }
    }
    let mut next = prev.clone();
    next.replace_spans(edits)?;
    let authority = loc.target.authority();
    if next
        .header_value("host")
        .is_some_and(|h| h != authority.as_bytes())
    {
        next.set_header("Host", authority.as_bytes())?;
    }
    if to_get {
        next.set_body(b"")?;
        for name in ["content-length", "content-type", "transfer-encoding"] {
            next.remove_header(name)?;
        }
    }
    if !same_origin(&loc.target, from) {
        for name in ["authorization", "cookie", "proxy-authorization"] {
            next.remove_header(name)?;
        }
    }
    Ok(next)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use proptest::prelude::*;

    use super::*;

    fn base() -> Target {
        Target::new(Scheme::Https, "a.example", 443)
    }

    fn req(target: &str) -> HttpMessage {
        HttpMessage::request(format!("GET {target} HTTP/1.1\r\nHost: a.example\r\n\r\n"))
    }

    fn path(loc: &str, from: &str) -> String {
        let l = resolve(&base(), &req(from), loc.as_bytes()).unwrap();
        String::from_utf8(l.path).unwrap()
    }

    #[test]
    fn resolves_relative_forms() {
        assert_eq!(path("/x", "/a/b"), "/x");
        assert_eq!(path("c", "/a/b?q=1"), "/a/c");
        assert_eq!(path("../c", "/a/b/d"), "/a/c");
        assert_eq!(path("./", "/a/b"), "/a/");
        assert_eq!(path("?z=2", "/a/b?q=1"), "/a/b?z=2");
        assert_eq!(path("/p#frag", "/"), "/p");
        assert_eq!(path("", "/a?b"), "/a?b");
        assert_eq!(path("/../../x", "/"), "/x");
        assert_eq!(path("/a/./b/../c?x=/../", "/"), "/a/c?x=/../");
    }

    #[test]
    fn resolves_absolute_and_scheme_relative() {
        let l = resolve(&base(), &req("/"), b"http://b.example:8080/z?q").unwrap();
        assert_eq!(l.target, Target::new(Scheme::Http, "b.example", 8080));
        assert_eq!(l.path, b"/z?q");
        let l = resolve(&base(), &req("/"), b"//c.example").unwrap();
        assert_eq!(l.target, Target::new(Scheme::Https, "c.example", 443));
        assert_eq!(l.path, b"/");
        let l = resolve(&base(), &req("/"), b"HTTPS://[::1]:9?x").unwrap();
        assert_eq!(l.target.host, "::1");
        assert_eq!(l.path, b"/?x");
        assert!(resolve(&base(), &req("/"), b"javascript:alert(1)").is_none());
        assert!(resolve(&base(), &req("/"), b"ftp://x/").is_none());
        assert!(resolve(&base(), &req("/"), b"http://:80/").is_none());
    }

    #[test]
    fn absolute_form_request_base() {
        let r = req("https://a.example/dir/page?x");
        assert_eq!(path("other", "https://a.example/dir/page?x"), "/dir/other");
        assert_eq!(origin_path(&r), b"/dir/page?x");
    }

    #[test]
    fn post_303_becomes_get_without_body() {
        let prev = HttpMessage::request(
            "POST /login HTTP/1.1\r\nHost: a.example\r\nContent-Type: x\r\nContent-Length: 3\r\nAuthorization: Basic x\r\nX-Keep: 1\r\n\r\nabc",
        );
        let loc = resolve(&base(), &prev, b"/home").unwrap();
        let next = next_request(&prev, 303, &base(), &loc).unwrap();
        assert_eq!(
            next.as_bytes(),
            b"GET /home HTTP/1.1\r\nHost: a.example\r\nAuthorization: Basic x\r\nX-Keep: 1\r\n\r\n"
        );
    }

    #[test]
    fn redirect_307_keeps_method_and_body_and_cross_host_drops_auth() {
        let prev = HttpMessage::request(
            "PUT /a HTTP/1.1\r\nHost: a.example\r\nAuthorization: x\r\nContent-Length: 2\r\n\r\nhi",
        );
        let loc = resolve(&base(), &prev, b"https://b.example/b").unwrap();
        let next = next_request(&prev, 307, &base(), &loc).unwrap();
        assert_eq!(
            next.as_bytes(),
            b"PUT /b HTTP/1.1\r\nHost: b.example\r\nContent-Length: 2\r\n\r\nhi"
        );
    }

    #[test]
    fn head_stays_head_on_303() {
        let prev = HttpMessage::request("HEAD /a HTTP/1.1\r\nHost: a.example\r\n\r\n");
        let loc = resolve(&base(), &prev, b"/b").unwrap();
        let next = next_request(&prev, 303, &base(), &loc).unwrap();
        assert!(next.as_bytes().starts_with(b"HEAD /b "));
    }

    // ---- QA review (D-core) regression tests ----

    fn creds_req() -> HttpMessage {
        HttpMessage::request(
            "GET /a HTTP/1.1\r\nHost: a.example\r\nAuthorization: Basic x\r\nCookie: s=1\r\nProxy-Authorization: Basic p\r\nX-Keep: 1\r\n\r\n",
        )
    }

    fn hop(loc: &[u8], status: u16) -> HttpMessage {
        let prev = creds_req();
        let l = resolve(&base(), &prev, loc).unwrap();
        next_request(&prev, status, &base(), &l).unwrap()
    }

    #[test]
    fn credentials_dropped_on_any_origin_change() {
        for loc in [
            &b"https://b.example/x"[..], // other host
            b"http://a.example/x",       // https -> http downgrade
            b"https://a.example:8443/x", // other port
            b"//b.example/x",            // protocol-relative, other host
        ] {
            let next = hop(loc, 302);
            let text = String::from_utf8_lossy(next.as_bytes()).into_owned();
            for h in ["Authorization", "Cookie", "Proxy-Authorization"] {
                assert!(
                    next.header_value(h).is_none(),
                    "{h} leaked to {}: {text}",
                    String::from_utf8_lossy(loc)
                );
            }
            assert!(text.contains("X-Keep: 1"), "{text}");
        }
    }

    #[test]
    fn credentials_kept_on_same_origin() {
        for loc in [
            &b"/x"[..],
            b"https://A.EXAMPLE/x",
            b"https://a.example:443/x",
            b"https://a.example./x",
            b"//a.example/x",
        ] {
            let next = hop(loc, 302);
            assert_eq!(next.header_value("authorization"), Some(&b"Basic x"[..]));
            assert_eq!(next.header_value("cookie"), Some(&b"s=1"[..]));
        }
    }

    #[test]
    fn same_origin_normalises_scheme_host_port() {
        let t = |s, h: &str, p| Target::new(s, h, p);
        assert!(same_origin(
            &t(Scheme::Https, "a.example", 443),
            &t(Scheme::Https, "A.Example.", 443)
        ));
        assert!(!same_origin(
            &t(Scheme::Https, "a.example", 443),
            &t(Scheme::Http, "a.example", 443)
        ));
        assert!(!same_origin(
            &t(Scheme::Http, "a.example", 80),
            &t(Scheme::Http, "a.example", 8080)
        ));
        let l = resolve(&base(), &req("/"), b"https://a.example:443/").unwrap();
        assert!(same_origin(&l.target, &base()));
    }

    #[test]
    fn non_http_schemes_are_not_followed() {
        for loc in [
            &b"file:///etc/passwd"[..],
            b"javascript:alert(1)",
            b"data:text/html,x",
            b"gopher://a.example/",
            b"ws://a.example/",
            b"mailto:a@b",
            b"http:/no-authority",
        ] {
            assert!(
                resolve(&base(), &req("/"), loc).is_none(),
                "{}",
                String::from_utf8_lossy(loc)
            );
        }
    }

    #[test]
    fn hostile_location_cannot_split_the_request_line() {
        // Spaces, CR/LF (e.g. from an obs-folded header value), NUL, DEL
        // and non-ASCII are percent-encoded in the new request-target.
        for (loc, want) in [
            (&b"/a b"[..], &b"/a%20b"[..]),
            (b"/a\r\nX-Injected: 1", b"/a%0D%0AX-Injected:%201"),
            (
                b"/x HTTP/1.0\r\n\r\nGET /smuggled",
                b"/x%20HTTP/1.0%0D%0A%0D%0AGET%20/smuggled",
            ),
            (b"/\x00\x7f\xc3\xa9", b"/%00%7F%C3%A9"),
            (b"rel ative", b"/a/rel%20ative"),
            (b"https://b.example/p q", b"/p%20q"),
            (b"/ok%20already", b"/ok%20already"),
        ] {
            let l = resolve(&base(), &req("/a/b"), loc).unwrap();
            assert_eq!(l.path, want, "{}", String::from_utf8_lossy(loc));
            let next = next_request(&req("/a/b"), 302, &base(), &l).unwrap();
            let line = next.as_bytes().split(|&b| b == b'\n').next().unwrap();
            assert_eq!(line.iter().filter(|&&b| b == b' ').count(), 2);
            assert_eq!(next.headers().len(), 1, "no header was injected");
        }
        // Surrounding whitespace in the header value is trimmed, not encoded.
        assert_eq!(path("  /x  ", "/"), "/x");
    }

    #[test]
    fn dot_segments_and_protocol_relative() {
        assert_eq!(path("../../../../x", "/a/b/c"), "/x");
        assert_eq!(path("..", "/a/b/c"), "/a/");
        assert_eq!(path("./.././c/.", "/a/b/d"), "/a/c/");
        assert_eq!(path("/%2e%2e/x", "/a/"), "/%2e%2e/x");
        let l = resolve(&base(), &req("/"), b"//b.example/../x").unwrap();
        assert_eq!(l.target, Target::new(Scheme::Https, "b.example", 443));
        assert_eq!(l.path, b"/x");
        // Userinfo in a Location is never used as the host.
        let l = resolve(&base(), &req("/"), b"https://a.example@evil.example/").unwrap();
        assert_eq!(l.target.host, "evil.example");
        assert!(!same_origin(&l.target, &base()));
    }

    #[test]
    fn method_changes_by_status() {
        let post = HttpMessage::request(
            "POST /a HTTP/1.1\r\nHost: a.example\r\nContent-Length: 1\r\n\r\nx",
        );
        let put = HttpMessage::request(
            "PUT /a HTTP/1.1\r\nHost: a.example\r\nContent-Length: 1\r\n\r\nx",
        );
        let go = |m: &HttpMessage, s| {
            let l = resolve(&base(), m, b"/b").unwrap();
            next_request(m, s, &base(), &l).unwrap()
        };
        for s in [301, 302, 303] {
            assert_eq!(go(&post, s).method(), Some(&b"GET"[..]), "{s}");
            assert!(go(&post, s).body().is_empty());
        }
        for s in [307, 308] {
            assert_eq!(go(&post, s).method(), Some(&b"POST"[..]), "{s}");
            assert_eq!(go(&post, s).body(), b"x");
        }
        // 301/302 only rewrite POST; 303 rewrites everything but HEAD.
        assert_eq!(go(&put, 302).method(), Some(&b"PUT"[..]));
        assert_eq!(go(&put, 302).body(), b"x");
        assert_eq!(go(&put, 303).method(), Some(&b"GET"[..]));
        assert!(!is_redirect(300) && !is_redirect(304) && !is_redirect(305));
    }

    /// QA-1849: which hops need a yes.
    #[test]
    fn hop_risk_names_internal_addresses_and_other_hosts() {
        let cast = base();
        let t = |host: &str| Target::new(Scheme::Http, host, 80);
        // Same host, any scheme or port, trailing dot and case: as before.
        assert_eq!(hop_risk(&cast, &t("A.Example.")), None);
        assert_eq!(
            hop_risk(&cast, &Target::new(Scheme::Http, "a.example", 8080)),
            None
        );
        for (host, kind) in [
            ("169.254.169.254", "link-local or cloud metadata"),
            ("[fd00:ec2::254]", "link-local or cloud metadata"),
            ("metadata.google.internal", "link-local or cloud metadata"),
            ("127.0.0.1", "loopback or private network"),
            ("10.1.2.3", "loopback or private network"),
            ("192.168.0.1", "loopback or private network"),
            ("localhost", "loopback or private network"),
            ("[::1]", "loopback or private network"),
        ] {
            match hop_risk(&cast, &t(host)) {
                Some(HopRisk::Internal { kind: k, .. }) => assert_eq!(k, kind, "{host}"),
                other => panic!("{host}: {other:?}"),
            }
        }
        let r = hop_risk(&cast, &t("169.254.169.254")).unwrap();
        assert_eq!(r.consent().ip, Some("169.254.169.254".parse().unwrap()));
        assert_eq!(
            r.to_string(),
            "http://169.254.169.254 is link-local or cloud metadata"
        );
        assert!(matches!(
            hop_risk(&cast, &t("b.example")),
            Some(HopRisk::OtherHost { .. })
        ));
        // A cast to an internal host may redirect within it.
        let lab = t("10.0.0.5");
        assert_eq!(
            hop_risk(&lab, &Target::new(Scheme::Https, "10.0.0.5", 8443)),
            None
        );
    }

    /// The consent guard refuses resolved addresses that are not public
    /// unless the consent named that IP, and keeps a loopback-only base.
    #[test]
    fn consent_guard_refuses_unnamed_internal_resolutions() {
        let hop = Target::new(Scheme::Http, "b.example", 80);
        let consent = HopConsent {
            target: hop.clone(),
            ip: None,
        };
        let policy = consent_guard(&ConnectPolicy::Any, &consent);
        let addr = |s: &str| SocketAddr::new(s.parse().unwrap(), 80);
        assert!(policy
            .check_resolved("b.example", addr("93.184.216.34"))
            .is_ok());
        let err = policy
            .check_resolved("b.example", addr("10.0.0.7"))
            .unwrap_err()
            .to_string();
        let risk = refused_risk(&hop, &err).unwrap();
        assert_eq!(risk.consent().ip, Some("10.0.0.7".parse().unwrap()));
        assert_eq!(
            risk.to_string(),
            "http://b.example resolves to 10.0.0.7 (loopback or private network)"
        );
        let named = consent_guard(&ConnectPolicy::Any, &risk.consent());
        assert!(named.check_resolved("b.example", addr("10.0.0.7")).is_ok());
        assert!(named.check_resolved("b.example", addr("10.0.0.8")).is_err());
        let metadata = named
            .check_resolved("b.example", addr("169.254.169.254"))
            .unwrap_err()
            .to_string();
        assert!(metadata.contains("link-local"), "{metadata}");
        // A loopback-only client stays loopback-only.
        let lo = consent_guard(&ConnectPolicy::LoopbackOnly, &risk.consent());
        assert!(lo.check_resolved("b.example", addr("10.0.0.7")).is_err());
        assert_eq!(refused_risk(&hop, "connection refused"), None);
    }

    proptest! {
        /// `Location` is the server's text; it becomes a request line.
        #[test]
        fn hostile_locations_never_panic_or_split_the_request(loc in prop_oneof![
            proptest::collection::vec(any::<u8>(), 0..64),
            "(https?:)?(//)?[a-z\\[\\]@:/?#.% ]{0,40}".prop_map(String::into_bytes),
        ]) {
            if let Some(l) = resolve(&base(), &req("/a/b?c"), &loc) {
                prop_assert_eq!(l.path.first(), Some(&b'/'));
                prop_assert!(l.path.iter().all(u8::is_ascii_graphic));
                prop_assert!(!l.target.host.bytes().any(|b| b.is_ascii_control() || b == b' '));
            }
        }
    }
}
