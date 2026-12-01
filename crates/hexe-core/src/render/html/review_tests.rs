//! R4 UX review fixes: forms, the link list, escapes padded in tables,
//! nested lists, combining marks, NUL, the `cut` hint.

use super::*;

fn lay(html: &str, width: u16) -> StyledText {
    html_text(html.as_bytes(), None, width, &CancellationToken::new()).expect("laid out")
}

fn text_of(t: &StyledText) -> Vec<String> {
    t.lines
        .iter()
        .map(|l| l.spans.iter().map(|s| s.text.as_str()).collect())
        .collect()
}

fn spans(t: &StyledText) -> Vec<Vec<(String, TextStyle)>> {
    t.lines
        .iter()
        .map(|l| l.spans.iter().map(|s| (s.text.clone(), s.style)).collect())
        .collect()
}

/// Must 1: a form row and control labels in the form style, hidden values
/// kept, escapes inside them still escapes.
#[test]
fn forms_are_shown_with_their_fields() {
    let t = lay(
        r#"<form action="/session" method="post">
<label>Email <input name="email" type="email"></label>
<label>Password <input name="password" type="password"></label>
<input type="hidden" name="csrf" value="7f3a9c">
<button>Sign in</button></form>"#,
        80,
    );
    let all = spans(&t);
    let form: Vec<String> = all
        .iter()
        .flatten()
        .filter(|(_, s)| *s == TextStyle::Form)
        .map(|(t, _)| t.clone())
        .collect();
    assert_eq!(
        form,
        [
            "form POST /session",
            "[input: email]",
            "[password: password]",
            "[hidden: csrf=7f3a9c]",
            "[button: Sign in]"
        ],
        "{all:?}"
    );
    // The row is a line of its own.
    assert_eq!(text_of(&t)[0], "form POST /session");

    let t = lay(
        "<form><input type=hidden name=x value='a&#x1b;[2J\u{202e}b'></form>",
        80,
    );
    let all = spans(&t);
    let flat: Vec<(String, TextStyle)> = all.into_iter().flatten().collect();
    assert!(
        flat.contains(&("\\u{1b}".into(), TextStyle::Escape)),
        "{flat:?}"
    );
    assert!(
        flat.contains(&("\\u{202e}".into(), TextStyle::Escape)),
        "{flat:?}"
    );
    assert!(
        flat.contains(&("[hidden: x=a".into(), TextStyle::Form)),
        "{flat:?}"
    );
}

/// A page cannot fake a form row with the marker characters.
#[test]
fn marker_characters_in_a_page_are_escapes() {
    let t = lay(
        "<p>\u{10fff3}fake form\u{10fff4} \u{10fff1}x\u{10fff2}</p>",
        80,
    );
    let flat: Vec<(String, TextStyle)> = spans(&t).into_iter().flatten().collect();
    assert!(flat.iter().all(|(_, s)| *s != TextStyle::Form), "{flat:?}");
    assert!(text_of(&t)[0].contains("\\u{10fff3}fake form"), "{flat:?}");
}

/// Should: the link list is muted under a separator; `[n]: target`.
#[test]
fn the_link_list_is_muted_under_a_heading() {
    let t = lay(
        "<p><a href=/a>A</a> and <a href='https://x.test/b'>B</a></p>",
        80,
    );
    let text = text_of(&t);
    let n = text.len();
    assert_eq!(
        text.get(n - 3..).map(<[String]>::to_vec),
        Some(vec![
            LINKS_HEADING.to_owned(),
            "[1]: /a".to_owned(),
            "[2]: https://x.test/b".to_owned()
        ])
    );
    for l in t.lines.iter().skip(n - 3) {
        assert!(l.spans.iter().all(|s| s.style == TextStyle::Muted));
    }
    assert_eq!(footnote_number("[12]: x"), Some(12));
    assert_eq!(footnote_number("[a]: x"), None);
    assert_eq!(footnote_number("[1] x"), None);
}

/// Should: an escape takes its drawn width in table layout, so the
/// column rule stays straight.
#[test]
fn escapes_keep_table_rules_straight() {
    let t = lay(
        "<table><tr><td>a&#x1b;b</td><td>c</td></tr><tr><td>xx</td><td>y</td></tr></table>",
        80,
    );
    let rule_cols: Vec<usize> = text_of(&t)
        .iter()
        .filter_map(|l| l.chars().position(|c| "│┬┼┴".contains(c)))
        .collect();
    assert!(rule_cols.len() >= 4, "{:?}", text_of(&t));
    assert!(
        rule_cols.windows(2).all(|w| w[0] == w[1]),
        "{:?}",
        text_of(&t)
    );
}

/// QA-391: a table cell carrying a combining mark past the draw cap (so it
/// is escaped) keeps the column rules straight — the escaped mark is padded
/// to its drawn width in the layout. The rule's **display column** is
/// compared, since the drawn marks are zero-width characters.
#[test]
fn escaped_combining_marks_keep_table_rules_straight() {
    use unicode_width::UnicodeWidthChar;
    let t = lay(
        "<table border=1>\
         <tr><td>e\u{301}\u{302}\u{303}x</td><td>b</td></tr>\
         <tr><td>\u{1b}zz</td><td>c</td></tr>\
         <tr><td>plain</td><td>dd</td></tr></table>",
        80,
    );
    let rule_col = |line: &str| -> Option<usize> {
        let mut col = 0usize;
        for c in line.chars() {
            if "│┬┼┴".contains(c) {
                return Some(col);
            }
            col += c.width().unwrap_or(0);
        }
        None
    };
    let cols: Vec<usize> = text_of(&t).iter().filter_map(|l| rule_col(l)).collect();
    assert!(cols.len() >= 4, "{:?}", text_of(&t));
    assert!(
        cols.windows(2).all(|w| w[0] == w[1]),
        "rules at {cols:?}: {:?}",
        text_of(&t)
    );
}

/// Should: nested lists are indented per level.
#[test]
fn nested_lists_are_indented() {
    let t = lay(
        "<ul><li>one<ul><li>inner<ol><li>deep</ol></ul><li>two</ul>",
        80,
    );
    assert_eq!(text_of(&t), ["* one", "  * inner", "    1. deep", "* two"]);
}

/// Should: up to two combining marks on a base letter are drawn, more
/// are escaped, and one with no base is escaped; NUL is `\u{0}`.
#[test]
fn combining_marks_and_nul() {
    let t = lay("<p>e\u{301}\u{301}\u{301}x \u{301}y NUL&#0; raw\0</p>", 80);
    let flat: Vec<(String, TextStyle)> = spans(&t).into_iter().flatten().collect();
    assert_eq!(
        flat[0],
        ("e\u{301}\u{301}".into(), TextStyle::Plain),
        "{flat:?}"
    );
    assert_eq!(flat[1], ("\\u{301}".into(), TextStyle::Escape), "{flat:?}");
    // After a space, a mark has no base.
    assert!(flat.contains(&("\\u{301}".into(), TextStyle::Escape)));
    let escapes = flat
        .iter()
        .filter(|(t, s)| *s == TextStyle::Escape && t == "\\u{0}")
        .count();
    assert_eq!(escapes, 2, "{flat:?}");
    // The source view keeps the editor's model: every mark escaped.
    let s = html_source("e\u{301}".as_bytes(), None, &CancellationToken::new()).expect("ok");
    assert_eq!(text_of(&s), ["e\\u{301}"]);
}

/// Should: cut output says so for the header row.
#[test]
fn cut_output_carries_a_hint() {
    assert_eq!(lay("<p>x</p>", 80).cut, None);
    let big = format!("<p>{}</p>", "word ".repeat(MAX_HTML_TEXT_INPUT / 5 + 10));
    let t = lay(&big, 200);
    assert_eq!(
        t.cut,
        Some(format!(
            "4.0 MiB of {}",
            crate::render::human_size(big.len())
        ))
    );
    let src = "<p>x</p>\n".repeat(TEXT_MAX_BYTES / 8);
    let s = html_source(src.as_bytes(), None, &CancellationToken::new()).expect("ok");
    assert_eq!(
        s.cut,
        Some(format!(
            "256 KiB of {}",
            crate::render::human_size(src.len())
        ))
    );
    assert_eq!(crate::render::human_size(812), "812 B");
    assert_eq!(crate::render::human_size(300 * 1024), "300 KiB");
    assert_eq!(crate::render::human_size(1_300_000), "1.2 MiB");
}
