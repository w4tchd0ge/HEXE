//! What the proxy answers when it cannot serve a request (playtest D1):
//! the page a person sees ([`crate::page`]) and the short text body for
//! everything else, both built from the same [`ProxyErrorEvent`].

use super::events::{ProxyErrorEvent, ProxyErrorKind};
use crate::http::HttpMessage;
use crate::net::tls_words::{self, TlsReport};
use crate::net::NetError;
use crate::page::{self, Line, Page, SharedPageStyle, Tone};

/// The answer to the client for `error`: the status of its kind,
/// `X-Hexe-Error` naming it, `Connection: close`, and as the body the HTML
/// page when the request is one a person is looking at
/// ([`page::wants_html`]), else the text. `cause` is the upstream error
/// behind it, when there is one (it carries what the message flattens).
pub(super) fn error_page(
    style: &SharedPageStyle,
    error: &ProxyErrorEvent,
    cause: Option<&NetError>,
) -> HttpMessage {
    let (status, reason) = error.kind.status();
    let html = error.request.as_ref().is_some_and(page::wants_html);
    let (ctype, hardening, body) = if html {
        (
            page::HTML_TYPE,
            format!(
                "Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n\
                 Content-Security-Policy: {}\r\n",
                page::CSP
            ),
            document(error, cause).html(&style.get()),
        )
    } else {
        (page::PLAIN_TYPE, String::new(), text(error, cause))
    };
    let raw = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {ctype}\r\n\
         Content-Length: {}\r\nConnection: close\r\nX-Hexe-Error: {}\r\n{hardening}\r\n{body}",
        body.len(),
        error.kind.as_str()
    );
    HttpMessage::response(raw.into_bytes())
}

/// The short text body: `hexe: <message>`; for a failed upstream TLS
/// handshake the page's parts, each on its own line ([`Page::plain`]).
fn text(error: &ProxyErrorEvent, cause: Option<&NetError>) -> String {
    match tls_report(cause) {
        Some(report) => tls_document(&report).plain(),
        None => format!("hexe: {}\n", error.message),
    }
}

/// The parts of a failed upstream TLS handshake, if `cause` is one.
fn tls_report(cause: Option<&NetError>) -> Option<TlsReport> {
    match cause {
        Some(NetError::Tls { host, source }) => Some(tls_words::report(host, source)),
        _ => None,
    }
}

/// The upstream TLS failure page (playtest D1): what failed and with
/// whom, the cause in one sentence, what the user can do (the setting by
/// its Settings path), and the library's text apart as technical details.
fn tls_document(report: &TlsReport) -> Page {
    let mut page = Page::new(
        Tone::Failed,
        format!("Secure connection to {} failed", report.host),
    )
    .lead(sentence(report.kind.words()))
    .details(report.raw.as_str());
    for advice in report.kind.advice() {
        page = page.action(with_setting(advice));
    }
    page
}

/// `words` as a sentence: first letter upper case, a full stop.
fn sentence(words: &str) -> String {
    let mut chars = words.chars();
    let mut out: String = chars
        .next()
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default();
    out.push_str(chars.as_str());
    if !out.ends_with(['.', '?', '!']) {
        out.push('.');
    }
    out
}

/// `advice` as a line, the setting's path (or, where the sentence named
/// the setting already, its Settings section) set apart as a literal.
fn with_setting(advice: &str) -> Line {
    for literal in [tls_words::RELAX_PATH, tls_words::RELAX_SECTION] {
        if let Some((before, after)) = advice.split_once(literal) {
            return Line::new().text(before).code(literal).text(after);
        }
    }
    Line::from(advice)
}

/// The page for `error`.
fn document(error: &ProxyErrorEvent, cause: Option<&NetError>) -> Page {
    if let Some(report) = tls_report(cause) {
        return tls_document(&report);
    }
    let host = error
        .target
        .as_ref()
        .map_or_else(|| "the server".to_owned(), |t| t.host.clone());
    let message = error.message.as_str();
    let retry = "Reload the page to try again.";
    match error.kind {
        ProxyErrorKind::UpstreamConnect => {
            Page::new(Tone::Failed, format!("Could not connect to {host}"))
                .lead("HEXE could not open a connection to the server.")
                .action(
                    "Check the address and the port, and that the server is running and can be \
                     reached from this machine.",
                )
                .action(retry)
                .details(message)
        }
        ProxyErrorKind::UpstreamProxy => Page::new(
            Tone::Failed,
            format!("The upstream proxy did not get HEXE to {host}"),
        )
        .lead(
            "HEXE is set to reach this server through another proxy, and that failed. It did not \
             connect directly.",
        )
        .action("Check Settings › Upstream proxy; its Test button tries the proxy alone.")
        .action(retry)
        .details(message),
        ProxyErrorKind::UpstreamTimeout => {
            Page::new(Tone::Failed, format!("{host} did not answer in time"))
                .lead("HEXE sent the request on and gave up waiting for the server.")
                .action(retry)
                .details(message)
        }
        ProxyErrorKind::UpstreamProtocol => Page::new(
            Tone::Failed,
            format!("{host} sent an answer HEXE could not use"),
        )
        .lead("The answer was not valid HTTP, or the connection ended in the middle of it.")
        .action(retry)
        .details(message),
        ProxyErrorKind::UpstreamTls => {
            Page::new(Tone::Failed, format!("Secure connection to {host} failed"))
                .lead("HEXE could not set up TLS with the server.")
                .details(message)
        }
        ProxyErrorKind::Refused => Page::new(Tone::Refused, "Refused by HEXE").lead(message),
        ProxyErrorKind::BadRequest => {
            Page::new(Tone::Failed, "HEXE did not forward this request").lead(message)
        }
        ProxyErrorKind::HeadTooLarge => {
            Page::new(Tone::Failed, "Request head too large").lead(message)
        }
        ProxyErrorKind::BodyTooLarge => {
            Page::new(Tone::Failed, "Request body too large").lead(message)
        }
        ProxyErrorKind::ClientTls
        | ProxyErrorKind::CaExpired
        | ProxyErrorKind::Certificate
        | ProxyErrorKind::Io
        | ProxyErrorKind::Internal
        | ProxyErrorKind::ClientGone => Page::new(Tone::Failed, "HEXE proxy error").lead(message),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use crate::net::{h1, Scheme, Target};
    use crate::page::{PageStyle, Rgb};

    fn event(kind: ProxyErrorKind, message: &str, request: Option<&str>) -> ProxyErrorEvent {
        ProxyErrorEvent {
            id: None,
            client_addr: None,
            target: Some(Target::new(Scheme::Https, "shop.test", 443)),
            request: request.map(|r| HttpMessage::request(r.as_bytes().to_vec())),
            request_truncated: false,
            response: None,
            kind,
            message: message.to_owned(),
            wire: Default::default(),
        }
    }

    const NAV: &str = "GET / HTTP/1.1\r\nHost: shop.test\r\nAccept: text/html,*/*;q=0.8\r\n\r\n";
    const CURL: &str = "GET / HTTP/1.1\r\nHost: shop.test\r\nAccept: */*\r\n\r\n";

    #[test]
    fn error_pages_are_well_framed() {
        let style = SharedPageStyle::default();
        // No request was read, or a tool asked: the short text, as before.
        for request in [None, Some(CURL)] {
            let e = event(ProxyErrorKind::UpstreamTimeout, "timed out", request);
            let page = error_page(&style, &e, None);
            assert_eq!(page.status_code(), Some(504));
            assert_eq!(page.body(), b"hexe: timed out\n");
            assert_eq!(
                page.header_value("content-type"),
                Some(&b"text/plain; charset=utf-8"[..])
            );
            assert_eq!(
                h1::response_framing(&page, b"GET").ok(),
                Some(h1::Framing::Length(16))
            );
            assert!(h1::wants_close(&page));
        }
    }

    #[test]
    fn a_navigation_gets_the_html_page_with_the_same_status_and_tag() {
        let style = SharedPageStyle::default();
        let e = event(ProxyErrorKind::UpstreamTimeout, "timed out", Some(NAV));
        let page = error_page(&style, &e, None);
        assert_eq!(page.status_code(), Some(504));
        assert_eq!(
            page.header_value("x-hexe-error"),
            Some(&b"upstream-timeout"[..])
        );
        assert_eq!(
            page.header_value("content-type"),
            Some(&b"text/html; charset=utf-8"[..])
        );
        assert_eq!(
            page.header_value("content-security-policy"),
            Some(page::CSP.as_bytes())
        );
        assert!(h1::wants_close(&page));
        assert_eq!(
            h1::response_framing(&page, b"GET").ok(),
            Some(h1::Framing::Length(page.body().len() as u64))
        );
        let body = String::from_utf8_lossy(page.body()).into_owned();
        assert!(
            body.contains("<h1>shop.test did not answer in time</h1>"),
            "{body}"
        );
        assert!(body.contains(page::ACTIONS_HEADING), "{body}");
        assert!(body.contains("<pre>timed out</pre>"), "{body}");
    }

    #[test]
    fn a_hostile_host_or_error_text_cannot_inject_markup() {
        let style = SharedPageStyle::default();
        for kind in [
            ProxyErrorKind::BadRequest,
            ProxyErrorKind::HeadTooLarge,
            ProxyErrorKind::BodyTooLarge,
            ProxyErrorKind::UpstreamConnect,
            ProxyErrorKind::UpstreamTls,
            ProxyErrorKind::UpstreamTimeout,
            ProxyErrorKind::UpstreamProtocol,
            ProxyErrorKind::Refused,
            ProxyErrorKind::Certificate,
        ] {
            let mut e = event(
                kind,
                "</pre><script>alert(1)</script><img src=x onerror=\"y\">",
                Some(NAV),
            );
            e.target = Some(Target::new(
                Scheme::Https,
                "<svg/onload=alert(1)>.test\"'",
                443,
            ));
            let page = error_page(&style, &e, None);
            let body = String::from_utf8_lossy(page.body()).into_owned();
            for bad in ["<script", "<img", "<svg", "onerror=\"", "</pre><"] {
                assert!(!body.contains(bad), "{kind:?}: {bad} in {body}");
            }
            assert!(body.contains("&lt;script&gt;alert(1)"), "{kind:?}: {body}");
        }
    }

    #[test]
    fn the_served_colours_follow_the_shared_style() {
        let style = SharedPageStyle::default();
        let reader = style.clone();
        let e = event(ProxyErrorKind::UpstreamConnect, "refused", Some(NAV));
        let before = String::from_utf8_lossy(error_page(&reader, &e, None).body()).into_owned();
        assert!(
            before.contains(&PageStyle::DARK.background.to_string()),
            "{before}"
        );
        style.set(PageStyle {
            background: Rgb(1, 2, 3),
            danger: Rgb(0xaa, 0xbb, 0xcc),
            ..PageStyle::LIGHT
        });
        let after = String::from_utf8_lossy(error_page(&reader, &e, None).body()).into_owned();
        assert!(after.contains("background:#010203"), "{after}");
        assert!(after.contains("color:#aabbcc"), "{after}");
        assert!(!after.contains(&PageStyle::DARK.background.to_string()));
    }
    // ---- playtest D1: the upstream TLS failure page ----------------------

    use rustls::{CertificateError as C, Error as R};

    fn tls(host: &str, e: R) -> NetError {
        NetError::Tls {
            host: host.to_owned(),
            source: std::io::Error::new(std::io::ErrorKind::InvalidData, e),
        }
    }

    fn tls_event(cause: &NetError, request: Option<&str>) -> ProxyErrorEvent {
        event(
            ProxyErrorKind::from_net(cause),
            &format!("https://shop.test:443: {cause}"),
            request,
        )
    }

    /// The golden page: `tests/fixtures/pages/upstream-tls.html`. A wording
    /// or layout change shows up in review as a diff of that file; after a
    /// deliberate change, rewrite it with `HEXE_BLESS_PAGES=1 cargo test -p
    /// hexe-core --lib proxy::pages`.
    #[test]
    fn the_tls_failure_page_matches_its_golden_file() {
        let cause = tls("expired.shop.test", R::InvalidCertificate(C::Expired));
        let page = error_page(
            &SharedPageStyle::default(),
            &tls_event(&cause, Some(NAV)),
            Some(&cause),
        );
        let html = String::from_utf8_lossy(page.body()).into_owned();
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/pages/upstream-tls.html"
        );
        if std::env::var_os("HEXE_BLESS_PAGES").is_some_and(|v| !v.is_empty()) {
            std::fs::write(path, &html).unwrap();
        }
        let golden = std::fs::read_to_string(path).unwrap_or_default();
        assert_eq!(html, golden, "the page differs from {path}");
    }

    #[test]
    fn the_tls_failure_page_has_title_cause_instructions_and_details_apart() {
        let cause = tls("expired.shop.test", R::InvalidCertificate(C::Expired));
        let page = error_page(
            &SharedPageStyle::default(),
            &tls_event(&cause, Some(NAV)),
            Some(&cause),
        );
        assert_eq!(page.status_code(), Some(502));
        assert_eq!(
            page.header_value("x-hexe-error"),
            Some(&b"upstream-tls"[..])
        );
        let html = String::from_utf8_lossy(page.body()).into_owned();
        let at = |needle: &str| {
            html.find(needle)
                .unwrap_or_else(|| panic!("{needle}: {html}"))
        };
        let title = at("<h1>Secure connection to expired.shop.test failed</h1>");
        let cause_at = at("<p>The server&#39;s certificate has expired.</p>");
        let block = at("<section class=\"do\">\n<h2>What you can do</h2>");
        let setting = at(
            "<li>Verify upstream TLS is on in this project. To test this host anyway, turn it \
             off in <code>Settings › Proxy</code> (HEXE ships with it off).</li>",
        );
        let scope = at(
            "<li>The setting applies after HEXE restarts, and to every host, not only this \
             one.</li>",
        );
        let details = at(
            "<section class=\"details\">\n<h2>Technical details</h2>\n<pre>invalid peer \
             certificate: Expired</pre>",
        );
        assert!(title < cause_at && cause_at < block && block < setting);
        assert!(setting < scope && scope < details);
        // The raw text is in the details only, never in the cause.
        assert_eq!(
            html.matches("invalid peer certificate").count(),
            1,
            "{html}"
        );
    }

    #[test]
    fn the_tls_text_keeps_the_same_parts_on_separate_lines() {
        let cause = tls("expired.shop.test", R::InvalidCertificate(C::Expired));
        for request in [None, Some(CURL)] {
            let page = error_page(
                &SharedPageStyle::default(),
                &tls_event(&cause, request),
                Some(&cause),
            );
            assert_eq!(
                page.header_value("content-type"),
                Some(&b"text/plain; charset=utf-8"[..])
            );
            assert_eq!(
                page.header_value("x-hexe-error"),
                Some(&b"upstream-tls"[..])
            );
            assert_eq!(
                String::from_utf8_lossy(page.body()),
                "hexe: Secure connection to expired.shop.test failed\n\
                 The server's certificate has expired.\n\
                 What you can do: Verify upstream TLS is on in this project. To test this host \
                 anyway, turn it off in Settings › Proxy (HEXE ships with it off). The setting \
                 applies after HEXE restarts, and to every host, not only this one.\n\
                 Technical details: invalid peer certificate: Expired\n"
            );
        }
    }

    #[test]
    fn a_failure_that_is_not_about_the_certificate_does_not_name_the_switch_as_a_fix() {
        let cause = tls(
            "shop.test",
            R::InvalidMessage(rustls::InvalidMessage::InvalidContentType),
        );
        let page = error_page(
            &SharedPageStyle::default(),
            &tls_event(&cause, Some(NAV)),
            Some(&cause),
        );
        let html = String::from_utf8_lossy(page.body()).into_owned();
        assert!(html.contains("did not answer with TLS"), "{html}");
        assert!(html.contains("What you can do"), "{html}");
        assert!(!html.contains("turn off"), "{html}");
        assert!(html.contains("Technical details"), "{html}");
    }

    #[test]
    fn a_hostile_server_name_or_tls_error_text_is_escaped() {
        let cause = NetError::Tls {
            host: "<img src=x>.test".to_owned(),
            source: std::io::Error::other("</pre><script>alert(1)</script>"),
        };
        let page = error_page(
            &SharedPageStyle::default(),
            &tls_event(&cause, Some(NAV)),
            Some(&cause),
        );
        let html = String::from_utf8_lossy(page.body()).into_owned();
        assert!(
            !html.contains("<img") && !html.contains("<script"),
            "{html}"
        );
        assert!(html.contains("&lt;img src=x&gt;.test"), "{html}");
        assert!(html.contains("&lt;/pre&gt;&lt;script&gt;"), "{html}");
    }

    // ---- playtest D3: a server limited to old TLS versions ----------------

    #[test]
    fn the_page_for_an_old_only_server_says_hexe_cannot_connect_and_why_not() {
        let cause = tls(
            "legacy.test",
            R::PeerIncompatible(rustls::PeerIncompatible::ServerDoesNotSupportTls12Or13),
        );
        let event = tls_event(&cause, Some(NAV));
        // The event's text (the TUI's toast and the failed row) says it too.
        assert!(
            event.message.contains(
                "the server only offers a TLS/SSL version older than TLS 1.2, which HEXE cannot \
                 speak"
            ),
            "{}",
            event.message
        );
        assert!(
            event
                .message
                .contains("cannot connect to servers limited to TLS 1.0, TLS 1.1 or SSLv3 today"),
            "{}",
            event.message
        );
        let page = error_page(&SharedPageStyle::default(), &event, Some(&cause));
        assert_eq!(page.status_code(), Some(502));
        let html = String::from_utf8_lossy(page.body()).into_owned();
        assert!(
            html.contains("<h1>Secure connection to legacy.test failed</h1>"),
            "{html}"
        );
        assert!(
            html.contains(
                "<p>The server only offers a TLS/SSL version older than TLS 1.2, which HEXE \
                 cannot speak.</p>"
            ),
            "{html}"
        );
        assert!(
            html.contains(
                "<li>HEXE cannot connect to servers limited to TLS 1.0, TLS 1.1 or SSLv3 today"
            ),
            "{html}"
        );
        assert!(
            html.contains(
                "<li>Changing <code>Settings › Proxy › Verify upstream TLS</code> does not help"
            ),
            "{html}"
        );
        assert!(!html.contains("turn off"), "{html}");
        assert!(
            html.contains("<pre>peer is incompatible: ServerDoesNotSupportTls12Or13</pre>"),
            "{html}"
        );
    }

    #[test]
    fn a_cipher_mismatch_has_its_own_page_text() {
        let cause = tls(
            "legacy.test",
            R::AlertReceived(rustls::AlertDescription::InsufficientSecurity),
        );
        let page = error_page(
            &SharedPageStyle::default(),
            &tls_event(&cause, Some(NAV)),
            Some(&cause),
        );
        let html = String::from_utf8_lossy(page.body()).into_owned();
        assert!(
            html.contains("<p>The server and HEXE have no cipher suite in common.</p>"),
            "{html}"
        );
        assert!(!html.contains("older than TLS 1.2"), "{html}");
        assert!(html.contains("does not help"), "{html}");
    }
}
