//! Settings types: hard maxima, clamping, choices.

use super::*;
use proptest::prelude::*;

/// Renderer audit D1: the document URL a page renderer is given.
#[test]
fn document_urls_are_absolute_http_and_clean() {
    use crate::net::{Scheme, Target};
    let http = Target::new(Scheme::Http, "shop.example", 8080);
    let https = Target::new(Scheme::Https, "shop.example", 443);
    let v6 = Target::new(Scheme::Http, "::1", 80);
    for (target, path, want) in [
        (&http, "/a/b?x=1", Some("http://shop.example:8080/a/b?x=1")),
        (&https, "/", Some("https://shop.example/")),
        (&v6, "/x", Some("http://[::1]/x")),
        // Absolute-form: the path and query are kept, the target wins.
        (
            &https,
            "http://other.example/p?q",
            Some("https://shop.example/p?q"),
        ),
        // The fragment never reaches the renderer.
        (&https, "/a#frag", Some("https://shop.example/a")),
        // Not a document's URL.
        (&https, "*", None),
        (&https, "shop.example:443", None),
        (&https, "http://other.example", None),
        (&https, "/a b", None),
        (&https, "/a\r\nX: y", None),
        (&https, "/a\u{202e}", None),
    ] {
        assert_eq!(document_url(target, path).as_deref(), want, "{path:?}");
    }
    let req = crate::http::HttpMessage::request(&b"GET /r?x HTTP/1.1\r\nHost: h\r\n\r\n"[..]);
    assert_eq!(
        document_url_of(&http, &req).as_deref(),
        Some("http://shop.example:8080/r?x")
    );

    for bad in [
        "ftp://shop.example/",
        "file:///etc/passwd",
        "javascript:alert(1)",
        "about:blank",
        "/relative",
        "http://",
        "http://user:pw@shop.example/",
        "http://shop.example\\@evil.example/",
        "http://shop.example:99999/",
        "http://shop.example/\u{0}",
    ] {
        assert_eq!(clean_document_url(bad), None, "{bad:?}");
    }
    let long = format!("http://shop.example/{}", "a".repeat(MAX_DOCUMENT_URL));
    assert_eq!(clean_document_url(&long), None);
    assert_eq!(
        clean_document_url("http://Shop.Example/a?b#c").as_deref(),
        Some("http://Shop.Example/a?b")
    );
}

#[test]
fn defaults_are_within_the_hard_maxima() {
    let (clamped, changed) = Limits::default().clamped();
    assert_eq!(clamped, Limits::default());
    assert!(changed.is_empty(), "{changed:?}");
    assert!(RenderSettings::default().cache_bytes <= HARD_MAX_CACHE);
    assert_eq!(
        RenderSettings::default().sanitized(),
        RenderSettings::default()
    );
}

#[test]
fn clamping_reports_what_changed() {
    let asked = Limits {
        max_body_html: 0,
        pdf_dpi: 10,
        max_images: 500,
        ..Limits::default()
    };
    let (got, changed) = asked.clamped();
    assert_eq!(got.max_body_html, 1);
    assert_eq!(got.pdf_dpi, MIN_PDF_DPI);
    assert_eq!(got.max_images, HARD_MAX_IMAGES);
    assert_eq!(
        changed.iter().map(|c| c.field).collect::<Vec<_>>(),
        ["max_body_mb.html", "max_images", "pdf.dpi"]
    );
    let mut s = RenderSettings::default();
    s.chromium.viewport = Viewport::Px(10_000);
    assert_eq!(
        s.sanitized().chromium.viewport,
        Viewport::Px(*VIEWPORT_PX.end())
    );
}

#[test]
fn categories_round_trip_their_keys() {
    for c in Category::ALL {
        assert_eq!(Category::from_key(c.key()), Some(c));
    }
    assert_eq!(Category::from_key("png"), None);
    let mut choices = Choices::default();
    choices.set(Category::Pdf, Choice::Off);
    choices.set(Category::Other, Choice::Off);
    assert_eq!(choices.get(Category::Pdf), Choice::Off);
    assert_eq!(choices.get(Category::Other), Choice::Auto, "other is auto");
    assert_eq!(Choice::Renderer("body".into()).as_str(), "body");
}

#[test]
fn decode_budget_covers_every_cap() {
    let l = Limits::default();
    assert_eq!(l.decode_budget(), l.max_body_pdf);
    assert!(Category::ALL
        .iter()
        .filter_map(|c| l.max_body(*c))
        .all(|m| m <= l.decode_budget()));
}

/// R10: only the per-project `history+live-in-scope` policy may fetch live;
/// both it and `history-only` serve images (from a source), `none` does not.
#[test]
fn image_policy_live_and_serving_flags() {
    assert!(!ImagePolicy::None.allows_live());
    assert!(!ImagePolicy::HistoryOnly.allows_live());
    assert!(ImagePolicy::HistoryLiveInScope.allows_live());

    assert!(!ImagePolicy::None.serves_images());
    assert!(ImagePolicy::HistoryOnly.serves_images());
    assert!(ImagePolicy::HistoryLiveInScope.serves_images());

    assert_eq!(ImagePolicy::None.key(), "none");
    assert_eq!(ImagePolicy::HistoryOnly.key(), "history-only");
    assert_eq!(
        ImagePolicy::HistoryLiveInScope.key(),
        "history+live-in-scope"
    );
    // The default is the zero-egress history-only policy.
    assert_eq!(ImagePolicy::default(), ImagePolicy::HistoryOnly);
}

proptest! {
    /// Whatever is asked for, no limit ends up above its hard maximum.
    #[test]
    fn clamped_limits_never_exceed_hard_maxima(
        html in any::<u64>(), svg in any::<u64>(), pdf in any::<u64>(), image in any::<u64>(),
        images in any::<u32>(), secs in any::<u64>(), pages in any::<u32>(), dpi in any::<u32>(),
    ) {
        let (l, _) = Limits {
            max_body_html: html,
            max_body_svg: svg,
            max_body_pdf: pdf,
            max_body_image: image,
            max_images: images,
            timeout: std::time::Duration::from_secs(secs),
            pdf_max_pages: pages,
            pdf_dpi: dpi,
        }
        .clamped();
        prop_assert!((1..=HARD_MAX_BODY_HTML).contains(&l.max_body_html));
        prop_assert!((1..=HARD_MAX_BODY_SVG).contains(&l.max_body_svg));
        prop_assert!((1..=HARD_MAX_BODY_PDF).contains(&l.max_body_pdf));
        prop_assert!((1..=HARD_MAX_BODY_IMAGE).contains(&l.max_body_image));
        prop_assert!(l.max_images <= HARD_MAX_IMAGES);
        prop_assert!(l.timeout <= HARD_MAX_TIMEOUT && !l.timeout.is_zero());
        prop_assert!((1..=HARD_MAX_PDF_PAGES).contains(&l.pdf_max_pages));
        prop_assert!((MIN_PDF_DPI..=HARD_MAX_PDF_DPI).contains(&l.pdf_dpi));
        prop_assert!(l.decode_budget() <= HARD_MAX_BODY_PDF.max(HARD_MAX_BODY_IMAGE));
    }
}
