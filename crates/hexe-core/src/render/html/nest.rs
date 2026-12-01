//! The nesting pre-pass of `html.text` (R4): bounds how deep html5ever's
//! stack of open elements can grow *before* it parses.
//!
//! html5ever's tree builder scans its stack of open elements for many
//! tokens ("has a `p` in button scope", reconstructing formatting
//! elements), so a page of nothing but `<div>` start tags costs depth ×
//! tokens: 100 000 of them take minutes. Pruning the DOM afterwards is too
//! late. [`limit_nesting`] walks the tags with a model of that stack and
//! drops start tags that would take it past [`NEST_CAP`] (their content
//! stays). The model only ever **over**-counts the real stack:
//!
//! - It closes elements where the HTML parser certainly does (an end tag
//!   matching an open element; `<li>` closing an open `li`, a block
//!   closing an open `p`, table rows and cells, `option`), and nowhere
//!   else.
//! - Formatting elements (`b`, `font`, `a`, …) stay counted when something
//!   else closes them, as they stay in the parser's list of active
//!   formatting elements and are re-opened ("reconstructed") later; only
//!   their own end tag or the end of a table cell (a marker) drops them.
//!
//! Real depth then stays within a small multiple of the cap (implied
//! `tbody`/`tr` and reconstructed formatting elements), which the DOM
//! pruning after parsing cuts to [`super::MAX_HTML_DEPTH`].
//!
//! Text in raw-text elements (`script`, `style`, `textarea`, `title`, …)
//! is skipped like the parser does; after `<plaintext>` everything is
//! text. Linear in the input times the cap; total over any string.

use std::borrow::Cow;

/// Most elements the model lets be open at once.
pub const NEST_CAP: usize = 160;

/// Longest tag name kept in the model (longer names are compared by
/// their first bytes: an over-count at worst).
const NAME: usize = 24;

const VOID: &[&str] = &[
    "area", "base", "basefont", "bgsound", "br", "col", "embed", "frame", "hr", "image", "img",
    "input", "keygen", "link", "meta", "param", "source", "track", "wbr",
];

const RAW_TEXT: &[&str] = &[
    "script", "style", "textarea", "title", "xmp", "iframe", "noembed", "noframes",
];

const FORMATTING: &[&str] = &[
    "a", "b", "big", "code", "em", "font", "i", "nobr", "s", "small", "strike", "strong", "tt", "u",
];

/// Elements whose end clears the active formatting elements after them.
const MARKERS: &[&str] = &[
    "td", "th", "caption", "applet", "marquee", "object", "template",
];

/// Start tags that close an open `p` (in button scope).
const CLOSES_P: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "center",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "hr",
    "li",
    "dd",
    "dt",
    "listing",
    "main",
    "menu",
    "nav",
    "ol",
    "p",
    "pre",
    "search",
    "section",
    "summary",
    "table",
    "ul",
];

const HEADINGS: &[&str] = &["h1", "h2", "h3", "h4", "h5", "h6"];

/// Scope boundaries: an implied close never reaches past these.
const SCOPE: &[&str] = &[
    "applet", "caption", "html", "table", "td", "th", "marquee", "object", "template", "button",
    "svg", "math",
];

#[derive(Debug)]
struct Open {
    name: String,
    formatting: bool,
}

/// The model's stack.
#[derive(Debug, Default)]
struct Stack {
    open: Vec<Open>,
}

impl Stack {
    fn len(&self) -> usize {
        self.open.len()
    }

    fn push(&mut self, name: &str) {
        self.open.push(Open {
            name: name.to_owned(),
            formatting: FORMATTING.contains(&name),
        });
    }

    fn foreign(&self) -> bool {
        self.open
            .iter()
            .any(|o| o.name == "svg" || o.name == "math")
    }

    /// Index of the topmost element named one of `names` above the
    /// nearest of `stop` (exclusive).
    fn find(&self, names: &[&str], stop: &[&str]) -> Option<usize> {
        for (i, o) in self.open.iter().enumerate().rev() {
            if names.contains(&o.name.as_str()) {
                return Some(i);
            }
            if stop.contains(&o.name.as_str()) {
                return None;
            }
        }
        None
    }

    /// Lowest index of an element named one of `names` above the nearest
    /// of `stop`.
    fn find_lowest(&self, names: &[&str], stop: &[&str]) -> Option<usize> {
        let mut found = None;
        for (i, o) in self.open.iter().enumerate().rev() {
            if stop.contains(&o.name.as_str()) {
                break;
            }
            if names.contains(&o.name.as_str()) {
                found = Some(i);
            }
        }
        found
    }

    /// Closes the element at `idx` and everything above it, except
    /// formatting elements not cut off by a closed marker (they stay in
    /// the active formatting list and are reconstructed).
    fn close_from(&mut self, idx: usize) {
        if idx >= self.open.len() {
            return;
        }
        let removed = self.open.split_off(idx);
        let mut cleared = false;
        for (k, o) in removed.into_iter().enumerate() {
            if MARKERS.contains(&o.name.as_str()) {
                cleared = true;
            }
            if o.formatting && !cleared && k > 0 {
                self.open.push(o);
            }
        }
    }

    /// The model's response to a start tag `name` (before it is pushed).
    fn implied_closes(&mut self, name: &str) {
        if CLOSES_P.contains(&name) {
            if let Some(i) = self.find(&["p"], SCOPE) {
                self.close_from(i);
            }
        }
        match name {
            "li" => {
                if let Some(i) = self.find(&["li"], &["ul", "ol", "table", "td", "th", "html"]) {
                    self.close_from(i);
                }
            }
            "dd" | "dt" => {
                if let Some(i) = self.find(&["dd", "dt"], &["dl", "table", "td", "th", "html"]) {
                    self.close_from(i);
                }
            }
            "tr" => {
                if let Some(i) = self.find_lowest(&["tr", "td", "th"], &["table", "html"]) {
                    self.close_from(i);
                }
            }
            "td" | "th" => {
                if let Some(i) = self.find_lowest(&["td", "th"], &["tr", "table", "html"]) {
                    self.close_from(i);
                }
            }
            "tbody" | "thead" | "tfoot" => {
                let names = ["tbody", "thead", "tfoot", "tr", "td", "th"];
                if let Some(i) = self.find_lowest(&names, &["table", "html"]) {
                    self.close_from(i);
                }
            }
            "option" | "optgroup" => {
                let names: &[&str] = if name == "option" {
                    &["option"]
                } else {
                    &["option", "optgroup"]
                };
                if let Some(i) = self.find_lowest(names, &["select", "datalist", "html"]) {
                    self.close_from(i);
                }
            }
            "button" => {
                if let Some(i) = self.find(&["button"], &["html"]) {
                    self.close_from(i);
                }
            }
            "a" | "nobr" => self.end_formatting(name),
            n if HEADINGS.contains(&n)
                && self
                    .open
                    .last()
                    .is_some_and(|o| HEADINGS.contains(&o.name.as_str())) =>
            {
                self.open.pop();
            }
            _ => {}
        }
    }

    /// An end tag for formatting element `name`: only it leaves.
    fn end_formatting(&mut self, name: &str) {
        if let Some(i) = self.open.iter().rposition(|o| o.name == name) {
            self.open.remove(i);
        }
    }

    /// An end tag `name`.
    fn end(&mut self, name: &str) {
        if FORMATTING.contains(&name) {
            self.end_formatting(name);
        } else if !matches!(name, "body" | "html" | "br") {
            // `</body>` and `</html>` close nothing in the parser.
            if let Some(i) = self.open.iter().rposition(|o| o.name == name) {
                self.close_from(i);
            }
        }
    }
}

/// `src` with every start tag dropped that would nest elements deeper
/// than [`NEST_CAP`] (see the [module docs](self)); true if any was.
pub fn limit_nesting(src: &str) -> (Cow<'_, str>, bool) {
    let (out, cut, _) = walk(src, NEST_CAP);
    (out, cut)
}

/// [`limit_nesting`] with cap `cap`, also returning the model's deepest
/// stack.
fn walk(src: &str, cap: usize) -> (Cow<'_, str>, bool, usize) {
    let mut deepest = 0usize;
    let b = src.as_bytes();
    let n = b.len();
    let at = |i: usize| b.get(i).copied();
    let mut out: Option<String> = None;
    let mut copied = 0usize;
    let mut stack = Stack::default();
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
            i = tag_end(b, j).0;
            stack.end(&name);
        } else if at(i + 1).is_some_and(|c| c.is_ascii_alphabetic()) {
            let start = i;
            let (name, j) = tag_name(b, i + 1);
            let (end, self_closing) = tag_end(b, j);
            i = end;
            if name == "plaintext" {
                break;
            }
            if VOID.contains(&name.as_str()) || (self_closing && stack.foreign()) {
                continue;
            }
            if RAW_TEXT.contains(&name.as_str()) {
                // Skip to its end tag (processed as a tag next round; the
                // model never pushed it, so it closes nothing).
                i = find_end_tag(b, i, name.as_bytes()).unwrap_or(n);
                continue;
            }
            if stack.len() >= cap {
                // Dropped before its implied closes: the parser never sees
                // it, so what it would have closed stays open.
                let o = out.get_or_insert_with(|| String::with_capacity(src.len()));
                o.push_str(src.get(copied..start).unwrap_or_default());
                copied = end;
            } else {
                stack.implied_closes(&name);
                stack.push(&name);
                deepest = deepest.max(stack.len());
            }
        } else {
            i += 1;
        }
    }
    match out {
        Some(mut o) => {
            o.push_str(src.get(copied..).unwrap_or_default());
            (Cow::Owned(o), true, deepest)
        }
        None => (Cow::Borrowed(src), false, deepest),
    }
}

/// The lowercased tag name from `i` (at most [`NAME`] bytes kept) and the
/// index after it.
pub(super) fn tag_name(b: &[u8], mut i: usize) -> (String, usize) {
    let start = i;
    while b
        .get(i)
        .is_some_and(|&c| !c.is_ascii_whitespace() && c != b'/' && c != b'>')
    {
        i += 1;
    }
    let raw = b.get(start..i.min(start + NAME)).unwrap_or_default();
    (String::from_utf8_lossy(raw).to_ascii_lowercase(), i)
}

/// The index after the tag's `>` (or the end) skipping quoted attribute
/// values, and whether it ends with `/>`.
pub(super) fn tag_end(b: &[u8], mut i: usize) -> (usize, bool) {
    let n = b.len();
    let mut prev = 0u8;
    let mut in_value = false;
    while let Some(&c) = b.get(i) {
        match c {
            b'>' => return (i + 1, prev == b'/'),
            b'"' | b'\'' if in_value => {
                i = find(b, i + 1, &[c]).map_or(n, |e| e + 1);
                prev = c;
                in_value = false;
                continue;
            }
            b'=' => in_value = true,
            c if c.is_ascii_whitespace() => {}
            _ => in_value = false,
        }
        prev = c;
        i += 1;
    }
    (n, false)
}

/// Index of `</name` (ASCII case-insensitive) at or after `from`.
pub(super) fn find_end_tag(b: &[u8], from: usize, name: &[u8]) -> Option<usize> {
    let mut i = from;
    loop {
        let rel = b.get(i..)?.windows(2).position(|w| w == b"</")?;
        let at = i + rel;
        let after = b.get(at + 2..)?;
        if after
            .get(..name.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(name))
        {
            return Some(at);
        }
        i = at + 2;
    }
}

/// Index of `needle` in `b` at or after `from`.
pub(super) fn find(b: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    b.get(from..)?
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// The model's deepest stack over `limit_nesting(s)`'s output.
    fn depth_after(s: &str) -> usize {
        let (out, _) = limit_nesting(s);
        walk(&out, usize::MAX).2
    }

    #[test]
    fn deep_start_tags_are_dropped_and_content_kept() {
        let s = "<div>x".repeat(1000);
        let (out, cut) = limit_nesting(&s);
        assert!(cut);
        assert_eq!(out.matches("<div>").count(), NEST_CAP);
        assert_eq!(out.matches('x').count(), 1000, "text stays");
        assert!(depth_after(&s) <= NEST_CAP);
    }

    #[test]
    fn ordinary_pages_are_untouched() {
        let mut page = String::from("<!doctype html><html><head><title>t</title></head><body>");
        for _ in 0..2000 {
            page.push_str(
                "<p>para <b>bold <i>it</i></b><ul><li>one<li>two</ul><table><tr><td>a<td>b\
                 <tr><td>c</table><dl><dt>t<dd>d</dl><select><option>a<option>b</select>\
                 <h2>h</h2><a href=x>l</a><br><img src=x>",
            );
        }
        page.push_str("<script>if (a<b) { '<div>'.repeat(9) }</script></body></html>");
        let (out, cut) = limit_nesting(&page);
        assert!(!cut, "nothing dropped");
        assert!(matches!(out, Cow::Borrowed(_)));
    }

    #[test]
    fn formatting_elements_count_until_their_end_tag() {
        // `</p>` does not close the `b`s: the parser reconstructs them.
        let s = "<p><b>x</p>".repeat(1000);
        assert!(limit_nesting(&s).1);
        // Closed ones do not pile up.
        let s = "<p><b>x</b></p>".repeat(1000);
        assert!(!limit_nesting(&s).1);
        // A table cell is a marker: its end clears them.
        let s = format!("<table>{}</table>", "<tr><td><font>x".repeat(1000));
        assert!(!limit_nesting(&s).1);
    }

    #[test]
    fn raw_text_and_foreign_content() {
        let s = format!("<script>{}</script><p>x", "<div>".repeat(1000));
        assert!(!limit_nesting(&s).1);
        let s = format!("<svg>{}</svg>", "<path d=x/>".repeat(1000));
        assert!(!limit_nesting(&s).1);
        let s = format!("<style>{}</STYLE ><p>", "<div>".repeat(1000));
        assert!(!limit_nesting(&s).1);
        let s = format!("<plaintext>{}", "<div>".repeat(1000));
        assert!(!limit_nesting(&s).1);
        // Quoted `>` in attributes does not end the tag.
        let s = r#"<div title="a>b"><p>x</p></div>"#;
        assert!(!limit_nesting(s).1);
    }

    proptest! {
        #[test]
        fn never_panics_and_bounds_the_model(
            s in "(<|>|/|div|p|b|li|td|tr|table|script|svg|=|\"|'|x| |!|-){0,400}"
        ) {
            let _ = limit_nesting(&s);
            prop_assert!(depth_after(&s) <= NEST_CAP);
        }

        #[test]
        fn any_text_is_total(s in any::<String>()) {
            let (out, cut) = limit_nesting(&s);
            if !cut {
                prop_assert_eq!(out.as_ref(), s.as_str());
            }
        }
    }
}
