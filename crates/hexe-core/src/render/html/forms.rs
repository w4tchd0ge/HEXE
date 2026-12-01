//! Form controls in `html.text` (R4 UX review, must 1).
//!
//! `html2text` draws no form controls, but a form's method, action,
//! field names and hidden values are what a tester looks for. Before
//! parsing, [`annotate_forms`] writes them into the page as text between
//! marker characters ([`super::shield::MARKERS`]); the renderer draws that
//! text in [`TextStyle::Form`](crate::render::TextStyle::Form):
//!
//! ```text
//! form POST /session
//! Email [input: email] Password [password: password] [hidden: csrf=7f3a9c]
//! [button: Sign in]
//! ```
//!
//! Values come from the attributes as written (character references are
//! decoded by the parser as usual; `<` is escaped so a value cannot open a
//! tag). Runs after [`super::shield::shield`], so every hidden character
//! in a value is already a stand-in and comes out as an escape, and the
//! page's own marker characters cannot fake a form row. Values longer than
//! [`MAX_VALUE`] characters (a `__VIEWSTATE`) are cut with `…`.

use std::borrow::Cow;

use super::nest::{find, find_end_tag, tag_end, tag_name};

/// Starts a bracketed form label; drawn as `[`.
pub const OPEN: char = '\u{10FFF1}';
/// Ends a bracketed form label; drawn as `]`.
pub const CLOSE: char = '\u{10FFF2}';
/// Starts an unbracketed form row (`form POST /x`); not drawn.
pub const ROW: char = '\u{10FFF3}';
/// Ends an unbracketed form row; not drawn.
pub const ROW_END: char = '\u{10FFF4}';

/// Longest attribute value shown, characters.
pub const MAX_VALUE: usize = 120;

/// Elements whose content is text to the parser.
const RAW_TEXT: &[&str] = &[
    "script", "style", "title", "xmp", "iframe", "noembed", "noframes",
];

/// `src` with form rows and control labels written in (see the
/// [module docs](self)).
pub fn annotate_forms(src: &str) -> Cow<'_, str> {
    let b = src.as_bytes();
    let n = b.len();
    let at = |i: usize| b.get(i).copied();
    let mut out: Option<String> = None;
    let mut copied = 0usize;
    // (insert at, text), in order.
    let emit = |pos: usize, text: &str, out: &mut Option<String>, copied: &mut usize| {
        let o = out.get_or_insert_with(|| String::with_capacity(src.len() + 256));
        o.push_str(src.get(*copied..pos).unwrap_or_default());
        o.push_str(text);
        *copied = pos;
    };
    let mut buttons = 0usize;
    let mut i = 0usize;
    while i < n {
        let Some(rel) = b.get(i..).and_then(|r| r.iter().position(|&c| c == b'<')) else {
            break;
        };
        i += rel;
        let rest = b.get(i..).unwrap_or_default();
        if rest.starts_with(b"<!--") {
            i = find(b, i + 4, b"-->").map_or(n, |e| e + 3);
        } else if rest.starts_with(b"<!") || rest.starts_with(b"<?") {
            i = find(b, i + 2, b">").map_or(n, |e| e + 1);
        } else if rest.starts_with(b"</") && at(i + 2).is_some_and(|c| c.is_ascii_alphabetic()) {
            let (name, j) = tag_name(b, i + 2);
            if name == "button" && buttons > 0 {
                buttons -= 1;
                emit(i, &CLOSE.to_string(), &mut out, &mut copied);
            }
            i = tag_end(b, j).0;
        } else if at(i + 1).is_some_and(|c| c.is_ascii_alphabetic()) {
            let start = i;
            let (name, j) = tag_name(b, i + 1);
            let (end, _) = tag_end(b, j);
            i = end;
            let attrs = || attributes(b.get(j..end).unwrap_or_default());
            match name.as_str() {
                "plaintext" => break,
                "form" => {
                    let a = attrs();
                    let method = get(&a, "method")
                        .filter(|m| !m.trim().is_empty())
                        .map_or("GET".to_owned(), |m| m.trim().to_ascii_uppercase());
                    let mut row = format!("form {}", clip(&method));
                    if let Some(action) = get(&a, "action") {
                        row.push(' ');
                        row.push_str(&clip(action.trim()));
                    }
                    emit(
                        end,
                        &format!("<div>{ROW}{row}{ROW_END}</div>"),
                        &mut out,
                        &mut copied,
                    );
                }
                "input" => {
                    let a = attrs();
                    emit(
                        end,
                        &format!("{OPEN}{}{CLOSE} ", input_label(&a)),
                        &mut out,
                        &mut copied,
                    );
                }
                "button" => {
                    buttons += 1;
                    emit(end, &format!("{OPEN}button: "), &mut out, &mut copied);
                }
                "select" | "textarea" => {
                    let a = attrs();
                    let what = get(&a, "name").map_or("", |v| v);
                    emit(
                        start,
                        &format!("{OPEN}{name}: {}{CLOSE} ", clip(what)),
                        &mut out,
                        &mut copied,
                    );
                    if name == "textarea" {
                        i = find_end_tag(b, i, b"textarea").unwrap_or(n);
                    }
                }
                raw if RAW_TEXT.contains(&raw) => {
                    i = find_end_tag(b, i, raw.as_bytes()).unwrap_or(n);
                }
                _ => {}
            }
        } else {
            i += 1;
        }
    }
    match out {
        Some(mut o) => {
            o.push_str(src.get(copied..).unwrap_or_default());
            Cow::Owned(o)
        }
        None => Cow::Borrowed(src),
    }
}

/// `[input: email]`, `[password: password]`, `[hidden: csrf=7f3a9c]`,
/// `[button: Sign in]`, `[checkbox: remember=on]`: the inside of the
/// brackets.
fn input_label(a: &[(String, String)]) -> String {
    let kind = get(a, "type")
        .map(|t| t.trim().to_ascii_lowercase())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| "text".to_owned());
    let name = get(a, "name").map(str::trim).filter(|s| !s.is_empty());
    let value = get(a, "value").filter(|s| !s.is_empty());
    let named = |label: &str| name.map_or(clip(label), clip);
    match kind.as_str() {
        "hidden" => format!("hidden: {}={}", named("?"), clip(value.map_or("", |v| v))),
        "password" => format!("password: {}", named("password")),
        "submit" | "button" | "reset" | "image" => {
            let label = value.or_else(|| get(a, "alt")).map_or(kind.as_str(), |v| v);
            format!("button: {}", clip(label))
        }
        "checkbox" | "radio" => format!(
            "{kind}: {}={}",
            named(&kind),
            clip(value.map_or("on", |v| v))
        ),
        "file" => format!("file: {}", named("file")),
        other => {
            let mut s = format!("input: {}", named(other));
            if let Some(v) = value {
                s.push('=');
                s.push_str(&clip(v));
            }
            s
        }
    }
}

/// The first attribute named `name`.
fn get<'a>(a: &'a [(String, String)], name: &str) -> Option<&'a str> {
    a.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

/// `v` cut to [`MAX_VALUE`] characters, `<` escaped, line breaks as
/// spaces.
fn clip(v: &str) -> String {
    let mut out = String::new();
    for (k, c) in v.chars().enumerate() {
        if k == MAX_VALUE {
            out.push('…');
            break;
        }
        match c {
            '<' => out.push_str("&lt;"),
            '\n' | '\r' | '\t' | '\x0c' => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// Attributes in the bytes after a tag's name up to its end (names
/// lowercased); at most 64.
fn attributes(s: &[u8]) -> Vec<(String, String)> {
    const MAX_ATTRS: usize = 64;
    let mut out = Vec::new();
    let n = s.len();
    let at = |i: usize| s.get(i).copied();
    let mut i = 0;
    while out.len() < MAX_ATTRS {
        while at(i).is_some_and(|b| b.is_ascii_whitespace() || b == b'/') {
            i += 1;
        }
        if at(i).is_none_or(|b| b == b'>') {
            break;
        }
        let start = i;
        i += 1;
        while at(i).is_some_and(|b| !b.is_ascii_whitespace() && !matches!(b, b'=' | b'>' | b'/')) {
            i += 1;
        }
        let name =
            String::from_utf8_lossy(s.get(start..i).unwrap_or_default()).to_ascii_lowercase();
        while at(i).is_some_and(|b| b.is_ascii_whitespace()) {
            i += 1;
        }
        let mut value = String::new();
        if at(i) == Some(b'=') {
            i += 1;
            while at(i).is_some_and(|b| b.is_ascii_whitespace()) {
                i += 1;
            }
            let (vs, ve, next) = match at(i) {
                Some(q @ (b'"' | b'\'')) => {
                    let e = find(s, i + 1, &[q]).unwrap_or(n);
                    (i + 1, e, e.saturating_add(1))
                }
                _ => {
                    let st = i;
                    while at(i).is_some_and(|b| !b.is_ascii_whitespace() && b != b'>') {
                        i += 1;
                    }
                    (st, i, i)
                }
            };
            value = String::from_utf8_lossy(s.get(vs..ve).unwrap_or_default()).into_owned();
            i = next;
        }
        out.push((name, value));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn shown(s: &str) -> String {
        annotate_forms(s)
            .replace(OPEN, "[")
            .replace(CLOSE, "]")
            .replace([ROW, ROW_END], "")
    }

    #[test]
    fn controls_get_labels() {
        let page = r#"<form action="/session" method=post>
<input name=email type=email><input type="password" name="password">
<input type=hidden name=csrf value="7f3a9c"><input type=checkbox name=remember>
<input type=submit value="Go"><button class=b>Sign in</button>
<select name=role><option>a</select><textarea name=bio><input name=not></textarea>
</form><form><input></form>"#;
        let s = shown(page);
        for want in [
            "<div>form POST /session</div>",
            "[input: email]",
            "[password: password]",
            "[hidden: csrf=7f3a9c]",
            "[checkbox: remember=on]",
            "[button: Go]",
            "[button: Sign in]",
            "[select: role] <select",
            "[textarea: bio] <textarea",
            "<div>form GET</div>",
            "[input: text]",
        ] {
            assert!(s.contains(want), "{want} in {s}");
        }
        // Inside a textarea, an <input> is text: no label.
        assert!(!s.contains("[input: not]"), "{s}");
    }

    #[test]
    fn values_are_cut_and_cannot_open_tags() {
        let long = "x".repeat(500);
        let s = shown(&format!(
            "<input type=hidden name=__VIEWSTATE value=\"{long}\"><input name=q value='<script>a'>"
        ));
        assert!(s.contains(&format!("[hidden: __VIEWSTATE={}…]", "x".repeat(MAX_VALUE))));
        assert!(s.contains("[input: q=&lt;script>a]"), "{s}");
        // Script text and comments are not forms.
        let s = annotate_forms("<script>'<form>'</script><!-- <input> --><p>");
        assert!(matches!(s, Cow::Borrowed(_)));
    }

    proptest! {
        #[test]
        fn never_panics(s in "(<|>|/|form|input|button|select|textarea|type=|hidden|name=|value=|\"|'|x| |!--|-->){0,200}") {
            let _ = annotate_forms(&s);
        }
    }
}
