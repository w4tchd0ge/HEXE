//! E1 tokens: authority, host and port, fragment, reason phrase, Set-Cookie
//! attributes and the inside of a quoted cookie value (QA C1 #2, #3). The
//! double-click gesture selects the innermost one; expanding grows outward.

use proptest::prelude::*;

use super::*;

fn req(s: &str) -> HttpMessage {
    HttpMessage::request(s.as_bytes().to_vec())
}

fn resp(s: &str) -> HttpMessage {
    HttpMessage::response(s.as_bytes().to_vec())
}

fn t(m: &HttpMessage, s: Span) -> String {
    m.span_text(s).into_owned()
}

/// Offset of the first `needle`, plus `delta`.
fn off(m: &HttpMessage, needle: &str, delta: usize) -> usize {
    let hay = m.as_bytes();
    let nb = needle.as_bytes();
    let pos = (0..=hay.len().saturating_sub(nb.len()))
        .find(|&i| hay.get(i..i + nb.len()) == Some(nb))
        .unwrap_or_else(|| panic!("{needle:?} not found"));
    pos + delta
}

fn tok(m: &HttpMessage, offset: usize) -> Option<(TokenKind, String)> {
    m.token_at(offset).map(|tk| (tk.kind, t(m, tk.span)))
}

/// Double-click at `offset`, then `steps` expansions.
fn gesture(m: &HttpMessage, offset: usize, steps: usize) -> Vec<String> {
    let first = m
        .token_at(offset)
        .unwrap_or_else(|| panic!("no token at {offset}"));
    let mut out = vec![t(m, first.span)];
    let mut sel = first.span;
    for _ in 0..steps {
        let next = m.expand_selection(sel);
        if next == sel {
            break;
        }
        out.push(t(m, next));
        sel = next;
    }
    out
}

fn kinds(m: &HttpMessage, kind: TokenKind) -> Vec<String> {
    m.tokens()
        .iter()
        .filter(|tk| tk.kind == kind)
        .map(|tk| t(m, tk.span))
        .collect()
}

#[test]
fn absolute_form_authority_host_port_and_fragment() {
    let m = req("GET http://user:pw@shop.example:8080/a/b?x=1#frag HTTP/1.1\r\n\r\n");
    let r = m.request_line().cloned().unwrap_or_else(|| panic!("rl"));
    assert_eq!(r.host.map(|s| t(&m, s)), Some("shop.example".into()));
    assert_eq!(r.port.map(|s| t(&m, s)), Some("8080".into()));
    assert_eq!(
        tok(&m, off(&m, "shop", 2)),
        Some((TokenKind::Host, "shop.example".into()))
    );
    assert_eq!(
        tok(&m, off(&m, "8080", 1)),
        Some((TokenKind::Port, "8080".into()))
    );
    // User info has no token of its own: the authority.
    assert_eq!(
        tok(&m, off(&m, "user", 1)),
        Some((TokenKind::Authority, "user:pw@shop.example:8080".into()))
    );
    assert_eq!(
        tok(&m, off(&m, "frag", 2)),
        Some((TokenKind::Fragment, "frag".into()))
    );
    // Host → authority → start-line content.
    assert_eq!(
        gesture(&m, off(&m, "shop", 0), 2),
        [
            "shop.example",
            "user:pw@shop.example:8080",
            "GET http://user:pw@shop.example:8080/a/b?x=1#frag HTTP/1.1",
        ]
    );
}

#[test]
fn authority_without_port_is_one_token() {
    let m = req("GET https://a.test/x HTTP/1.1\r\n\r\n");
    assert_eq!(kinds(&m, TokenKind::Authority), ["a.test"]);
    assert!(kinds(&m, TokenKind::Host).is_empty(), "host = authority");
    assert!(kinds(&m, TokenKind::Port).is_empty());
    assert_eq!(
        tok(&m, off(&m, "a.test", 1)),
        Some((TokenKind::Authority, "a.test".into()))
    );
}

#[test]
fn connect_authority_and_ipv6_literals() {
    let m = req("CONNECT [::1]:8443 HTTP/1.1\r\n\r\n");
    assert_eq!(kinds(&m, TokenKind::Authority), ["[::1]:8443"]);
    assert_eq!(kinds(&m, TokenKind::Host), ["[::1]"]);
    assert_eq!(kinds(&m, TokenKind::Port), ["8443"]);
    let m = req("CONNECT a.test:443 HTTP/1.1\r\n\r\n");
    assert_eq!(kinds(&m, TokenKind::Host), ["a.test"]);
    assert_eq!(kinds(&m, TokenKind::Port), ["443"]);
    // An unbracketed IPv6 address is one host, never host + port.
    let m = req("CONNECT ::1 HTTP/1.1\r\n\r\n");
    assert_eq!(kinds(&m, TokenKind::Authority), ["::1"]);
    assert!(kinds(&m, TokenKind::Port).is_empty());
    // Unclosed bracket, empty port, empty authority: lenient, no panic.
    for line in [
        "CONNECT [::1 HTTP/1.1",
        "CONNECT a.test: HTTP/1.1",
        "GET http:///x HTTP/1.1",
        "CONNECT @ HTTP/1.1",
        "CONNECT u@:1 HTTP/1.1",
    ] {
        let m = req(&format!("{line}\r\n\r\n"));
        for tk in m.tokens() {
            assert!(
                !tk.span.is_empty() && tk.span.end <= m.len(),
                "{line}: {tk:?}"
            );
        }
    }
    let m = req("CONNECT a.test: HTTP/1.1\r\n\r\n");
    assert_eq!(kinds(&m, TokenKind::Host), ["a.test"]);
    assert!(kinds(&m, TokenKind::Port).is_empty());
    // Regression (E1 review): after a bracketed host, too, a port is
    // digits only, as `TokenKind::Port` promises.
    for target in ["[::1]:x", "[::1]:80:90", "[::1]:8a"] {
        let m = req(&format!("CONNECT {target} HTTP/1.1\r\n\r\n"));
        assert_eq!(kinds(&m, TokenKind::Host), ["[::1]"], "{target}");
        assert!(kinds(&m, TokenKind::Port).is_empty(), "{target}");
    }
    let m = req("GET / HTTP/1.1\r\nHost: [fe80::1]:8080\r\n\r\n");
    assert_eq!(kinds(&m, TokenKind::Host), ["[fe80::1]"]);
    assert_eq!(kinds(&m, TokenKind::Port), ["8080"]);
}

#[test]
fn host_header_with_port_splits_host_from_port() {
    let m = req("GET / HTTP/1.1\r\nHost: shop.example:8443\r\n\r\n");
    assert_eq!(
        gesture(&m, off(&m, "shop", 1), 1),
        ["shop.example", "shop.example:8443"]
    );
    assert_eq!(
        tok(&m, off(&m, "8443", 0)),
        Some((TokenKind::Port, "8443".into()))
    );
    // Without a port the whole value is the host: no extra token.
    let m = req("GET / HTTP/1.1\r\nHost: shop.example\r\n\r\n");
    assert_eq!(
        tok(&m, off(&m, "shop", 1)),
        Some((TokenKind::HeaderValue, "shop.example".into()))
    );
}

#[test]
fn reason_phrase_is_a_token() {
    let m = resp("HTTP/1.1 404 Not Found\r\n\r\n");
    assert_eq!(
        tok(&m, off(&m, "Found", 1)),
        Some((TokenKind::ReasonPhrase, "Not Found".into()))
    );
    assert_eq!(
        gesture(&m, off(&m, "Not", 0), 1),
        ["Not Found", "HTTP/1.1 404 Not Found"]
    );
    let m = resp("HTTP/1.1 204\r\n\r\n");
    assert!(kinds(&m, TokenKind::ReasonPhrase).is_empty());
}

#[test]
fn set_cookie_attribute_names_and_values() {
    let m = resp(
        "HTTP/1.1 200 OK\r\nSet-Cookie: sid=abc; Path=/app; \
         Expires=Wed, 21 Oct 2026 07:28:00 GMT; HttpOnly\r\n\r\n",
    );
    assert_eq!(
        kinds(&m, TokenKind::CookieAttributeName),
        ["Path", "Expires", "HttpOnly"]
    );
    assert_eq!(
        kinds(&m, TokenKind::CookieAttributeValue),
        ["/app", "Wed, 21 Oct 2026 07:28:00 GMT"]
    );
    assert_eq!(
        tok(&m, off(&m, "Oct", 1)),
        Some((
            TokenKind::CookieAttributeValue,
            "Wed, 21 Oct 2026 07:28:00 GMT".into()
        ))
    );
    // The cookie pair itself is unchanged.
    assert_eq!(
        tok(&m, off(&m, "abc", 1)),
        Some((TokenKind::CookieValue, "abc".into()))
    );
}

#[test]
fn quoted_cookie_values_select_inside_the_quotes_first() {
    let m = req("GET / HTTP/1.1\r\nCookie: a=\"x y\"; b=\"\"; c=\"; d=plain\r\n\r\n");
    assert_eq!(
        gesture(&m, off(&m, "x y", 1), 2),
        ["x y", "\"x y\"", "a=\"x y\"; b=\"\"; c=\"; d=plain"]
    );
    // Empty quotes, a lone quote and unquoted values get no inner token.
    assert_eq!(kinds(&m, TokenKind::CookieValueContent), ["x y"]);
    assert_eq!(
        tok(&m, off(&m, "plain", 2)),
        Some((TokenKind::CookieValue, "plain".into()))
    );
    let m = resp("HTTP/1.1 200 OK\r\nSet-Cookie: s=\"v\"; Path=/\r\n\r\n");
    assert_eq!(kinds(&m, TokenKind::CookieValueContent), ["v"]);
}

fn laminar(m: &HttpMessage) -> Result<(), TestCaseError> {
    let tks = m.tokens();
    for (i, a) in tks.iter().enumerate() {
        for b in tks.iter().skip(i + 1) {
            prop_assert!(
                !a.span.overlaps(b.span) || a.span.encloses(b.span) || b.span.encloses(a.span),
                "{a:?} crosses {b:?}"
            );
        }
    }
    Ok(())
}

/// Absolute-form request parts: scheme, user info, host, port, fragment.
type Parts = (String, Option<String>, String, Option<u16>, String);

fn absolute() -> impl Strategy<Value = Parts> {
    (
        "(http|https|ws)",
        proptest::option::of("[a-z]{1,5}(:[a-z0-9]{1,4})?"),
        "([a-z0-9-]{1,10}(\\.[a-z0-9-]{1,6}){0,2}|\\[[0-9a-f:]{2,12}\\])",
        proptest::option::of(any::<u16>()),
        "[a-zA-Z0-9]{0,6}",
    )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// The oracle: host, port and fragment come back exactly; a double-click
    /// on the host returns it; tokens stay laminar.
    #[test]
    fn absolute_form_parts_round_trip((scheme, user, host, port, frag) in absolute()) {
        let user_part = user.as_ref().map(|u| format!("{u}@")).unwrap_or_default();
        let port_part = port.map(|p| format!(":{p}")).unwrap_or_default();
        let frag_part = if frag.is_empty() { String::new() } else { format!("#{frag}") };
        let line = format!(
            "GET {scheme}://{user_part}{host}{port_part}/p{frag_part} HTTP/1.1\r\n\r\n"
        );
        let m = req(&line);
        let r = m.request_line().cloned().unwrap_or_else(|| panic!("rl"));
        prop_assert_eq!(r.host.map(|s| t(&m, s)), Some(host.clone()));
        prop_assert_eq!(r.port.map(|s| t(&m, s)), port.map(|p| p.to_string()));
        let mid = r.host.map(|h| h.start + h.len() / 2).unwrap_or(0);
        let want = if user.is_none() && port.is_none() {
            TokenKind::Authority
        } else {
            TokenKind::Host
        };
        prop_assert_eq!(tok(&m, mid), Some((want, host.clone())));
        if frag.is_empty() {
            prop_assert!(kinds(&m, TokenKind::Fragment).is_empty());
        } else {
            prop_assert_eq!(kinds(&m, TokenKind::Fragment), vec![frag.clone()]);
        }
        laminar(&m)?;
    }

    /// Responses with a reason phrase, Set-Cookie attributes, quoted values
    /// and a Host header with a port, plus arbitrary noise: every token is
    /// in bounds, non-empty and laminar (as request and as response).
    #[test]
    fn e1_tokens_nest_or_are_disjoint(
        reason in "[ -~]{0,12}",
        value in "[A-Za-z0-9\"= ]{0,8}",
        attrs in proptest::collection::vec(
            ("[A-Za-z-]{1,8}", proptest::option::of("[ -:<-~]{0,10}")),
            0..4,
        ),
        noise in proptest::collection::vec(any::<u8>(), 0..12),
        at in any::<usize>(),
    ) {
        let attrs: String = attrs
            .iter()
            .map(|(k, v)| match v {
                Some(v) => format!("; {k}={v}"),
                None => format!("; {k}"),
            })
            .collect();
        let mut raw = format!(
            "HTTP/1.1 200 {reason}\r\nSet-Cookie: s={value}{attrs}\r\n\
             Cookie: c={value}\r\nHost: [::1]:80\r\n\r\n"
        )
        .into_bytes();
        let pos = at % (raw.len() + 1);
        let tail = raw.split_off(pos);
        raw.extend_from_slice(&noise);
        raw.extend_from_slice(&tail);
        for m in [HttpMessage::response(raw.clone()), HttpMessage::request(raw)] {
            for tk in m.tokens() {
                prop_assert!(!tk.span.is_empty() && tk.span.end <= m.len(), "{tk:?}");
            }
            laminar(&m)?;
        }
    }
}
