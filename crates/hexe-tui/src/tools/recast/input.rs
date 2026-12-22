//! The target parser behind Recast's target bar. The single-line text
//! input itself is the shared [`crate::line_input::LineInput`], re-exported
//! here for its many users.

use hexe_core::net::{parse_authority, Scheme, Target};

pub use crate::line_input::{InputOutcome, LineInput, MAX_INPUT_CHARS};

/// Parses what the user typed into the target bar: `https://host[:port]`,
/// `http://host[:port]`, or a bare `host[:port]`: HTTPS without a port or
/// on a port ending in 443 (443, 6443, 8443, 9443, …), HTTP on any other
/// port (a local dev server, as smart paste
/// guesses, QA-19). A path or query after the authority is ignored. IPv6
/// literals are bracketed (`https://[::1]:8443`).
pub fn parse_target(input: &str) -> Result<Target, String> {
    let s = input.trim();
    if s.is_empty() {
        return Err("Enter a target like https://example.com".to_owned());
    }
    let (scheme, rest) = match s.split_once("://") {
        Some((scheme, rest)) => match Scheme::from_bytes(scheme.as_bytes()) {
            Some(sc) => (Some(sc), rest),
            None => return Err("Targets are http:// or https://".to_owned()),
        },
        None => (None, s),
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = rest.get(..end).unwrap_or(rest);
    let default_port = scheme.unwrap_or(Scheme::Https).default_port();
    let Some((host, port)) = parse_authority(authority.as_bytes(), default_port) else {
        return Err(format!("Not a host and port: {authority}"));
    };
    if port == 0 {
        return Err("Port 0 is not a valid target".to_owned());
    }
    let scheme = scheme.unwrap_or(if hexe_core::recast::tls_like_port(port) {
        Scheme::Https
    } else {
        Scheme::Http
    });
    Ok(Target::new(scheme, host, port))
}

/// The target as the target bar shows it: always with the port, so what is
/// shown is exactly where the request goes.
pub fn target_label(target: &Target) -> String {
    let host = if target.host.contains(':') {
        format!("[{}]", target.host)
    } else {
        target.host.clone()
    };
    format!("{}://{host}:{}", target.scheme.as_str(), target.port)
}

/// The target, compact (F2), as its scheme part and its authority: HTTPS
/// on 443 is the silent default (`shop.test`), anything else is said
/// (`shop.test:8443`, `http 127.0.0.1:8080`).
pub fn compact_target(t: &Target) -> (String, String) {
    let host = if t.host.contains(':') {
        format!("[{}]", t.host)
    } else {
        t.host.clone()
    };
    let https = t.scheme == hexe_core::net::Scheme::Https;
    let default = if https { 443 } else { 80 };
    let authority = if t.port == default {
        host
    } else {
        format!("{host}:{}", t.port)
    };
    let scheme = if https { "" } else { "http " };
    (scheme.to_owned(), authority)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_parse_with_and_without_scheme() {
        let t = |s: &str| parse_target(s).map(|t| target_label(&t));
        assert_eq!(
            t("https://example.com").as_deref(),
            Ok("https://example.com:443")
        );
        assert_eq!(
            t("http://a.test:8000/x?y").as_deref(),
            Ok("http://a.test:8000")
        );
        assert_eq!(t(" HTTP://A.test ").as_deref(), Ok("http://A.test:80"));
        assert_eq!(t("a.test:80").as_deref(), Ok("http://a.test:80"));
        assert_eq!(t("a.test").as_deref(), Ok("https://a.test:443"));
        // QA-19: an odd port without a scheme is plain HTTP.
        assert_eq!(t("127.0.0.1:8080").as_deref(), Ok("http://127.0.0.1:8080"));
        assert_eq!(t("a.test:8443").as_deref(), Ok("https://a.test:8443"));
        // QA review: TLS-by-convention ports are never downgraded.
        assert_eq!(t("k8s.test:6443").as_deref(), Ok("https://k8s.test:6443"));
        assert_eq!(t("a.test:9443").as_deref(), Ok("https://a.test:9443"));
        assert_eq!(t("a.test:3000").as_deref(), Ok("http://a.test:3000"));
        assert_eq!(t("https://[::1]:8443").as_deref(), Ok("https://[::1]:8443"));
        for bad in [
            "",
            "ftp://x",
            "https://",
            "https://a b",
            "a.test:99999",
            "a.test:0",
        ] {
            assert!(parse_target(bad).is_err(), "{bad}");
        }
    }
}
