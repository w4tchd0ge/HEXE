//! HTML as text (R4): `html.text`, the page laid out as text with
//! `html2text`, and `html.source`, the markup highlighted with the
//! editor's tokenizer (C3), read-only.
//!
//! # Hostile HTML
//!
//! - **Never raw to the terminal.** Every character of the output passes
//!   [`push_safe`]: control, bidi and zero-width characters (also those a
//!   character reference such as `&#x1b;` produces) become visible
//!   `\u{…}` escapes in [`TextStyle::Escape`], like the decoded-body view.
//!   They are swapped for private-use stand-ins before layout
//!   ([`shield`]), as `html2text` would silently drop some of them.
//! - **No network, no files, no scripts.** `html2text` only parses and
//!   lays out: it fetches nothing (no images, style sheets, frames), runs
//!   no script and, without its `css` feature, reads no style sheet. Links
//!   are shown (their text in [`TextStyle::Link`], targets listed as
//!   numbered footnotes) and never followed.
//! - **Bounded.** Input over [`MAX_HTML_TEXT_INPUT`] is cut (with a note);
//!   before parsing, start tags nesting past [`nest::NEST_CAP`] are
//!   dropped ([`nest`]: html5ever's tree builder is quadratic in depth);
//!   after parsing, the DOM is pruned to [`MAX_HTML_DEPTH`] levels and
//!   [`MAX_HTML_NODES`] nodes before layout (`html2text`'s size estimate
//!   recurses per level, so depth is what keeps its stack bounded);
//!   `<template>` contents (inert, never shown by browsers) are dropped;
//!   output stops at [`MAX_HTML_LINES`]. A panic inside the library is
//!   contained to this render ([`crate::contain`]).
//! - **Forms** are written in before parsing ([`forms`]): a `form POST
//!   /x` row and `[input: name]`, `[hidden: name=value]`, … labels in
//!   [`TextStyle::Form`], escaped like all text.
//! - **Charset** as browsers do it ([`super::charset`]): byte-order mark,
//!   then `Content-Type`, then `<meta>`, then UTF-8 or windows-1252.

use html2text::render::{RichAnnotation, TaggedLine};
use std::collections::HashMap;

use html2text::{Element, Handle};
use tokio_util::sync::CancellationToken;

pub mod forms;
pub mod nest;
mod shield;

use shield::{shield, FILLER, STANDS};

use super::charset::{self, Charset};
use super::text::styled_view;
use super::{
    Availability, Category, Limits, RenderEnv, RenderError, RenderFuture, RenderInput,
    RenderOutput, Renderer, StyledText, TextLine, TextStyle, TEXT_MAX_BYTES,
};
use crate::http::body::{markup_tokens, BodyTokenKind};
use crate::http::display::{is_combining_mark, is_hidden_char};

/// Id of the HTML text renderer.
pub const HTML_TEXT_ID: &str = "html.text";

/// Id of the HTML source view.
pub const HTML_SOURCE_ID: &str = "html.source";

/// Most decoded bytes `html.text` lays out (the rest is cut with a note;
/// the source view and the decoded body still show them).
pub const MAX_HTML_TEXT_INPUT: usize = 4 * 1024 * 1024;

/// Deepest element nesting laid out; deeper content is dropped with a
/// note.
pub const MAX_HTML_DEPTH: usize = 200;

/// Most DOM nodes laid out; later ones are dropped with a note.
pub const MAX_HTML_NODES: usize = 200_000;

/// Most output lines; the rest is cut with a note.
pub const MAX_HTML_LINES: usize = 100_000;

/// Lays an HTML page out as text. See the [module docs](self).
#[derive(Debug, Clone, Copy, Default)]
pub struct HtmlTextRenderer;

impl Renderer for HtmlTextRenderer {
    fn id(&self) -> &'static str {
        HTML_TEXT_ID
    }

    fn name(&self) -> &'static str {
        "HTML text"
    }

    fn categories(&self) -> &'static [Category] {
        &[Category::Html]
    }

    fn needs_graphics(&self) -> bool {
        false
    }

    fn availability(&self, _env: &RenderEnv) -> Availability {
        Availability::Available
    }

    fn reflows(&self) -> bool {
        true
    }

    fn render(
        &self,
        input: RenderInput,
        _limits: &Limits,
        cancel: CancellationToken,
    ) -> RenderFuture {
        Box::pin(async move {
            let width = input.text_width();
            let job = tokio::task::spawn_blocking(move || {
                html_text(&input.body, input.charset.as_deref(), width, &cancel)
            });
            match job.await {
                Ok(r) => r.map(RenderOutput::Text),
                Err(e) => Err(RenderError::Failed(format!("HTML text failed: {e}"))),
            }
        })
    }
}

/// The page's markup, highlighted. See the [module docs](self).
#[derive(Debug, Clone, Copy, Default)]
pub struct HtmlSourceRenderer;

impl Renderer for HtmlSourceRenderer {
    fn id(&self) -> &'static str {
        HTML_SOURCE_ID
    }

    fn name(&self) -> &'static str {
        "HTML source"
    }

    fn categories(&self) -> &'static [Category] {
        &[Category::Html]
    }

    fn needs_graphics(&self) -> bool {
        false
    }

    fn availability(&self, _env: &RenderEnv) -> Availability {
        Availability::Available
    }

    fn render(
        &self,
        input: RenderInput,
        _limits: &Limits,
        cancel: CancellationToken,
    ) -> RenderFuture {
        Box::pin(async move {
            let job = tokio::task::spawn_blocking(move || {
                html_source(&input.body, input.charset.as_deref(), &cancel)
            });
            match job.await {
                Ok(Some(text)) => Ok(RenderOutput::Text(text)),
                Ok(None) => Err(RenderError::Cancelled),
                Err(e) => Err(RenderError::Failed(format!("HTML source failed: {e}"))),
            }
        })
    }
}

/// A muted line.
fn note(text: &str) -> TextLine {
    let mut l = TextLine::default();
    push_safe(&mut l, text, TextStyle::Muted);
    l.shrink_to_fit();
    l
}

/// The charset note for a body that is not plain UTF-8 (or had malformed
/// bytes), e.g. `Charset windows-1252 (from <meta>)`.
fn charset_note(cs: &Charset, malformed: bool) -> Option<TextLine> {
    let declared = !matches!(
        cs.source,
        charset::CharsetSource::Sniffed | charset::CharsetSource::Default
    );
    let mut s = String::new();
    if !cs.is_utf8() || cs.source == charset::CharsetSource::Bom {
        s = if declared {
            format!("Charset {} (from {})", cs.name(), cs.source.describe())
        } else {
            format!("Charset {} (nothing declared, not UTF-8)", cs.name())
        };
    }
    if malformed {
        if !s.is_empty() {
            s.push_str(" · ");
        }
        s.push_str("some bytes are not valid ");
        s.push_str(cs.name());
        s.push_str(" (shown as �)");
    }
    (!s.is_empty()).then(|| note(&s))
}

/// Most combining marks drawn on one base character; more are escaped
/// (stacked marks can cover neighbouring rows).
pub const MAX_COMBINING: u8 = 2;

/// Appends `s` to `line` in `style`, with every character the terminal
/// could interpret (controls, bidi, zero-width) as a visible `\u{…}`
/// escape in [`TextStyle::Escape`]; tabs become a space. Up to
/// [`MAX_COMBINING`] combining marks after a base character are drawn.
pub fn push_safe(line: &mut TextLine, s: &str, style: TextStyle) {
    push_text(line, s, style, &[], &mut LineState::default());
}

/// What [`push_text`] carries from one run of a line to the next.
#[derive(Debug, Default, Clone, Copy)]
struct LineState {
    /// Inside a form row or label ([`forms`] markers).
    form: bool,
    /// The last character drawn can carry combining marks.
    base: bool,
    /// Combining marks drawn on it so far.
    marks: u8,
}

/// [`push_safe`] that also restores the stand-ins of [`shield`] (`stands`)
/// as escapes of the characters they replaced, drops their fillers and
/// draws the [`forms`] markers.
fn push_text(line: &mut TextLine, s: &str, style: TextStyle, stands: &[char], st: &mut LineState) {
    let mut run = String::new();
    let mut run_style = if st.form { TextStyle::Form } else { style };
    let flush = |line: &mut TextLine, run: &mut String, style: TextStyle| {
        if !run.is_empty() {
            line.push(run, style);
            run.clear();
        }
    };
    for c in s.chars() {
        // Form markers switch the style; brackets are drawn.
        let marker = match c {
            forms::OPEN | forms::ROW => Some(true),
            forms::CLOSE | forms::ROW_END => Some(false),
            _ => None,
        };
        if let Some(on) = marker {
            if c == forms::CLOSE {
                flush(line, &mut run, run_style);
                line.push("]", TextStyle::Form);
            }
            st.form = on;
            let next = if on { TextStyle::Form } else { style };
            if next != run_style {
                flush(line, &mut run, run_style);
                run_style = next;
            }
            if c == forms::OPEN {
                run.push('[');
            }
            st.base = false;
            st.marks = 0;
            continue;
        }
        if c == FILLER {
            continue;
        }
        let hidden = if STANDS.contains(&u32::from(c)) {
            let k = usize::try_from(u32::from(c) - STANDS.start()).unwrap_or(usize::MAX);
            Some(stands.get(k).copied().unwrap_or(c))
        } else if c == '\t' {
            run.push(' ');
            st.base = false;
            continue;
        } else if is_combining_mark(c) && st.base && st.marks < MAX_COMBINING {
            st.marks += 1;
            run.push(c);
            continue;
        } else if is_hidden_char(c) {
            Some(c)
        } else {
            None
        };
        if let Some(h) = hidden {
            flush(line, &mut run, run_style);
            line.push(&shield::escape(h), TextStyle::Escape);
            st.base = false;
        } else {
            run.push(c);
            st.base = !c.is_whitespace();
            st.marks = 0;
        }
    }
    flush(line, &mut run, run_style);
}

/// What the DOM pruning dropped.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Pruned {
    depth: bool,
    nodes: bool,
    spans: bool,
}

/// Total extra rows and columns table cells may span (the sum of
/// `rowspan - 1` and `colspan - 1` over all cells); later spans are laid
/// out as 1. `html2text` materialises a placeholder cell in every row a
/// `rowspan` covers, so a few kilobytes of `<td rowspan=65534>` cells over
/// a few thousand rows cost minutes and gigabytes (QA-240).
pub const MAX_HTML_SPANS: usize = 100_000;

/// The HTML standard's caps on `colspan` and `rowspan`.
const COLSPAN_MAX: usize = 1000;
const ROWSPAN_MAX: usize = 65534;

/// The value a table cell's `name` attribute (`colspan`/`rowspan`) is laid
/// out with, `None` for other attributes: the HTML standard's parse
/// (leading digits; 0, junk → 1; capped), a `rowspan` at most the
/// `rows_left` in its row group (as browsers do; `html2text` panics on a
/// span past the table's last row next to a `colspan`), charged to
/// `budget`, 1 once the budget is spent (then `cut` is set).
fn span_value(
    name: &str,
    value: &str,
    rows_left: usize,
    budget: &mut usize,
    cut: &mut bool,
) -> Option<usize> {
    let max = match name {
        "colspan" => COLSPAN_MAX,
        "rowspan" => ROWSPAN_MAX.min(rows_left.max(1)),
        _ => return None,
    };
    let digits = value.trim_start();
    let digits = digits.strip_prefix('+').unwrap_or(digits);
    let n = digits.bytes().take_while(u8::is_ascii_digit).count();
    // More than 6 digits is past both caps.
    let span = match digits.get(..n.min(7)) {
        Some(d) if !d.is_empty() => d.parse::<usize>().unwrap_or(usize::MAX),
        _ => 1,
    }
    .clamp(1, max);
    let extra = span - 1;
    Some(if extra <= *budget {
        *budget -= extra;
        span
    } else {
        *cut = true;
        1
    })
}

/// Prunes the DOM under `root` to [`MAX_HTML_DEPTH`] levels and
/// [`MAX_HTML_NODES`] nodes (document order), drops `<template>`
/// contents and bounds table cell spans ([`MAX_HTML_SPANS`]). Iterative;
/// dropping is too (`html2text`'s nodes free their children without
/// recursion).
fn prune(root: &Handle) -> Pruned {
    let mut out = Pruned::default();
    let mut seen = 0usize;
    let mut spans = MAX_HTML_SPANS;
    // Rows from each `<tr>` to the end of its row group, its own included
    // (keyed by node address; the DOM outlives the map).
    let mut rows_left: HashMap<*const (), usize> = HashMap::new();
    // (node, depth, index of the next child to visit)
    let mut stack: Vec<(Handle, usize, usize)> = vec![(std::rc::Rc::clone(root), 0, 0)];
    while let Some((node, depth, next)) = stack.pop() {
        if next == 0 {
            seen += 1;
            if let Element {
                name,
                attrs,
                template_contents,
                ..
            } = &node.data
            {
                template_contents.borrow_mut().take();
                let local: &str = &name.local;
                if matches!(local, "table" | "tbody" | "thead" | "tfoot") {
                    let mut n = 0;
                    for kid in node.children.borrow().iter().rev() {
                        if matches!(&kid.data, Element { name, .. } if &*name.local == "tr") {
                            n += 1;
                            rows_left.insert(std::rc::Rc::as_ptr(kid).cast(), n);
                        }
                    }
                } else if matches!(local, "td" | "th") {
                    // The parent (on the stack) is its row, if it has one;
                    // without one, no rowspan.
                    let rows = stack
                        .last()
                        .and_then(|(p, _, _)| rows_left.get(&std::rc::Rc::as_ptr(p).cast()))
                        .copied()
                        .unwrap_or(1);
                    for a in attrs.borrow_mut().iter_mut() {
                        let v =
                            span_value(&a.name.local, &a.value, rows, &mut spans, &mut out.spans);
                        if let Some(v) = v {
                            a.value = v.to_string().into();
                        }
                    }
                }
            }
            if depth >= MAX_HTML_DEPTH && !node.children.borrow().is_empty() {
                node.children.borrow_mut().clear();
                out.depth = true;
            }
        }
        if seen >= MAX_HTML_NODES {
            // Over the cap: this node keeps the children visited so far,
            // and every ancestor (still on the stack) likewise.
            let mut kids = node.children.borrow_mut();
            if kids.len() > next {
                kids.truncate(next);
                out.nodes = true;
            }
            drop(kids);
            for (anc, _, n) in &stack {
                let mut kids = anc.children.borrow_mut();
                if kids.len() > *n {
                    kids.truncate(*n);
                    out.nodes = true;
                }
            }
            break;
        }
        let child = node.children.borrow().get(next).cloned();
        if let Some(child) = child {
            stack.push((node, depth, next + 1));
            stack.push((child, depth + 1, 0));
        }
    }
    out
}

/// Lays `body` out as text `width` cells wide, clamped into
/// [`TEXT_WIDTH`](super::TEXT_WIDTH) (0: the default width) (blocking;
/// bounded by the caps in the [module docs](self)). `header` is the `Content-Type`
/// charset.
pub fn html_text(
    body: &[u8],
    header: Option<&str>,
    width: u16,
    cancel: &CancellationToken,
) -> Result<StyledText, RenderError> {
    let cs = charset::detect(body, header);
    let (text, malformed) = charset::decode(body, &cs);
    let mut head = Vec::new();
    head.extend(charset_note(&cs, malformed));
    let mut src: &str = &text;
    let mut tail = Vec::new();
    let mut shown_cut = None;
    if src.len() > MAX_HTML_TEXT_INPUT {
        shown_cut = Some(format!(
            "{} of {}",
            super::human_size(MAX_HTML_TEXT_INPUT),
            super::human_size(text.len())
        ));
        // Cut at a character boundary.
        let mut end = MAX_HTML_TEXT_INPUT;
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        src = text.get(..end).unwrap_or_default();
        tail.push(note(&format!(
            "… laid out the first {} MiB of {} bytes",
            MAX_HTML_TEXT_INPUT / (1024 * 1024),
            text.len()
        )));
    }
    if cancel.is_cancelled() {
        return Err(RenderError::Cancelled);
    }
    let (src, stands) = shield(src);
    let src = forms::annotate_forms(&src);
    let (src, nest_cut) = nest::limit_nesting(&src);
    if cancel.is_cancelled() {
        return Err(RenderError::Cancelled);
    }
    // QA-234: html2text refuses width 0; any width a caller passes (a 1-
    // column pane, 0 for "unknown") is clamped like `RenderInput::width`.
    let width = usize::from(super::text_width(width));
    let laid = crate::contain::contained(|| layout(src.as_bytes(), width, cancel))
        .map_err(|e| RenderError::Failed(format!("HTML text failed on this page: {e}")))??;
    let (lines, pruned) = laid;
    let mut out = head;
    let mut body = Vec::with_capacity(lines.len().min(MAX_HTML_LINES));
    let mut cut = false;
    for (i, l) in lines.iter().enumerate() {
        if i >= MAX_HTML_LINES {
            cut = true;
            break;
        }
        if i % 4096 == 0 && cancel.is_cancelled() {
            return Err(RenderError::Cancelled);
        }
        body.push(styled_line(l, &stands));
    }
    if !cut {
        footnotes(&mut body);
    }
    out.append(&mut body);
    if pruned.depth || nest_cut {
        out.push(note(&format!(
            "… elements nested deeper than {MAX_HTML_DEPTH} levels are not shown"
        )));
    }
    if pruned.spans {
        out.push(note(&format!(
            "… table cells past {MAX_HTML_SPANS} spanned rows and columns are laid out unspanned"
        )));
    }
    if pruned.nodes {
        out.push(note(&format!(
            "… stopped after {MAX_HTML_NODES} elements and text runs"
        )));
    }
    if cut {
        out.push(note(&format!("… stopped after {MAX_HTML_LINES} lines")));
    }
    out.extend(tail);
    if out.is_empty() {
        out.push(note("(no text on this page)"));
    }
    out.shrink_to_fit();
    if cut && shown_cut.is_none() {
        shown_cut = Some(format!("{MAX_HTML_LINES} lines"));
    }
    Ok(StyledText {
        lines: out,
        cut: shown_cut,
        tabular: false,
    })
}

/// The heading of the link list.
pub const LINKS_HEADING: &str = "── Links (shown, never followed) ──";

/// Restyles the link list `html2text` appends (`[1]: https://…` lines at
/// the end) muted, under a [`LINKS_HEADING`] separator (R4 UX review).
fn footnotes(lines: &mut [TextLine]) {
    let is_note = |l: &TextLine| {
        let t: String = l.spans.iter().take(2).map(|s| s.text.as_str()).collect();
        footnote_number(&t).is_some()
    };
    let start = lines.iter().rposition(|l| !is_note(l)).map_or(0, |i| i + 1);
    if start >= lines.len() {
        return;
    }
    for l in lines.iter_mut().skip(start) {
        for s in &mut l.spans {
            if s.style != TextStyle::Escape {
                s.style = TextStyle::Muted;
            }
        }
    }
    if let Some(sep) = start.checked_sub(1).and_then(|i| lines.get_mut(i)) {
        if sep.is_empty() {
            *sep = note(LINKS_HEADING);
        }
    }
}

/// `n` for a link-list line `[n]: target`.
pub fn footnote_number(line: &str) -> Option<u32> {
    let rest = line.strip_prefix('[')?;
    let close = rest.find("]: ")?;
    let digits = rest.get(..close)?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

type Lines = Vec<TaggedLine<Vec<RichAnnotation>>>;

/// Parse, prune and lay out (inside [`crate::contain::contained`]).
fn layout(
    src: &[u8],
    width: usize,
    cancel: &CancellationToken,
) -> Result<(Lines, Pruned), RenderError> {
    let fail = |e: html2text::Error| RenderError::Failed(format!("HTML text failed: {e}"));
    let config = html2text::config::rich()
        .link_footnotes(true)
        .allow_width_overflow();
    let dom = config.parse_html(src).map_err(fail)?;
    if cancel.is_cancelled() {
        return Err(RenderError::Cancelled);
    }
    let pruned = prune(&dom.document);
    if cancel.is_cancelled() {
        return Err(RenderError::Cancelled);
    }
    let tree = config.dom_to_render_tree(&dom).map_err(fail)?;
    drop(dom);
    if cancel.is_cancelled() {
        return Err(RenderError::Cancelled);
    }
    let lines = config.render_to_lines(tree, width).map_err(fail)?;
    Ok((lines, pruned))
}

/// The style of a run with these annotations (outermost first; the
/// innermost that has a style wins).
fn style_of(tags: &[RichAnnotation]) -> TextStyle {
    let mut style = TextStyle::Plain;
    for t in tags {
        style = match t {
            RichAnnotation::Link(_) => TextStyle::Link,
            RichAnnotation::Image(_) => TextStyle::Muted,
            RichAnnotation::Emphasis => TextStyle::Emphasis,
            RichAnnotation::Strong => TextStyle::Strong,
            RichAnnotation::Code | RichAnnotation::Preformat(_) => TextStyle::Code,
            RichAnnotation::Strikeout => TextStyle::Muted,
            _ => style,
        };
    }
    style
}

fn styled_line(l: &TaggedLine<Vec<RichAnnotation>>, stands: &[char]) -> TextLine {
    let mut line = TextLine::default();
    // A form label wrapped onto the next line starts plain there.
    let mut st = LineState::default();
    for ts in l.tagged_strings() {
        push_text(&mut line, &ts.s, style_of(&ts.tag), stands, &mut st);
    }
    // Table padding and indents leave trailing blanks: they only cost
    // wrapped rows in a narrower pane.
    if let Some(last) = line.spans.last_mut() {
        let kept = last.text.trim_end_matches(' ').len();
        last.text.truncate(kept);
    }
    line.spans.retain(|s| !s.text.is_empty());
    line.shrink_to_fit();
    line
}

/// The markup of `body`, highlighted with the editor's tokens; `None` if
/// cancelled. UTF-8 bodies are shown byte-exact (invalid bytes as `\xNN`);
/// others are decoded from their charset first, with a note. At most
/// [`TEXT_MAX_BYTES`] are shown.
pub fn html_source(
    body: &[u8],
    header: Option<&str>,
    cancel: &CancellationToken,
) -> Option<StyledText> {
    let cs = charset::detect(body, header);
    let (shown, malformed, total): (std::borrow::Cow<'_, [u8]>, bool, usize) = if cs.is_utf8() {
        let cut = body.get(..TEXT_MAX_BYTES.min(body.len())).unwrap_or(body);
        (cut.into(), false, body.len())
    } else {
        let (text, bad) = charset::decode(body, &cs);
        let total = text.len();
        let mut end = TEXT_MAX_BYTES.min(total);
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        let cut = text.as_bytes().get(..end).unwrap_or_default().to_vec();
        (cut.into(), bad, total)
    };
    if cancel.is_cancelled() {
        return None;
    }
    let tokens = markup_tokens(&shown, true);
    let mut at = 0usize;
    let mut view = styled_view(&shown, cancel, |off| {
        while tokens.get(at).is_some_and(|t| t.span.end <= off) {
            at += 1;
        }
        match tokens.get(at) {
            Some(t) if t.span.start <= off => TextStyle::Markup(t.kind),
            _ => TextStyle::Markup(BodyTokenKind::MarkupText),
        }
    })?;
    let mut lines = Vec::with_capacity(view.lines.len() + 2);
    if !cs.is_utf8() {
        lines.extend(charset_note(&cs, malformed));
    }
    lines.append(&mut view.lines);
    let mut cut = None;
    if total > shown.len() {
        lines.push(note(&format!(
            "… showing the first {} KiB of {} bytes",
            TEXT_MAX_BYTES / 1024,
            total
        )));
        cut = Some(format!(
            "{} of {}",
            super::human_size(TEXT_MAX_BYTES),
            super::human_size(total)
        ));
    }
    Some(StyledText {
        lines,
        cut,
        tabular: false,
    })
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod review_tests;
