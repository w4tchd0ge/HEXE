//! The page builder: escaping, the HTML-or-text rule, the document's parts.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;

fn req(method: &str, headers: &str) -> HttpMessage {
    HttpMessage::request(
        format!("{method} http://shop.test/ HTTP/1.1\r\nHost: shop.test\r\n{headers}\r\n")
            .into_bytes(),
    )
}

fn sample() -> Page {
    Page::new(Tone::Failed, "Title <one>")
        .lead(Line::new().strong("host&co").text(" did a \"thing\"."))
        .action(Line::new().text("Open ").code("Settings › A › B").text("."))
        .action("Second option.")
        .note("Always <so>.")
        .details("raw: <script>alert('x')</script>\nline two\u{7}")
}

#[test]
fn every_dynamic_value_is_escaped() {
    let html = sample().html(&PageStyle::DARK);
    assert!(html.contains("<title>Title &lt;one&gt; · HEXE</title>"));
    assert!(html.contains("<h1>Title &lt;one&gt;</h1>"));
    assert!(html.contains("<p><strong>host&amp;co</strong> did a &quot;thing&quot;.</p>"));
    assert!(html.contains("<li>Open <code>Settings › A › B</code>.</li>"));
    assert!(html.contains("<p>Always &lt;so&gt;.</p>"));
    assert!(
        html.contains("<pre>raw: &lt;script&gt;alert(&#39;x&#39;)&lt;/script&gt;\nline two?</pre>")
    );
    assert!(!html.contains("<script"));
    assert_eq!(escape_html("a&<>\"'\u{1}\n"), "a&amp;&lt;&gt;&quot;&#39;??");
}

#[test]
fn the_document_is_self_contained() {
    for style in [PageStyle::DARK, PageStyle::LIGHT] {
        for tone in [Tone::Info, Tone::Refused, Tone::Failed] {
            let html = Page { tone, ..sample() }.html(&style);
            for banned in [
                "<script",
                "<img",
                "<link",
                "<iframe",
                "<object",
                "<form",
                "url(",
                "@import",
                "http://",
                "https://",
                "javascript:",
                " src=",
                " href=",
                " style=",
                " onload=",
            ] {
                // The sample's own details name `<script>` escaped; nothing
                // the builder writes may carry any of these.
                assert!(!html.contains(banned), "{banned} in {html}");
            }
            assert!(html.starts_with("<!doctype html>"));
            assert!(html.contains("<meta name=\"viewport\""));
            assert!(html.contains("monospace"));
        }
    }
}

#[test]
fn blocks_appear_only_when_filled_and_in_order() {
    let html = sample().html(&PageStyle::DARK);
    let at = |needle: &str| {
        html.find(needle)
            .unwrap_or_else(|| panic!("{needle}: {html}"))
    };
    assert!(at("<h1>") < at("<section class=\"do\">"));
    assert!(at("<h2>What you can do</h2>") < at("<section class=\"notes\">"));
    assert!(at("<section class=\"notes\">") < at("<h2>Technical details</h2>"));
    let bare = Page::new(Tone::Info, "t").lead("l").html(&PageStyle::DARK);
    assert!(!bare.contains("<section"), "{bare}");
}

#[test]
fn the_text_form_keeps_each_part_on_its_own_line() {
    assert_eq!(
        sample().plain(),
        "hexe: Title <one>\n\
         host&co did a \"thing\".\n\
         What you can do: Open Settings › A › B. Second option.\n\
         Always <so>.\n\
         Technical details: raw: <script>alert('x')</script> · line two?\n"
    );
    assert_eq!(Page::new(Tone::Info, "t\r\nx").plain(), "hexe: t??x\n");
}

#[test]
fn colours_come_from_the_style() {
    let dark = sample().html(&PageStyle::DARK);
    assert!(dark.contains(":root{color-scheme:dark}"));
    assert!(dark.contains("background:#16181d"));
    assert!(dark.contains("h1{margin:0 0 .75rem;font-size:1.25em;line-height:1.35;color:#f06c75}"));
    let light = Page {
        tone: Tone::Refused,
        ..sample()
    }
    .html(&PageStyle::LIGHT);
    assert!(light.contains(":root{color-scheme:light}"));
    assert!(light.contains("background:#f4f5f7"));
    assert!(light.contains("line-height:1.35;color:#8a5a00}"));
    assert!(!light.contains("#16181d"));
}

#[test]
fn a_shared_style_is_one_value_for_every_clone() {
    let a = SharedPageStyle::default();
    let b = a.clone();
    assert_eq!(b.get(), PageStyle::DARK);
    a.set(PageStyle::LIGHT);
    assert_eq!(b.get(), PageStyle::LIGHT);
    assert_eq!(a, b);
    assert_ne!(a, SharedPageStyle::default());
}

#[test]
fn responses_are_framed_and_locked_down() {
    let page = sample();
    for html in [true, false] {
        let r = page.response("403 Forbidden", "X-Test: 1\r\n", html, &PageStyle::DARK);
        assert_eq!(r.status_code(), Some(403));
        assert_eq!(r.header_value("x-test"), Some(&b"1"[..]));
        assert_eq!(r.header_value("cache-control"), Some(&b"no-store"[..]));
        assert_eq!(
            r.header_value("x-content-type-options"),
            Some(&b"nosniff"[..])
        );
        assert_eq!(
            r.header_value("content-security-policy"),
            Some(CSP.as_bytes())
        );
        let want = if html { HTML_TYPE } else { PLAIN_TYPE };
        assert_eq!(r.header_value("content-type"), Some(want.as_bytes()));
        assert_eq!(
            crate::net::h1::response_framing(&r, b"GET").ok(),
            Some(crate::net::h1::Framing::Length(r.body().len() as u64))
        );
    }
}

#[test]
fn only_a_request_a_person_looks_at_gets_html() {
    let nav = "Accept: text/html,application/xhtml+xml,*/*;q=0.8\r\n";
    for (method, headers, want) in [
        // Fetch metadata decides when it is there.
        ("GET", "Sec-Fetch-Mode: navigate\r\n", true),
        ("GET", "Sec-Fetch-Dest: document\r\nAccept: */*\r\n", true),
        ("POST", "Sec-Fetch-Mode: navigate\r\n", true),
        ("GET", "sec-fetch-mode:  NAVIGATE \r\n", true),
        (
            "GET",
            "Sec-Fetch-Mode: no-cors\r\nAccept: text/html\r\n",
            false,
        ),
        (
            "GET",
            "Sec-Fetch-Dest: image\r\nAccept: text/html\r\n",
            false,
        ),
        (
            "GET",
            "Sec-Fetch-Mode: cors\r\nSec-Fetch-Dest: empty\r\n",
            false,
        ),
        // Without it (plain-HTTP sites), `Accept` naming text/html does.
        ("GET", nav, true),
        ("GET", "Accept: TEXT/HTML ; q=0.9\r\n", true),
        ("GET", "Accept: text/html;q=0\r\n", false),
        ("GET", "Accept: text/html; Q=0.000\r\n", false),
        ("GET", "Accept: application/json, text/html-ish\r\n", false),
        // curl, tools, nothing at all.
        ("GET", "Accept: */*\r\n", false),
        ("GET", "Accept: text/*\r\n", false),
        ("GET", "", false),
        // Never a CONNECT.
        ("CONNECT", nav, false),
        ("CONNECT", "Sec-Fetch-Mode: navigate\r\n", false),
    ] {
        assert_eq!(
            wants_html(&req(method, headers)),
            want,
            "{method} {headers:?}"
        );
    }
}
