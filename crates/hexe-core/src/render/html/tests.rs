//! `html.text` / `html.source` tests: layout, links, charsets, the
//! hostile-HTML fixture (no escape reaches the output, nothing is
//! fetched), the caps, cancellation and property tests over any bytes.

use std::net::TcpListener;

use proptest::prelude::*;

use super::*;
use crate::http::display::is_hidden_char;

fn text_of(t: &StyledText) -> Vec<String> {
    t.lines
        .iter()
        .map(|l| l.spans.iter().map(|s| s.text.as_str()).collect())
        .collect()
}

fn lay(html: &str, width: u16) -> StyledText {
    html_text(html.as_bytes(), None, width, &CancellationToken::new()).expect("laid out")
}

fn source(body: &[u8], header: Option<&str>) -> StyledText {
    html_source(body, header, &CancellationToken::new()).expect("not cancelled")
}

/// No span holds a character a terminal would act on. Combining marks
/// are allowed only right after a visible base character, at most
/// [`MAX_COMBINING`] of them (R4 UX review).
fn assert_safe(t: &StyledText) {
    use crate::http::display::is_combining_mark;
    for l in &t.lines {
        for s in &l.spans {
            let mut marks = 0u8;
            let mut base = false;
            for c in s.text.chars() {
                if is_combining_mark(c) {
                    marks += 1;
                    assert!(
                        base && marks <= MAX_COMBINING,
                        "unsafe mark in {:?}",
                        s.text
                    );
                    continue;
                }
                assert!(!is_hidden_char(c) && c != '\t', "unsafe text {:?}", s.text);
                base = !c.is_whitespace();
                marks = 0;
            }
        }
    }
}

fn styled(t: &StyledText, style: TextStyle) -> Vec<String> {
    t.lines
        .iter()
        .flat_map(|l| &l.spans)
        .filter(|s| s.style == style)
        .map(|s| s.text.clone())
        .collect()
}

#[test]
fn lays_out_headings_lists_tables_and_links() {
    let t = lay(
        "<h1>Title</h1><p>Some <b>bold</b> and <em>soft</em> text with \
         <code>code</code>.</p><ul><li>one</li><li>two</li></ul>\
         <table><tr><th>k</th><th>v</th></tr><tr><td>a</td><td>1</td></tr></table>\
         <p>See <a href=\"https://example.test/x\">the docs</a>.</p>",
        60,
    );
    let all = text_of(&t).join("\n");
    assert!(all.contains("# Title"), "{all}");
    assert!(all.contains("* one") && all.contains("* two"), "{all}");
    assert!(all.contains("the docs[1]"), "{all}");
    assert!(all.contains("[1]: https://example.test/x"), "{all}");
    assert!(styled(&t, TextStyle::Strong)
        .iter()
        .any(|s| s.contains("bold")));
    assert!(styled(&t, TextStyle::Emphasis).iter().any(|s| s == "soft"));
    assert!(styled(&t, TextStyle::Code).iter().any(|s| s == "code"));
    assert!(styled(&t, TextStyle::Link)
        .iter()
        .any(|s| s.contains("the docs")));
    // Table cells sit on one row.
    assert!(text_of(&t)
        .iter()
        .any(|l| l.contains('a') && l.contains('1')));
    assert_safe(&t);
}

#[test]
fn wraps_to_the_width_asked() {
    let words = "lorem ipsum dolor sit amet ".repeat(40);
    for width in [20u16, 37, 80, 200] {
        let t = lay(&format!("<p>{words}</p>"), width);
        for l in text_of(&t) {
            assert!(l.chars().count() <= usize::from(width), "{width}: {l:?}");
        }
    }
    assert_eq!(lay("", 80).lines.len(), 1, "a note for an empty page");
    assert_eq!(text_of(&lay("", 80)), ["(no text on this page)"]);
}

#[test]
fn scripts_styles_and_templates_are_not_text() {
    let t = lay(
        "<style>p{color:red}</style><script>alert('SCRIPT')</script>\
         <template><p>TEMPLATE</p></template><p>shown</p>",
        80,
    );
    let all = text_of(&t).join("\n");
    assert!(all.contains("shown"));
    for hidden in ["color:red", "SCRIPT", "TEMPLATE"] {
        assert!(!all.contains(hidden), "{hidden} in {all}");
    }
}

/// The hostile fixture: every way a page can reach the network is in it,
/// pointing at a local listener; laying it out (and its source) opens
/// nothing, and no terminal sequence survives.
#[test]
fn hostile_fixture_fetches_nothing_and_escapes_everything() {
    let sink = TcpListener::bind("127.0.0.1:0").expect("bind");
    sink.set_nonblocking(true).expect("nonblocking");
    let addr = sink.local_addr().expect("addr").to_string();
    let mut page = include_str!("hostile.html")
        .replace("SINK", &addr)
        .into_bytes();
    // Raw bytes too: ESC, BEL, a C1 CSI and invalid UTF-8.
    page.extend_from_slice(b"<p>raw \x1b[2J\x1b]52;c;eA==\x07 \xc2\x9b31m \xff end</p>");
    let t = html_text(&page, Some("utf-8"), 80, &CancellationToken::new()).expect("laid out");
    let s = html_source(&page, Some("utf-8"), &CancellationToken::new()).expect("source");
    assert_safe(&t);
    assert_safe(&s);
    let all = text_of(&t).join("\n");
    // Text is shown, scripts did not run, escapes are visible.
    assert!(all.contains("Welcome"), "{all}");
    assert!(!all.contains("SCRIPT-RAN"), "{all}");
    assert!(!all.contains("TEMPLATE-CONTENT"), "{all}");
    assert!(all.contains("\\u{1b}[2J"), "{all}");
    assert!(all.contains("\\u{1b}]52;c;cGF3bmVk\\u{7}"), "{all}");
    // `&#x9b;` is windows-1252 `›` (HTML standard); the raw C1 byte pair
    // stays a control, escaped.
    assert!(all.contains("CSI ›31m"), "{all}");
    assert!(all.contains(" \\u{9b}31m "), "{all}");
    assert!(all.contains("user\\u{202e}gnp.exe"), "{all}");
    assert!(all.contains("a\\u{200b}b"), "{all}");
    // Links are listed, never followed (javascript: included, as text).
    assert!(all.contains("javascript:alert(1)"), "{all}");
    assert!(all.contains(&format!("http://{addr}/link")), "{all}");
    let escapes = styled(&t, TextStyle::Escape);
    assert!(escapes.iter().any(|e| e == "\\u{1b}"), "{escapes:?}");
    // The source view shows the raw ESC bytes as escapes.
    let src = text_of(&s).join("\n");
    assert!(src.contains("raw \\x1b[2J\\x1b]52;c;eA==\\x07"), "{src}");
    assert!(src.contains("\\xff end"), "{src}");
    // Nothing connected to the sink.
    std::thread::sleep(std::time::Duration::from_millis(50));
    match sink.accept() {
        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
        other => panic!("a render connected out: {other:?}"),
    }
}

#[test]
fn charset_from_header_meta_and_bom() {
    // windows-1251 from <meta>.
    let mut body = b"<meta charset=windows-1251><p>".to_vec();
    body.extend_from_slice(b"\xcf\xf0\xe8\xe2\xe5\xf2</p>");
    let t = html_text(&body, None, 80, &CancellationToken::new()).expect("ok");
    let all = text_of(&t).join("\n");
    assert!(all.contains("Привет"), "{all}");
    assert!(all.contains("Charset windows-1251 (from <meta>)"), "{all}");
    // The header beats <meta>.
    let body = "<meta charset=windows-1251><p>日本</p>".as_bytes();
    let (sjis, _, _) = encoding_rs::SHIFT_JIS.encode(std::str::from_utf8(body).unwrap_or(""));
    let t = html_text(&sjis, Some("shift_jis"), 80, &CancellationToken::new()).expect("ok");
    assert!(text_of(&t).join("\n").contains("日本"));
    // UTF-16LE with a BOM.
    let mut u16 = vec![0xff, 0xfe];
    for unit in "<p>wide ✓</p>".encode_utf16() {
        u16.extend_from_slice(&unit.to_le_bytes());
    }
    let t = html_text(&u16, None, 80, &CancellationToken::new()).expect("ok");
    let all = text_of(&t).join("\n");
    assert!(all.contains("wide ✓"), "{all}");
    assert!(all.contains("UTF-16LE (from byte-order mark)"), "{all}");
    // Plain UTF-8 needs no note.
    assert_eq!(text_of(&lay("<p>héllo</p>", 80)), ["héllo"]);
    // Undeclared and not UTF-8: windows-1252, with a note.
    let t = html_text(b"<p>caf\xe9</p>", None, 80, &CancellationToken::new()).expect("ok");
    assert_eq!(
        text_of(&t),
        ["Charset windows-1252 (nothing declared, not UTF-8)", "café"]
    );
}

#[test]
fn source_is_highlighted_and_charset_aware() {
    let s = source(b"<a href=\"x\">hi</a><!-- c -->", None);
    assert_eq!(text_of(&s), ["<a href=\"x\">hi</a><!-- c -->"]);
    let kinds: Vec<(String, TextStyle)> = s.lines[0]
        .spans
        .iter()
        .map(|sp| (sp.text.clone(), sp.style))
        .collect();
    use BodyTokenKind as K;
    assert_eq!(
        kinds,
        [
            ("<".into(), TextStyle::Markup(K::MarkupPunctuation)),
            ("a".into(), TextStyle::Markup(K::MarkupTagName)),
            (" ".into(), TextStyle::Markup(K::MarkupText)),
            ("href".into(), TextStyle::Markup(K::MarkupAttrName)),
            ("=".into(), TextStyle::Markup(K::MarkupPunctuation)),
            ("\"x\"".into(), TextStyle::Markup(K::MarkupAttrValue)),
            (">".into(), TextStyle::Markup(K::MarkupPunctuation)),
            ("hi".into(), TextStyle::Markup(K::MarkupText)),
            ("</".into(), TextStyle::Markup(K::MarkupPunctuation)),
            ("a".into(), TextStyle::Markup(K::MarkupTagName)),
            (">".into(), TextStyle::Markup(K::MarkupPunctuation)),
            ("<!-- c -->".into(), TextStyle::Markup(K::MarkupComment)),
        ]
    );
    // windows-1251 is decoded for display, with a note.
    let s = source(b"<p>\xcf\xf0\xe8\xe2\xe5\xf2</p>", Some("windows-1251"));
    assert_eq!(
        text_of(&s),
        ["Charset windows-1251 (from Content-Type)", "<p>Привет</p>"]
    );
    // Big sources are cut like the decoded body.
    let big = "<p>x</p>\n".repeat(TEXT_MAX_BYTES / 8);
    let s = source(big.as_bytes(), None);
    assert!(text_of(&s)
        .last()
        .is_some_and(|l| l.starts_with("… showing the first 256 KiB")));
}

#[test]
fn deep_nesting_is_cut_without_blowing_the_stack() {
    // Each shape, far past the caps; the test thread has the default
    // 2 MiB stack, like tokio's blocking pool.
    for (name, page) in [
        ("div", "<div>x".repeat(20_000)),
        ("blockquote", "<blockquote>x".repeat(5_000)),
        ("list", "<ul><li>x".repeat(5_000)),
        ("table", "<table><tr><td>x".repeat(2_000)),
        ("formatting", "<b>x</p>".repeat(5_000)),
        ("span", "<span>".repeat(20_000)),
    ] {
        let t = lay(&page, 80);
        let all = text_of(&t).join("\n");
        assert!(
            all.contains("nested deeper than 200 levels are not shown"),
            "{name}: {}",
            all.chars().rev().take(200).collect::<String>()
        );
        assert_safe(&t);
    }
}

#[test]
fn dom_pruning_caps_depth_and_nodes() {
    let opts = html2text::config::plain();
    let dom = opts
        .parse_html("<div>".repeat(150).as_bytes())
        .expect("parse");
    assert_eq!(prune(&dom.document), Pruned::default());
    // The parser's own nesting under the pre-pass cap, then pruned.
    let deep = format!("{}{}", "<table><tr><td>".repeat(100), "x");
    let dom = opts.parse_html(deep.as_bytes()).expect("parse");
    assert!(
        prune(&dom.document).depth,
        "html/body/table/tbody/tr/td… > 200"
    );
    let many = "<i></i>".repeat(MAX_HTML_NODES + 10);
    let dom = opts.parse_html(many.as_bytes()).expect("parse");
    let p = prune(&dom.document);
    assert!(p.nodes && !p.depth, "{p:?}");
    let mut count = 0;
    let mut stack = vec![std::rc::Rc::clone(&dom.document)];
    while let Some(n) = stack.pop() {
        count += 1;
        stack.extend(n.children.borrow().iter().cloned());
    }
    assert!(count <= MAX_HTML_NODES, "{count}");
}

#[test]
fn oversized_input_is_cut_with_a_note() {
    let page = format!("<p>{}</p>", "word ".repeat(MAX_HTML_TEXT_INPUT / 5 + 10));
    let t = lay(&page, 200);
    let last = text_of(&t).pop().unwrap_or_default();
    assert!(last.starts_with("… laid out the first 4 MiB"), "{last}");
}

#[test]
fn cancellation_stops_the_render() {
    let c = CancellationToken::new();
    c.cancel();
    assert_eq!(
        html_text(b"<p>x</p>", None, 80, &c),
        Err(RenderError::Cancelled)
    );
    assert!(html_source(b"<p>x</p>", None, &c).is_none());
}

#[test]
fn push_safe_escapes_and_keeps_styles() {
    let mut l = TextLine::default();
    push_safe(&mut l, "a\u{1b}[1m\tb\u{202e}", TextStyle::Link);
    let got: Vec<_> = l.spans.iter().map(|s| (s.text.as_str(), s.style)).collect();
    assert_eq!(
        got,
        [
            ("a", TextStyle::Link),
            ("\\u{1b}", TextStyle::Escape),
            ("[1m b", TextStyle::Link),
            ("\\u{202e}", TextStyle::Escape),
        ]
    );
}

#[tokio::test]
async fn renderers_run_off_the_caller_and_report_their_width() {
    let input = |body: &str, width| RenderInput {
        body: std::sync::Arc::from(body.as_bytes()),
        category: Category::Html,
        content_type: Some("text/html".into()),
        complete: true,
        charset: None,
        width,
        url: None,
    };
    assert!(HtmlTextRenderer.reflows());
    assert!(!HtmlSourceRenderer.reflows());
    assert_eq!(input("", 0).text_width(), crate::render::DEFAULT_TEXT_WIDTH);
    assert_eq!(input("", 5).text_width(), 20);
    assert_eq!(input("", 9999).text_width(), 400);
    let out = HtmlTextRenderer
        .render(
            input("<p>hi</p>", 40),
            &Limits::default(),
            CancellationToken::new(),
        )
        .await;
    let Ok(RenderOutput::Text(t)) = out else {
        panic!("{out:?}");
    };
    assert_eq!(text_of(&t), ["hi"]);
    let out = HtmlSourceRenderer
        .render(
            input("<p>hi</p>", 40),
            &Limits::default(),
            CancellationToken::new(),
        )
        .await;
    assert!(matches!(out, Ok(RenderOutput::Text(_))));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Any bytes, any width: no panic, and nothing unsafe in the output.
    #[test]
    fn any_bytes_are_safe(
        body in proptest::collection::vec(any::<u8>(), 0..1024),
        width in 0u16..500,
    ) {
        let c = CancellationToken::new();
        let t = html_text(&body, None, width, &c);
        prop_assert!(t.is_ok(), "{t:?}");
        if let Ok(t) = t {
            assert_safe(&t);
        }
        let s = html_source(&body, None, &c).expect("not cancelled");
        assert_safe(&s);
    }

    /// QA-240: tables with any spans lay out (a panic inside html2text
    /// would be contained, but as an `Err`, so this catches it).
    #[test]
    fn tables_with_spans_lay_out(
        s in "(<table>|</table>|<tr>|<td>|<th>|<thead>|<tbody>|<tfoot>|<caption>|<td colspan=[0-9]{1,4}>|<td rowspan=[0-9]{1,5}>|<th colspan=[0-9] rowspan=[0-9]>|x ){0,60}",
        width in 20u16..120,
    ) {
        let t = html_text(s.as_bytes(), None, width, &CancellationToken::new());
        prop_assert!(t.is_ok(), "{t:?}");
    }

    /// Tag soup: no panic, nothing unsafe.
    #[test]
    fn tag_soup_is_safe(
        s in "(<|>|/|div|p|b|a href=|li|td|tr|table|pre|h1|ul|ol|&#x1b;|&#|;|\"|'|x| |\t|\n|!--|-->|\u{202e}|\u{1b}){0,300}",
        width in 20u16..120,
    ) {
        let t = html_text(s.as_bytes(), None, width, &CancellationToken::new());
        prop_assert!(t.is_ok(), "{t:?}");
        if let Ok(t) = t {
            assert_safe(&t);
        }
    }
}

/// QA-234: every width a caller can pass lays out (html2text itself
/// refuses 0); a 1–5 column pane gets the narrowest layout, not an error.
#[test]
fn any_width_lays_out() {
    let deep = format!("{}word word", "<blockquote><ol><li>".repeat(60));
    for page in [
        "",
        "<p>hi</p>",
        "<table border=1><tr><td>a<td>b</table>",
        &deep,
    ] {
        for width in [0u16, 1, 2, 5, 19, 20, 400, 401, u16::MAX] {
            let t = html_text(page.as_bytes(), None, width, &CancellationToken::new());
            assert!(t.is_ok(), "{width} {page:?}: {t:?}");
        }
    }
    // 0 means "unknown": the default width, like `RenderInput::text_width`.
    let words = "lorem ipsum ".repeat(40);
    let at = |w| text_of(&lay(&format!("<p>{words}</p>"), w));
    assert_eq!(at(0), at(crate::render::DEFAULT_TEXT_WIDTH));
    assert_eq!(at(1), at(20));
    assert_eq!(at(u16::MAX), at(400));
}

/// QA review R4: no terminal-active character reaches the output, however
/// it is written: C1 controls raw, as references and from windows-1252,
/// bidi and invisible named references, NUL / surrogate / out-of-range
/// references, overlong UTF-8, and escapes in charsets with their own
/// ESC sequences.
#[test]
fn every_spelling_of_a_control_is_escaped() {
    let c = CancellationToken::new();
    let page = "<p>a&#x81;b&#129;c&#x9D;d\u{9b}e&rlm;f&lrm;g&NoBreak;h&zwj;i&shy;j\
                &#0;k&#xD800;l&#x110000;m&#x202E;n&#X1B;o&#00027p</p>\
                <a href=\"http://h/&#x1b;[2J&#x9b;\">x</a>";
    let t = html_text(page.as_bytes(), Some("utf-8"), 80, &c).expect("laid out");
    assert_safe(&t);
    let all = text_of(&t).join("\n");
    for want in [
        r"a\u{81}b\u{81}c\u{9d}d\u{9b}e",
        r"n\u{1b}o\u{1b}p",
        "k\u{fffd}l\u{fffd}m\\u{202e}n",
        // `&#x9b;` is windows-1252 `›` (HTML standard), also in links.
        r"http://h/\u{1b}[2J›",
    ] {
        assert!(all.contains(want), "{want:?} in {all}");
    }
    // windows-1252 has five undefined bytes, decoded to C1 controls.
    let t = html_text(
        b"<p>\x81\x8d\x8f\x90\x9d\x80</p>",
        Some("windows-1252"),
        80,
        &c,
    )
    .expect("laid out");
    assert_safe(&t);
    let all = text_of(&t).join("\n");
    assert!(all.contains(r"\u{81}\u{8d}\u{8f}\u{90}\u{9d}€"), "{all}");
    // Overlong and surrogate UTF-8 are U+FFFD, never a control.
    let t = html_text(b"<p>\xc0\x9b\xe0\x80\x9b\xed\xa0\x80x</p>", None, 80, &c).expect("laid out");
    assert_safe(&t);
    // ISO-2022-JP: ESC starts its own shifts; a stray one is never passed
    // on. UTF-7 is no WHATWG label: `+ABs-` stays text. UTF-16 by header.
    for (label, body) in [
        (
            "iso-2022-jp",
            &b"<p>\x1b[2J\x1b$B\x30\x21\x1b(B ok\x1b</p>"[..],
        ),
        ("utf-7", b"<p>+ABs-[2J</p>"),
        ("utf-16be", b"\0<\0p\0>\0\x1b\0[\0<\0/\0p\0>"),
    ] {
        let t = html_text(body, Some(label), 80, &c).expect("laid out");
        assert_safe(&t);
        assert_safe(&source(body, Some(label)));
    }
    let t = html_text(b"<p>+ABs-[2J</p>", Some("utf-7"), 80, &c).expect("laid out");
    assert_eq!(text_of(&t), ["+ABs-[2J"]);
}

/// QA review R4: a page's own Supplementary Private Use characters are
/// shown as what they are, never as a stand-in for another character,
/// in any order with real controls.
#[test]
fn private_use_characters_are_not_mistaken_for_stand_ins() {
    let first = char::from_u32(*shield::STANDS.start()).unwrap_or('?');
    let second = char::from_u32(shield::STANDS.start() + 1).unwrap_or('?');
    // BMP private use (U+E000) is printable: left as is.
    let t = lay(
        &format!("<p>{first}\u{1b}{second}&#xF0000;\u{e000}</p>"),
        80,
    );
    assert_safe(&t);
    assert_eq!(
        text_of(&t),
        ["\\u{f0000}\\u{1b}\\u{f0001}\\u{f0000}\u{e000}"]
    );
    let t = lay(&format!("<p>\u{1b}{second}{first}</p>"), 80);
    assert_eq!(text_of(&t), [r"\u{1b}\u{f0001}\u{f0000}"]);
}

#[test]
fn span_values_follow_the_html_standard_and_the_budget() {
    let mut budget = 2000;
    let mut cut = false;
    let mut v = |name, value: &str| span_value(name, value, 70_000, &mut budget, &mut cut);
    assert_eq!(v("class", "9"), None);
    assert_eq!(v("colspan", " +3x"), Some(3));
    assert_eq!(v("colspan", "0"), Some(1));
    assert_eq!(v("colspan", "-3"), Some(1));
    assert_eq!(v("colspan", ""), Some(1));
    assert_eq!(v("colspan", "99999999999999999999999"), Some(1000));
    // 2000 - 2 - 999 left: a capped rowspan does not fit, a small one does.
    assert_eq!(v("rowspan", "65535"), Some(1));
    assert_eq!(v("rowspan", "999"), Some(999));
    assert_eq!(v("rowspan", "2"), Some(2));
    assert_eq!(v("rowspan", "2"), Some(1));
    assert!(cut);
    assert_eq!(budget, 0);
    // A rowspan ends with its row group (and needs a row at all).
    let (mut budget, mut cut) = (100, false);
    assert_eq!(
        span_value("rowspan", "9", 3, &mut budget, &mut cut),
        Some(3)
    );
    assert_eq!(
        span_value("rowspan", "9", 0, &mut budget, &mut cut),
        Some(1)
    );
    assert_eq!((budget, cut), (98, false));
}

/// QA-240: `rowspan` makes html2text materialise a placeholder cell in
/// every row it covers, so 5 000 `<td rowspan=65534>` over 5 000 rows
/// (120 KB) took 28 s and 20 000 of each ran out of memory. Spans are
/// charged to a budget now; the page lays out quickly, with a note.
#[test]
fn rowspan_and_colspan_bombs_are_bounded() {
    let c = CancellationToken::new();
    let page = format!(
        "<table><tr>{}{}</table>",
        "<td rowspan=65534>y".repeat(5_000),
        "<tr><td>x".repeat(5_000)
    );
    let t0 = std::time::Instant::now();
    let t = html_text(page.as_bytes(), None, 80, &c).expect("laid out");
    assert!(
        t0.elapsed() < std::time::Duration::from_secs(20),
        "{:?}",
        t0.elapsed()
    );
    let all = text_of(&t).join("\n");
    assert!(
        all.contains("laid out unspanned"),
        "{}",
        &all[all.len().saturating_sub(300)..]
    );
    // `colspan=0` / junk used to reach html2text as 0 and panic in its
    // column remap (contained, but the page was lost); it is 1 now, as
    // in browsers.
    for page in [
        "<table><tr><td colspan=0>a<td>b<tr><td>c<td>d</table>",
        "<table><tr><td colspan=1000>x<td rowspan=65534>y</table>",
        // A rowspan past the last row of its group, next to a colspan,
        // made html2text panic too (any width, any size).
        "<table><tr><td colspan=2>a<td rowspan=3>b</table>",
        "<table><thead><tr><td colspan=3>h<td rowspan=5>x</thead><tbody><tr><td>a</table>",
        "<td rowspan=4 colspan=2>stray<table><caption><td rowspan=9>c</table>",
        "<table><tr><td colspan=99999999999999999999>x<td colspan=-3 rowspan=+2>y</table>",
    ] {
        let t = html_text(page.as_bytes(), None, 80, &c);
        assert!(t.is_ok(), "{page}: {t:?}");
    }
    // Ordinary spans are untouched (no note).
    let t = lay(
        "<table><tr><td rowspan=2>a<td colspan=2>b<tr><td>c<td>d</table>",
        80,
    );
    assert!(!text_of(&t).join("\n").contains("unspanned"));
    assert!(!crate::contain::is_contained());
}
