//! Drawing the Render view: the Raw | Render chips and the rendered body.
//! Pure: reads a [`RenderPane`], writes the frame and hit regions (and
//! the wrap width, [`RenderPane::set_cols`], so scrolling counts rows).
//!
//! ```text
//! ┌Response · 200 · 1.2 KiB ─────────── Raw  Render ┐   chips (top border)
//! │ HTML · Decoded body ▸                           │   header row
//! │ ⚠ Content-Type says image/png; the bytes look   │   notices, wrapped,
//! │ like HTML                                       │   scroll with the
//! │ HTML preview isn't in this build · showing the  │   output
//! │ decoded body                                    │
//! │ <!doctype html>                                 │   output, wrapped
//! ```
//!
//! A click on a chip runs [`RenderCmd::ShowRaw`] / [`RenderCmd::ShowRender`];
//! a click on the renderer name runs [`RenderCmd::Cycle`]; the wheel over
//! the pane scrolls (its host routes it to [`RenderPane::scroll_by`]).
//! Text output records its area for mouse selection and draws the
//! selection over itself ([`super::select`], E6).

use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::Frame;
use std::sync::Arc;

use hexe_core::render::{
    Category, PageInfo, PixelPage, RenderOutput, Rendered, TextLine, TextStyle,
};
use unicode_width::UnicodeWidthChar;

use super::image::{self, ImageKey, ImageMode, ImagePlacement, ImageRef};
use super::{RenderCmd, RenderPane, State, View};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget};
use crate::keymap::Context;
use crate::theme::{Syn, Theme};
use crate::tools::tab::TabId;
use crate::tools::{fill_marked, RenderCx};

/// Chip labels.
const RAW: &str = " Raw ";
const RENDER: &str = " Render ";

/// Cells the chip pair takes (two chips and the gap between them).
pub const CHIPS_WIDTH: u16 = 5 + 1 + 8;

fn width(s: &str) -> u16 {
    u16::try_from(s.chars().map(|c| c.width().unwrap_or(0)).sum::<usize>()).unwrap_or(u16::MAX)
}

/// Draws the chip pair with its left edge at `(x, y)` if it fits before
/// `max_x` (exclusive); returns the cells used (0 when it does not fit or
/// rendering is off).
pub fn chips(
    p: &RenderPane,
    x: u16,
    y: u16,
    max_x: u16,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) -> u16 {
    if !p.enabled() || x.saturating_add(CHIPS_WIDTH) > max_x {
        return 0;
    }
    let mut at = x;
    for (label, view, cmd) in [
        (RAW, View::Raw, RenderCmd::ShowRaw),
        (RENDER, View::Render, RenderCmd::ShowRender),
    ] {
        let style = if p.view() == view {
            theme.active_subtab()
        } else {
            theme.muted()
        };
        let w = width(label);
        let r = Rect::new(at, y, w, 1);
        frame.render_widget(Paragraph::new(Span::styled(label, style)), r);
        hits.push(r, HitTarget::Button(Box::new(Action::Render(cmd))));
        at += w + 1;
    }
    CHIPS_WIDTH
}

fn style_of(s: TextStyle, theme: &Theme) -> Style {
    match s {
        TextStyle::Plain => Style::default().fg(theme.text),
        TextStyle::Muted => theme.muted(),
        TextStyle::Escape => Style::default().fg(theme.escape),
        TextStyle::Accent => Style::default().fg(theme.accent),
        TextStyle::Warn => Style::default().fg(theme.warn),
        // R4 HTML text: theme colours only (no page colours), so a page
        // cannot hide text or fake hexe's own warnings.
        TextStyle::Link => Style::default()
            .fg(theme.accent)
            .add_modifier(Modifier::UNDERLINED),
        TextStyle::Strong => Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        TextStyle::Emphasis => Style::default()
            .fg(theme.text)
            .add_modifier(Modifier::ITALIC),
        TextStyle::Code => theme.syntax.get(Syn::MarkupAttrValue),
        // R4 review: form rows and control labels, muted italic.
        TextStyle::Form => theme.muted().add_modifier(Modifier::ITALIC),
        // R4 HTML source: the editor's markup colours (C3).
        TextStyle::Markup(k) => theme.syntax.get(crate::editor::highlight::body_syn(k)),
    }
}

/// Where the rows of `chars` wrapped to `cols` cells start (char indices;
/// the first is 0), at most `max_rows` of them. A row breaks after its last
/// space when it has one past its first character (word wrap, so notices
/// read as sentences), else at the cell limit (a minified line).
pub(super) fn row_starts(
    chars: impl Iterator<Item = char>,
    cols: usize,
    max_rows: usize,
) -> Vec<usize> {
    let cols = cols.max(1);
    let mut starts = vec![0];
    let mut used = 0;
    // The last space in this row and the width after it.
    let mut space: Option<usize> = None;
    let mut after_space = 0;
    let mut n = 0;
    for (i, c) in chars.enumerate() {
        n = i + 1;
        let cw = c.width().unwrap_or(1).max(1);
        if used + cw > cols && used > 0 {
            if starts.len() >= max_rows {
                break;
            }
            if c == ' ' {
                // The space that overflows ends this row (it hangs past
                // the edge, clipped); the next word starts the next row.
                starts.push(i + 1);
                used = 0;
                space = None;
                after_space = 0;
                continue;
            }
            match space {
                Some(k) => {
                    starts.push(k + 1);
                    used = after_space;
                }
                None => {
                    starts.push(i);
                    used = 0;
                }
            }
            space = None;
            after_space = used;
        }
        let row_start = starts.last().copied().unwrap_or(0);
        if c == ' ' && i > row_start {
            space = Some(i);
            after_space = 0;
        } else {
            after_space += cw;
        }
        used += cw;
    }
    // A row after a final hanging space would be empty: there is none.
    starts.retain(|&s| s == 0 || s < n);
    starts
}

/// `line` wrapped to rows of `cols` cells (at least one row), appended to
/// `out` until it holds `max` rows. A `tabular` line is never wrapped: it
/// stays one row, clipped to the pane by the paragraph (QA-141).
fn wrap(
    line: &TextLine,
    cols: usize,
    theme: &Theme,
    out: &mut Vec<Line<'static>>,
    max: usize,
    tabular: bool,
) {
    let budget = max.saturating_sub(out.len()).max(1);
    let starts = if tabular {
        vec![0]
    } else {
        row_starts(line.spans.iter().flat_map(|s| s.text.chars()), cols, budget)
    };
    let mut breaks = starts.into_iter().skip(1).peekable();
    let mut row: Vec<Span<'static>> = Vec::new();
    let mut i = 0;
    for span in &line.spans {
        let style = style_of(span.style, theme);
        let mut seg = String::new();
        for c in span.text.chars() {
            if breaks.peek() == Some(&i) {
                breaks.next();
                if !seg.is_empty() {
                    row.push(Span::styled(std::mem::take(&mut seg), style));
                }
                out.push(Line::from(std::mem::take(&mut row)));
                if out.len() >= max {
                    return;
                }
            }
            seg.push(c);
            i += 1;
        }
        if !seg.is_empty() {
            row.push(Span::styled(seg, style));
        }
    }
    out.push(Line::from(row));
}

/// Rows `line` takes wrapped to `cols` cells (as [`wrap`] lays it out; at
/// least one). A `tabular` line is always one row (QA-141).
pub fn line_rows(line: &TextLine, cols: u16, tabular: bool) -> usize {
    if tabular {
        return 1;
    }
    row_starts(
        line.spans.iter().flat_map(|s| s.text.chars()),
        usize::from(cols),
        usize::MAX,
    )
    .len()
}

/// The visible rows of `lines` from row `row` of line `line`, wrapped to
/// `cols`. A position past the end shows the last row. Each line carries
/// whether it is `tabular` (clipped, never wrapped; QA-141).
pub fn visible_rows<'a>(
    lines: impl Iterator<Item = (std::borrow::Cow<'a, TextLine>, bool)>,
    line: usize,
    row: usize,
    cols: u16,
    rows: u16,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let max = usize::from(rows);
    let mut out = Vec::with_capacity(max);
    let mut lines = lines.skip(line).peekable();
    if let Some((first, tabular)) = lines.next() {
        // The top line, from its `row`th row (all of it is wrapped, at
        // most up to the rows needed: a line is at most 16 KiB).
        let mut top = Vec::new();
        wrap(
            &first,
            usize::from(cols),
            theme,
            &mut top,
            row.saturating_add(max),
            tabular,
        );
        let skip = row.min(top.len().saturating_sub(1));
        out.extend(top.into_iter().skip(skip));
    }
    for (line, tabular) in lines {
        if out.len() >= max {
            break;
        }
        wrap(&line, usize::from(cols), theme, &mut out, max, tabular);
    }
    out.truncate(max);
    out
}

/// The scrolled output of `r`: its notices ([`super::note_lines`]), then
/// its text lines, each paired with whether it is `tabular` (never wrapped;
/// QA-141). Notices always wrap; the body follows its `tabular` flag.
fn output_lines(r: &Rendered) -> impl Iterator<Item = (std::borrow::Cow<'_, TextLine>, bool)> {
    use std::borrow::Cow;
    let (text, tabular): (&[TextLine], bool) = match &r.output {
        RenderOutput::Text(t) => (&t.lines, t.tabular),
        RenderOutput::Pixels(_) => (&[], false),
    };
    super::note_lines(r)
        .into_iter()
        .map(|l| (Cow::Owned(l), false))
        .chain(text.iter().map(move |l| (Cow::Borrowed(l), tabular)))
}

/// Draws the Render view of `p` into `area` (inside the pane border).
/// `chain` is the pane's focus chain (for key labels in teaching lines).
/// A pane with the Render chip on is `Idle` only while there is no engine
/// to ask (requests are made as soon as there is one).
pub fn body(
    p: &RenderPane,
    area: Rect,
    chain: &[Context],
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
    owner: (TabId, usize),
) {
    let theme = cx.theme;
    // Layout feedback (E6): only text output is selectable; set below.
    p.set_text_area(Rect::default());
    if area.is_empty() {
        return;
    }
    let head = Rect { height: 1, ..area };
    let rest = Rect {
        y: area.y + 1,
        height: area.height - 1,
        ..area
    };
    let fill = |s: &str| fill_marked(s, chain, &cx.labels, &cx.values).line(theme.muted(), theme);
    match p.state() {
        State::Idle => {
            centered(
                vec![
                    headline("Render unavailable", theme),
                    Line::styled("Waiting for the engine to start", theme.muted()),
                ],
                area,
                frame,
            );
        }
        State::Pending { .. } => {
            // R5 MUST#2: name the renderer when known and show elapsed vs
            // the hard timeout (`Rendering with Chromium… 4s / 10s`).
            let head_text = match p.pending_renderer() {
                Some(name) => format!("Rendering with {name}… "),
                None => "Rendering… ".to_owned(),
            };
            let line = Line::from(vec![
                Span::styled(
                    format!("{} ", p.spinner()),
                    Style::default().fg(theme.accent),
                ),
                Span::styled(head_text, Style::default().fg(theme.text)),
                Span::styled(
                    format!(
                        "{}s / {}s",
                        p.pending_elapsed_secs(),
                        p.pending_timeout_secs()
                    ),
                    theme.muted(),
                ),
            ]);
            // Audit D7: a re-render of a response whose picture was shown
            // (new graphics, settings) keeps that picture under the status
            // row until the new one arrives, instead of blanking the pane.
            let stale = p.last_picture().filter(|_| cx.images.store.is_some());
            let stale = stale.and_then(|last| {
                let mut s = image::stale_for(&last, &cx.images.mode, rest, !last.page)?;
                if let Some(store) = cx.images.store {
                    image::resolve_cut(&mut s, store);
                }
                Some((last, s))
            });
            match stale {
                Some((last, s)) => {
                    frame.render_widget(Paragraph::new(line), head);
                    let blank = image::draw_stale(&s, cx.images.covered, frame.buffer_mut());
                    hits.push_image(ImagePlacement {
                        rect: s.rect,
                        key: s.key,
                        source: last.source,
                        ready: false,
                        occluded: false,
                        stale: Some(s),
                        under: 0,
                        blank,
                    });
                }
                None => centered(vec![line], area, frame),
            }
        }
        State::Failed(f) => {
            let label = f.category.map_or("Response", Category::title);
            // R5 QA-542: name the renderer that failed (`HTML · Chromium`).
            header(
                label,
                f.renderer.map(|n| (n, false)),
                head,
                frame,
                hits,
                theme,
            );
            let mut lines = vec![Line::styled(
                format!("✗ {}", f.message),
                Style::default().fg(theme.warn),
            )];
            if f.alternatives.len() > 1 || p.quick().is_some() {
                lines.push(fill("{render.cycle} tries another renderer"));
            }
            lines.push(fill("{render.toggle} shows the raw response"));
            centered(lines, rest, frame);
        }
        State::Ready(r) => {
            let can_cycle = r.alternatives.len() > 1;
            header(
                r.category.title(),
                Some((r.renderer_name, can_cycle)),
                head,
                frame,
                hits,
                theme,
            );
            subtitle(r, chain, head, frame, cx);
            if let RenderOutput::Pixels(px) = &r.output {
                // Layout feedback: scrolling counts rows at this width.
                p.set_cols(rest.width);
                picture(p, r, px, rest, chain, frame, hits, cx);
                return;
            }
            // A3: text that overflows gives the bar the last column (a
            // wrapped line never rewraps under a moving thumb) and is laid
            // out in the rest.
            let full = rest;
            let moved = p.scroll() > 0 || p.scroll_row() > 0;
            let rest = if rest.width > 12
                && (moved || super::end_of(r, rest.width, rest.height) != (0, 0))
            {
                Rect {
                    width: rest.width - 1,
                    ..rest
                }
            } else {
                rest
            };
            // Layout feedback: scrolling counts wrapped rows at this width.
            p.set_cols(rest.width);
            // A re-render (reload) may be shorter than the old one.
            let top = p.scroll().min(super::line_count(r).saturating_sub(1));
            let rows = visible_rows(
                output_lines(r),
                top,
                p.scroll_row(),
                rest.width,
                rest.height,
                theme,
            );
            frame.render_widget(Paragraph::new(rows), rest);
            // E6: the text is selectable; the selection is drawn over it.
            p.set_text_area(rest);
            if let Some(sel) = p.selection() {
                let refs = super::select::visible(r, top, p.scroll_row(), rest.width, rest.height);
                super::select::paint(r, &refs, sel, rest, frame.buffer_mut(), theme);
            }
            // A3: the bar, in lines: the last screenful starts at the end
            // line.
            if rest.width < full.width {
                let n = super::line_count(r);
                let end = super::end_of(r, rest.width, rest.height).0;
                crate::ui::kit::scrollbar::pane_with_view(
                    full,
                    owner,
                    n as u64,
                    n.saturating_sub(end).max(1) as u64,
                    top as u64,
                    frame.buffer_mut(),
                    hits,
                    theme,
                );
            }
        }
    }
}

/// The Render view's selection count (UX E6 request 4): while text is
/// selected, the characters of the text as shown are recorded for the
/// status line (QA-2743, next to Raw's `B sel`).
pub fn selection_status(p: &RenderPane, hits: &mut crate::hit::HitMap) {
    if !p.rendering() {
        return;
    }
    let Some(n) = p.selected_chars() else {
        return;
    };
    hits.set_render_selection(n);
}

/// The footer of a picture in `cols` cells, as the plain part and the
/// clickable protocol part: `PNG · 640 × 480 px` + `builtin · kitty ▸`.
/// Whole parts are dropped, never cut (UX R3 request 1): the backend
/// first, then the protocol (and with it the target), then the format;
/// when not even the size fits, nothing is drawn.
///
/// The protocol named is the one that draws (renderer audit D4): `kitty
/// placeholders` for kitty pictures shown through placeholder cells, and
/// with `why` (the reason another protocol than the one asked for draws)
/// `halfblocks · tmux passthrough off`.
///
/// The reason is what explains a coarse picture, so in a narrow footer it
/// outlives the parts that matter less (renderer audit run 3, S8: it used
/// to be the first to go). They are dropped in this order: the backend,
/// the word `tmux`, the protocol's name (`passthrough off ▸`), then the
/// format and the size on the left. Only when `passthrough off` does not
/// fit beside the request counter (or, for a plain picture, its size) is
/// the reason dropped, and the footer is the one without it.
pub fn picture_footer(
    page: &PixelPage,
    mode: &ImageMode,
    why: Option<&str>,
    cols: u16,
) -> (String, Option<String>) {
    let size = format!("{} × {} px", page.source.0, page.source.1);
    // R5: a page screenshot says what it refused (kept longest: it is
    // the isolation's evidence). A PDF (R7) makes no requests, so the
    // "0 requests blocked" counter would be noise — its page count and
    // isolation note are header rows instead.
    let counter = page
        .page
        .filter(|info| info.pdf.is_none())
        .map(|info| blocked_counter(&info));
    let left = match &counter {
        Some(c) => format!("{} · {size} · {c}", page.format),
        None => format!("{} · {size}", page.format),
    };
    let protocol = if mode.kitty_placeholders() {
        "kitty placeholders"
    } else {
        mode.protocol.key()
    };
    let backend = mode.backend.key();
    let mut candidates = Vec::with_capacity(20);
    if let Some(why) = why {
        let short = why.strip_prefix("tmux ").unwrap_or(why);
        let rights = [
            format!("{backend} · {protocol} · {why} ▸"),
            format!("{protocol} · {why} ▸"),
            format!("{protocol} · {short} ▸"),
            format!("{short} ▸"),
        ];
        let lefts = match &counter {
            Some(c) => vec![left.clone(), format!("{size} · {c}"), c.clone()],
            None => vec![left.clone(), size.clone()],
        };
        for l in lefts {
            candidates.extend(rights.iter().map(|r| (l.clone(), Some(r.clone()))));
        }
    }
    candidates.extend([
        (left.clone(), Some(format!("{backend} · {protocol} ▸"))),
        (left.clone(), Some(format!("{protocol} ▸"))),
        (left, None),
    ]);
    match counter {
        Some(c) => candidates.extend([(format!("{size} · {c}"), None), (c, None)]),
        None => candidates.push((size, None)),
    }
    for (l, t) in candidates {
        let w = width(&l) + t.as_deref().map_or(0, |t| 3 + width(t));
        if w <= cols {
            return (l, t);
        }
    }
    (String::new(), None)
}

/// Where a page wider than the pane is panned to (run 5, R5-1), for the
/// footer: `↔ 1200–2073 of 3000 px`, the visible columns of the captured
/// width in CSS pixels; `None` for a page that fits.
pub fn pan_hint(page: &PixelPage, v: &image::PageView) -> Option<String> {
    let info = page.page?;
    if v.max_left() == 0 {
        return None;
    }
    let (x, w) = v.clip.unwrap_or((0, page.width));
    let css = |px: u32| info.css_px(px);
    Some(format!(
        "↔ {}–{} of {} px",
        css(x),
        css(x.saturating_add(w)),
        css(page.width)
    ))
}

/// Draws the picture footer into the one-row `foot`; its protocol part is
/// a button for [`RenderCmd::NextImageProtocol`] (UX R3 request 2). A
/// page panned sideways (R5-1) leads with its position `hint`, kept
/// longest.
fn footer(
    page: &PixelPage,
    img: &image::ImageCx,
    foot: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
    hint: Option<&str>,
) {
    let hint = hint.filter(|h| width(h) <= foot.width);
    let room = hint.map_or(foot.width, |h| foot.width.saturating_sub(width(h) + 3));
    let (left, target) = picture_footer(page, &img.mode, img.why, room);
    let left = match hint {
        Some(h) if left.is_empty() => h.to_owned(),
        Some(h) => format!("{h} · {left}"),
        None => left,
    };
    let mut spans = vec![Span::styled(left.clone(), theme.muted())];
    if let Some(t) = target {
        spans.push(Span::styled(" · ", theme.muted()));
        let x = foot.x + width(&left) + 3;
        let w = width(&t).min(foot.width.saturating_sub(x - foot.x));
        hits.push(
            Rect::new(x, foot.y, w, 1),
            HitTarget::Button(Box::new(Action::Render(RenderCmd::NextImageProtocol))),
        );
        spans.push(Span::styled(t, Style::default().fg(theme.accent)));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), foot);
}

/// `12 requests blocked` (and, from R6, images served): a page render's
/// counter (design §4.6.10).
pub fn blocked_counter(info: &PageInfo) -> String {
    let n = info.blocked;
    let mut s = format!("{n} request{} blocked", if n == 1 { "" } else { "s" });
    if info.images_history > 0 {
        s.push_str(&format!(" · {} images from history", info.images_history));
    }
    if info.images_live > 0 {
        s.push_str(&format!(" · {} live", info.images_live));
    }
    s
}

/// The note for an SVG whose text is not drawn (UX R3 request 4).
pub const SVG_TEXT_NOTE: &str = "SVG text isn't drawn (no fonts) · {render.cycle} shows the source";

/// The hint tail for a picture in a pane too short to draw it (QA-161).
pub const PICTURE_TOO_SHORT: &str = "too short here · {render.toggle} for raw";

/// Draws the [`PICTURE_TOO_SHORT`] hint for a picture that has no room in
/// the single `area` row: its own size, then — while it fits — that the
/// pane is too short and how to reach the raw response (whole parts
/// dropped, never cut).
fn short_pane_hint(
    page: &PixelPage,
    area: Rect,
    chain: &[Context],
    frame: &mut Frame,
    cx: &RenderCx,
) {
    let size = format!("{} × {} px", page.source.0, page.source.1);
    let tail = crate::tools::fill_placeholders(PICTURE_TOO_SHORT, chain, &cx.labels, &cx.values);
    let line = [
        format!("{size} · {tail}"),
        format!("{size} · too short"),
        size.clone(),
    ]
    .into_iter()
    .find(|c| width(c) <= area.width)
    .unwrap_or(size);
    frame.render_widget(Paragraph::new(Line::styled(line, cx.theme.muted())), area);
}

/// A picture (R3): its notices (and the backend note) at the top, the
/// picture fitted and centred, the footer on the last row. Draws what the
/// image store holds (half blocks, or `ratatui-image`'s widget) and
/// records an [`ImagePlacement`]: the event loop encodes a missing size
/// off the UI thread and the terminal layer draws builtin pixels over
/// the half blocks after the frame.
#[allow(clippy::too_many_arguments)]
fn picture(
    p: &RenderPane,
    r: &Arc<Rendered>,
    page: &PixelPage,
    area: Rect,
    chain: &[Context],
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let img = &cx.images;
    // QA-161: a pane too short to show a footer and any picture would leave
    // a bare header over a blank row. Show a one-line hint (the size and how
    // to reach the raw response) on the row that is left instead.
    if area.height < 2 {
        if area.height == 1 {
            short_pane_hint(page, area, chain, frame, cx);
        }
        return;
    }
    let mut notes = super::note_lines(r);
    if page.text_not_drawn {
        let mut l = TextLine::default();
        l.push(
            &crate::tools::fill_placeholders(SVG_TEXT_NOTE, chain, &cx.labels, &cx.values),
            TextStyle::Muted,
        );
        notes.push(l);
    }
    if let Some(n) = img.notice {
        let mut l = TextLine::default();
        l.push(n, TextStyle::Muted);
        notes.push(l);
    }
    if let Some(info) = page.page.filter(|i| i.full_height > page.height) {
        // A page's lengths are CSS pixels, whatever `[render.chromium]
        // scale` made of the picture (run 3, S7: at scale 2 the notice
        // gave device pixels, twice the page's own numbers).
        let (cut, full) = (info.css_px(page.height), info.css_px(info.full_height));
        let mut l = TextLine::default();
        l.push(
            &format!("Page cut at {cut} px of {full} px"),
            TextStyle::Muted,
        );
        notes.push(l);
    }
    // Run 5, R5-1: a page wider than the capture's width cap says so, as
    // the height cut does (it was cut silently at the viewport's width).
    if let Some((info, full)) = page
        .page
        .and_then(|i| i.width_cut(page.width).map(|f| (i, f)))
    {
        let (cut, full) = (info.css_px(page.width), info.css_px(full));
        let mut l = TextLine::default();
        l.push(
            &format!("Page cut at {cut} px of {full} px wide"),
            TextStyle::Muted,
        );
        notes.push(l);
    }
    // R7 QA-701 / multi-page: a PDF without a network namespace is only
    // resource-limited (warn, persistent), and a PDF with more pages than
    // were drawn says so instead of dropping them silently.
    if let Some(pdf) = page.page.and_then(|i| i.pdf) {
        if !pdf.sandboxed {
            let mut l = TextLine::default();
            l.push(
                "⚠ no network sandbox (bwrap/unshare not found)",
                TextStyle::Warn,
            );
            notes.push(l);
        }
        if pdf.pages_capped() {
            let mut l = TextLine::default();
            l.push(
                &format!(
                    "showing pages 1–{} of {} (max_pages {})",
                    pdf.pages_rendered, pdf.pages_total, pdf.max_pages
                ),
                TextStyle::Muted,
            );
            notes.push(l);
        }
    }
    let footer_rows = u16::from(area.height >= 2);
    let rows = visible_rows(
        notes.iter().map(|l| (std::borrow::Cow::Borrowed(l), false)),
        0,
        0,
        area.width,
        area.height.saturating_sub(footer_rows + 1),
        theme,
    );
    let used = u16::try_from(rows.len()).unwrap_or(u16::MAX);
    frame.render_widget(
        Paragraph::new(rows),
        Rect {
            height: used,
            ..area
        },
    );
    let space = Rect {
        y: area.y.saturating_add(used),
        height: area.height.saturating_sub(used + footer_rows),
        ..area
    };
    // R5: a page is drawn at the pane's width from the top-left and
    // scrolled; only the visible slice is encoded. R6/R11: a page that is
    // about to be replaced by a render for this width is not scaled down
    // to it meanwhile, but shown as it is, cut off. Run 5, R5-1: a page
    // wider than its viewport is drawn at the viewport's scale and panned.
    let view = page.page.filter(|_| !space.is_empty()).map(|info| {
        let view = if p.reflow_pending() {
            image::page_clip_at
        } else {
            image::page_view_at
        };
        let v = view(
            page.width,
            page.height,
            info.view_px(page.width),
            (space.width, space.height),
            &img.mode,
            p.page_top(),
            p.page_left(),
        );
        p.set_page_max(v.max_top());
        p.set_page_left_max(v.max_left());
        v
    });
    if footer_rows > 0 {
        let foot = Rect {
            y: area.y + area.height - 1,
            height: 1,
            ..area
        };
        let hint = view.and_then(|v| pan_hint(page, &v));
        footer(page, img, foot, frame, hits, theme, hint.as_deref());
    }
    if space.is_empty() {
        return;
    }
    let Some(store) = img.store else {
        centered(
            vec![Line::styled(
                format!("{} × {} px", page.width, page.height),
                theme.muted(),
            )],
            space,
            frame,
        );
        return;
    };
    let (rect, crop, clip) = if let Some(v) = view {
        let rect = Rect {
            width: v.cols,
            height: v.rows,
            ..space
        };
        (rect, Some(v.crop), v.clip)
    } else {
        let (cols, rows) = image::fit(
            page.width,
            page.height,
            (space.width, space.height),
            &img.mode,
        );
        (image::centre(space, cols, rows), None, None)
    };
    let key = ImageKey {
        id: page.id,
        cols: rect.width,
        rows: rect.height,
        mode: img.mode,
        crop,
        clip,
    };
    if store.is_failed(&key) {
        centered(
            vec![Line::styled(
                "✗ This picture could not be scaled".to_owned(),
                Style::default().fg(theme.warn),
            )],
            space,
            frame,
        );
        return;
    }
    let mut stale = None;
    // The render the stand-in comes from (run 4, R4-2: its edge colours
    // the strip beside it).
    let mut stale_source = None;
    // The cells under the pixels were left blank (run 4, R4-3).
    let mut blank = false;
    let ready = match store.get(&key) {
        Some(enc) => {
            // Layout feedback (audit D7): what the next size shows while
            // it is encoded.
            p.set_last_picture(
                || image::LastPicture {
                    key,
                    enc: Arc::clone(enc),
                    source: ImageRef(Arc::clone(r)),
                    page: page.page.is_some(),
                },
                &key,
            );
            #[cfg(feature = "render-ratatui-image")]
            if let Some(proto) = enc.proto.as_ref().filter(|_| !img.covered) {
                frame.render_widget(ratatui_image::Image::new(proto), rect);
                return;
            }
            // Run 4, R4-3: no half blocks under Sixel / iTerm2 pixels.
            blank = enc.escape.is_some() && image::blank_under(&key.mode, img.covered);
            if blank {
                image::draw_blank(rect, frame.buffer_mut());
            } else {
                image::draw_cells(enc, rect, frame.buffer_mut());
            }
            // Audit D4: a kitty picture inside tmux is these cells.
            image::draw_placeholders(enc, &key.mode, rect, frame.buffer_mut());
            true
        }
        None => {
            // Audit D7, R6, R11: the encoding drawn last (another size,
            // slice or render of this response) stays at its own size,
            // cut off at the new rect, until this one lands; the spinner
            // is only for a response that never had a picture here.
            let last = p.last_picture();
            stale = last
                .as_ref()
                .and_then(|last| image::stale_for(last, &img.mode, rect, page.page.is_none()));
            stale_source = last.map(|last| last.source);
            if let Some(s) = &mut stale {
                // Run 4, R4-1: a large part is cut off the UI thread.
                image::resolve_cut(s, store);
                blank = image::draw_stale(s, img.covered, frame.buffer_mut());
            }
            false
        }
    };
    // Run 3, S6: the pane grew and the page is being rendered again for
    // its width. Until that lands, the cells beside the old, narrower
    // picture go on in the page's edge colour instead of staying blank.
    if page.page.is_some() && p.reflow_pending() {
        let drawn = match (&stale, ready) {
            (_, true) => Some((page, key.clip, rect)),
            (Some(s), false) => stale_source
                .as_ref()
                .and_then(ImageRef::page)
                .map(|old| (old, s.key.clip, s.rect)),
            (None, false) => None,
        };
        if let Some((source, clip, at)) = drawn {
            let shown = clip.map_or(source.width, |(x, w)| x + w);
            image::fill_beside(source, shown, &img.mode, at, space, frame.buffer_mut());
        }
    }
    if !ready && stale.is_none() {
        // The Pending spinner's look (UX R3 request 3); the app ticks
        // it while a shown placement is not ready.
        centered(
            vec![Line::from(vec![
                Span::styled(
                    format!("{} ", img.spinner()),
                    Style::default().fg(theme.accent),
                ),
                Span::styled("Scaling the picture…", theme.muted()),
            ])],
            space,
            frame,
        );
    }
    hits.push_image(ImagePlacement {
        rect,
        key,
        source: ImageRef(Arc::clone(r)),
        ready,
        occluded: false,
        stale,
        under: 0,
        blank,
    });
}

/// The header row: `HTML · Decoded body ▸`. The renderer name cycles on
/// click when there is another one. Notices are rows of the output.
fn header(
    category: &str,
    renderer: Option<(&str, bool)>,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    // At the start of the line the category is capitalised (`Image ·
    // Image ▸`); `Category::title` stays lowercase for mid-sentence use.
    let category = capitalised(category);
    let mut x = area.x + width(&category);
    let mut spans = vec![Span::styled(category, theme.muted())];
    if let Some((name, cycle)) = renderer {
        spans.push(Span::styled(" · ", theme.muted()));
        x += 3;
        let label = if cycle {
            format!("{name} ▸")
        } else {
            name.to_owned()
        };
        let w = width(&label);
        let style = if cycle {
            Style::default().fg(theme.accent)
        } else {
            theme.muted()
        };
        if cycle {
            let r = Rect::new(x, area.y, w.min(area.width.saturating_sub(x - area.x)), 1);
            hits.push(
                r,
                HitTarget::Button(Box::new(Action::Render(RenderCmd::Cycle))),
            );
        }
        spans.push(Span::styled(label, style));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// R4 UX review: after the header's renderer, muted, the key that cycles
/// and what it shows next (`· Alt+N source`), then `· truncated · 256 KiB
/// of 1.2 MiB` when the output is cut. Drawn after [`header`] on the same
/// row, from where its text ends.
fn subtitle(r: &Rendered, chain: &[Context], head: Rect, frame: &mut Frame, cx: &RenderCx) {
    let theme = cx.theme;
    let mut parts = Vec::new();
    if r.alternatives.len() > 1 {
        // R5 MUST#1: show every deliverable cycle key (`Alt+N / F6`), so a
        // terminal that swallows Alt still shows a usable way to cycle.
        let key = cycle_keys(cx, chain);
        if let (Some(key), Some(next)) = (key, super::next_alternative(r)) {
            parts.push(format!("{key} {}", super::short_name(next)));
        }
    }
    if let RenderOutput::Text(t) = &r.output {
        if let Some(cut) = &t.cut {
            parts.push(format!("truncated · {cut}"));
        }
    }
    if parts.is_empty() {
        return;
    }
    let mut used = width(&capitalised(r.category.title())) + 3 + width(r.renderer_name);
    if r.alternatives.len() > 1 {
        used += 2;
    }
    let x = head.x.saturating_add(used);
    let w = head.right().saturating_sub(x);
    if w == 0 {
        return;
    }
    let text = format!(" · {}", parts.join(" · "));
    frame.render_widget(
        Paragraph::new(Span::styled(text, theme.muted())),
        Rect::new(x, head.y, w, 1),
    );
}

/// The cycle keys to show in the header (R5 MUST#1): every deliverable
/// binding of `render.cycle` in display order, joined `Alt+N / F6`, up to
/// two; falls back to the first binding when none is deliverable.
fn cycle_keys(cx: &RenderCx, chain: &[Context]) -> Option<String> {
    let action = Action::Render(RenderCmd::Cycle);
    let chords = cx.labels.chords(&action, chain);
    let shown: Vec<String> = chords
        .iter()
        .filter(|c| cx.labels.deliverable(c))
        .take(2)
        .map(|c| cx.labels.full(c))
        .collect();
    if shown.is_empty() {
        cx.labels.primary_full(&action, chain)
    } else {
        Some(shown.join(" / "))
    }
}

/// `s` with its first character upper-cased (`image` → `Image`).
pub fn capitalised(s: &str) -> String {
    let mut chars = s.chars();
    chars
        .next()
        .map(|f| f.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

fn headline(s: &str, theme: &Theme) -> Line<'static> {
    Line::styled(
        s.to_owned(),
        Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
    )
}

/// Centred, word-wrapped lines.
fn centered(lines: Vec<Line<'static>>, area: Rect, frame: &mut Frame) {
    if area.is_empty() {
        return;
    }
    let rows = u16::try_from(lines.len()).unwrap_or(u16::MAX);
    let top = area.height.saturating_sub(rows) / 2;
    let body = Rect {
        y: area.y.saturating_add(top),
        height: area.height.saturating_sub(top),
        ..area
    };
    frame.render_widget(
        Paragraph::new(lines)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true }),
        body,
    );
}
