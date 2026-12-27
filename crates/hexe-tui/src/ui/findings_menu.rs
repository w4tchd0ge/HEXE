//! Draws the findings menu (`shell::findings_menu`): a framed dropdown
//! hanging under the stats bar's `findings N`, never over the status line.
//!
//! ```text
//! ┏ Findings ──────────────────────── all  active  passive ┓
//! ┃▸•HIGH  active   Reflected XSS in q      shop.test/search┃
//! ┃  MED   passive  Server version disclosed  shop.test     ┃
//! ┗ enter open · f filter · ^R to Recast · esc close ━━━━━━━┛
//! ```
//!
//! Rows are [`HitTarget::MenuRow`] level 0 (a click opens the detail);
//! the filter words are level 1 (a click picks that filter). The detail
//! shows the check's description, the insertion point (active issues) and
//! the evidence exchange's request and response, escaped like every other
//! viewer, scrolled by line. Pure: reads state, writes the frame and the
//! hit map.

use hexe_core::http::HttpMessage;
use hexe_core::scanner::{IssueSource, IssueSummary};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear};
use ratatui::Frame;

use crate::action::Action;
use crate::app::AppState;
use crate::hit::{HitMap, HitTarget};
use crate::keymap::Context;
use crate::shell::findings_menu::{FindingsMenu, View};
use crate::shell::glyphs::Glyph;

/// The widest the panel gets.
pub const MAX_W: u16 = 96;
/// The tallest the panel gets (frame included).
pub const MAX_H: u16 = 16;
/// The filters in their switch order (the level-1 menu rows).
pub const FILTERS: [IssueSource; 3] = [IssueSource::All, IssueSource::Active, IssueSource::Passive];
/// Most bytes of a message the detail shows.
const DETAIL_CAP: usize = 64 * 1024;
/// Inner width from which the host column is drawn (it drops first).
const HOST_FROM: u16 = 66;

/// The menu's rect on `screen` (which starts at the top bar's last row,
/// `shell::top_panel::overlay_area`): right below the bar, its left edge at
/// `anchor` (the findings segment; else the left), `min(96, screen − 2)` wide, at most [`MAX_H`] tall
/// and never over the status line.
pub fn panel(screen: Rect, anchor: Option<Rect>) -> Rect {
    let w = MAX_W.min(screen.width.saturating_sub(2)).max(1);
    let top = screen.y.saturating_add(1);
    // Rows between the top and the status line.
    let room = screen.bottom().saturating_sub(1).saturating_sub(top);
    let h = MAX_H.min(room).max(1);
    let want_x = anchor.map_or(screen.x.saturating_add(1), |a| a.x.saturating_sub(1));
    let max_x = screen.right().saturating_sub(1).saturating_sub(w);
    let x = want_x.min(max_x).max(screen.x.saturating_add(1).min(max_x));
    Rect::new(x, top, w, h)
}

/// The rows the list shows at once in `panel`.
pub fn visible_rows(panel: Rect) -> usize {
    usize::from(panel.height.saturating_sub(2))
}

/// Draws `m` over `area` (the whole screen).
pub fn render(
    state: &AppState,
    m: &FindingsMenu,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
) {
    let theme = &state.theme;
    let rect = panel(area, m.anchor);
    frame.render_widget(Clear, rect);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Thick)
        .border_style(Style::default().fg(theme.border_focus))
        .style(Style::default().bg(theme.surface).fg(theme.text));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    hits.push(rect, HitTarget::Overlay);
    let buf = frame.buffer_mut();
    // Top edge: the title, and the filter switch at the right (list only).
    let title = match m.view {
        View::List => " Findings ".to_owned(),
        View::Detail => " Finding ".to_owned(),
    };
    buf.set_string(rect.x.saturating_add(1), rect.y, &title, theme.accented());
    if m.view == View::List {
        let words: Vec<&str> = FILTERS.iter().map(|f| f.word()).collect();
        let width: u16 = words
            .iter()
            .map(|w| u16::try_from(w.len()).unwrap_or(0) + 2)
            .sum::<u16>();
        let start = rect.right().saturating_sub(1).saturating_sub(width);
        if start > rect.x.saturating_add(1) + crate::ui::width(&title) {
            let mut x = start;
            for (i, (f, w)) in FILTERS.iter().zip(words).enumerate() {
                let cell = Rect::new(x, rect.y, u16::try_from(w.len()).unwrap_or(0) + 2, 1);
                let st = if *f == m.filter {
                    theme.selected().add_modifier(Modifier::BOLD)
                } else {
                    theme.muted()
                };
                buf.set_string(x, rect.y, format!(" {w} "), st);
                hits.push(cell, HitTarget::MenuRow { level: 1, row: i });
                x = x.saturating_add(cell.width);
            }
        }
    }
    // Bottom edge: the keys of this view.
    let hints = hints(state, m);
    let max = rect.width.saturating_sub(3);
    buf.set_line(
        rect.x.saturating_add(1),
        rect.bottom().saturating_sub(1),
        &Line::from(vec![Span::styled(
            crate::ui::ellipsize(&format!(" {hints} "), max),
            theme.muted(),
        )]),
        max,
    );
    let shown = match m.view {
        View::List => render_list(state, m, inner, frame, hits),
        View::Detail => render_detail(state, m, inner, frame),
    };
    // A3: the list's or the detail's scroll bar, on the right border.
    if let Some((total, top)) = shown {
        crate::ui::kit::scrollbar::overlay(
            rect,
            inner,
            0,
            total,
            top,
            frame.buffer_mut(),
            hits,
            theme,
        );
    }
}

/// The bottom edge's hint text with live keys.
fn hints(state: &AppState, m: &FindingsMenu) -> String {
    let labels = state.labeler();
    let chain = [Context::FindingsMenu];
    let key = |a: Action| labels.primary_compact(&a, &chain);
    let dot = state.theme.glyphs.glyph(Glyph::Dot);
    let mut parts: Vec<String> = Vec::new();
    let mut add = |k: Option<String>, verb: &str| {
        if let Some(k) = k {
            parts.push(format!("{k} {verb}"));
        }
    };
    let filter = Action::Shell(crate::shell::quick_menu::ShellCmd::FindingsFilter);
    match m.view {
        View::List => {
            if !m.rows.is_empty() {
                add(key(Action::Confirm), "open");
            }
            add(key(filter), "filter");
            if m.current()
                .is_some_and(|r| r.evidence.is_some() && !r.third_party)
            {
                add(key(Action::SendToRecast), "to Recast");
            }
            add(key(Action::Cancel), "close");
        }
        View::Detail => {
            if m.current()
                .is_some_and(|r| r.evidence.is_some() && !r.third_party)
            {
                add(key(Action::SendToRecast), "to Recast");
            }
            add(key(Action::Cancel), "back");
        }
    }
    parts.join(&format!(" {dot} "))
}

/// The list rows, or the empty or loading state; the rows and the first
/// one shown, when there are rows.
fn render_list(
    state: &AppState,
    m: &FindingsMenu,
    inner: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
) -> Option<(usize, usize)> {
    let theme = &state.theme;
    let buf = frame.buffer_mut();
    if inner.height == 0 || inner.width == 0 {
        return None;
    }
    if m.rows.is_empty() {
        let lines = if m.loaded {
            empty_lines(state, m.filter, m.passive_on)
        } else {
            vec![Line::styled("Loading…", theme.muted())]
        };
        let mut y = inner.y;
        for line in lines {
            if y >= inner.bottom() {
                break;
            }
            buf.set_line(
                inner.x.saturating_add(1),
                y,
                &line,
                inner.width.saturating_sub(2),
            );
            y = y.saturating_add(1);
        }
        return None;
    }
    let visible = usize::from(inner.height);
    let top = m.top.min(m.rows.len().saturating_sub(visible));
    let show_host = inner.width >= HOST_FROM;
    for (i, row) in m.rows.iter().enumerate().skip(top).take(visible) {
        let y = inner.y + u16::try_from(i - top).unwrap_or(0);
        let rect = Rect::new(inner.x, y, inner.width, 1);
        let selected = i == m.selected;
        let line = row_line(state, m, row, selected, inner.width, show_host);
        if selected {
            buf.set_style(rect, theme.selected());
        }
        buf.set_line(inner.x, y, &line, inner.width);
        hits.push(rect, HitTarget::MenuRow { level: 0, row: i });
    }
    Some((m.rows.len(), top))
}

/// One list row: `▸•HIGH  active   title…   host/path`.
fn row_line(
    state: &AppState,
    m: &FindingsMenu,
    row: &IssueSummary,
    selected: bool,
    width: u16,
    show_host: bool,
) -> Line<'static> {
    let theme = &state.theme;
    let g = theme.glyphs;
    let mark = if selected { g.glyph(Glyph::Focus) } else { " " };
    let new = if m.is_new(row) {
        g.glyph(Glyph::Unsent)
    } else {
        " "
    };
    let sev = crate::tools::scanner::sev_upper(row.severity);
    let source = row.source.word();
    // marker(1) new(1) severity(4) gap(2) source(7) gap(2)
    let fixed: u16 = 1 + 1 + 4 + 2 + 7 + 2;
    let rest = width.saturating_sub(fixed);
    let loc = crate::ui::escape::escaped_text(&row.location);
    let loc_w = if show_host {
        crate::ui::width(&loc).min(rest * 2 / 5).min(40)
    } else {
        0
    };
    let title_w = rest.saturating_sub(if loc_w > 0 { loc_w + 2 } else { 0 });
    let title = crate::ui::ellipsize(&crate::ui::escape::escaped_text(&row.title), title_w);
    let pad = usize::from(title_w).saturating_sub(usize::from(crate::ui::width(&title)));
    let mut spans = vec![
        Span::styled(mark.to_owned(), theme.accented()),
        Span::styled(new.to_owned(), theme.accented()),
        Span::styled(format!("{sev:<4}"), theme.severity(row.severity)),
        Span::raw("  "),
        Span::styled(format!("{source:<7}"), theme.muted()),
        Span::raw("  "),
        Span::styled(title, Style::default().fg(theme.text)),
    ];
    if loc_w > 0 {
        spans.push(Span::raw(" ".repeat(pad + 2)));
        spans.push(Span::styled(
            crate::ui::ellipsize(&loc, loc_w),
            theme.muted(),
        ));
    }
    if selected {
        // The selected row's colours come from the row style.
        for s in spans.iter_mut().skip(2) {
            s.style = s.style.fg(theme.selection_fg);
        }
    }
    Line::from(spans)
}

/// The empty state: `No findings yet` and how to start (live keys).
fn empty_lines(state: &AppState, filter: IssueSource, passive_on: bool) -> Vec<Line<'static>> {
    let theme = &state.theme;
    let head = match filter {
        IssueSource::All => "No findings yet",
        IssueSource::Active => "No active findings yet",
        IssueSource::Passive => "No passive findings yet",
    };
    let how = if passive_on {
        "Passive checks read proxied traffic in scope and its Referers; for an active scan press \
         {insertion.toggle} on a request, then pick a check."
    } else {
        "Passive checks are off ([scanner] passive); for an active scan press \
         {insertion.toggle} on a request, then pick a check."
    };
    let how = state.fill_keys_for_menu(how);
    let mut lines = vec![
        Line::styled(
            head.to_owned(),
            Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        ),
        Line::raw(""),
    ];
    // Wrapped to the panel by the caller's width: kept short words.
    for part in wrap(&how, 54) {
        lines.push(Line::styled(part, theme.muted()));
    }
    lines
}

/// `text` cut into lines of at most `cols` cells at spaces.
fn wrap(text: &str, cols: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut line = String::new();
    for word in text.split(' ') {
        if !line.is_empty() && line.chars().count() + 1 + word.chars().count() > cols {
            out.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        out.push(line);
    }
    out
}

/// The detail's lines for the selected row (shared with the app's
/// scrolling bound).
pub fn detail_lines(state: &AppState, m: &FindingsMenu, cols: u16) -> Vec<Line<'static>> {
    let theme = &state.theme;
    let Some(row) = m.current() else {
        return vec![Line::styled("Nothing selected", theme.muted())];
    };
    let bold = Style::default().fg(theme.text).add_modifier(Modifier::BOLD);
    let muted = theme.muted();
    let text = Style::default().fg(theme.text);
    let cols = cols.max(10);
    let mut lines = vec![Line::from(vec![
        Span::styled(
            format!("{:<4}", crate::tools::scanner::sev_upper(row.severity)),
            theme.severity(row.severity),
        ),
        Span::raw("  "),
        Span::styled(crate::ui::escape::escaped_text(&row.title), bold),
    ])];
    lines.push(Line::from(vec![
        Span::styled(format!("{} · ", row.source.word()), muted),
        Span::styled(crate::ui::escape::escaped_text(&row.location), text),
        Span::styled(
            if row.occurrences > 1 {
                format!(" · seen {} times", row.occurrences)
            } else {
                String::new()
            },
            muted,
        ),
    ]));
    if let Some(point) = &row.insertion {
        lines.push(Line::from(vec![
            Span::styled("insertion point ", muted),
            Span::styled(crate::ui::escape::escaped_text(point), text),
        ]));
    }
    lines.push(Line::raw(""));
    match &row.description {
        Some(d) => lines.extend(crate::ui::escape::wrap_escaped(d, text, theme, cols)),
        None => lines.push(Line::styled("No description", muted)),
    }
    lines.push(Line::raw(""));
    let Some(_) = row.evidence else {
        lines.push(Line::styled("No evidence exchange", muted));
        return lines;
    };
    match m.evidence.record() {
        Some(rec) => {
            lines.push(Line::styled("Request", bold));
            lines.extend(message_lines(&rec.request, state, cols));
            lines.push(Line::raw(""));
            lines.push(Line::styled("Response", bold));
            match &rec.response {
                Some(r) => lines.extend(message_lines(r, state, cols)),
                None => lines.push(Line::styled("No response", muted)),
            }
        }
        None if m.evidence.loading() => lines.push(Line::styled("Loading the evidence…", muted)),
        None => lines.push(Line::styled("The evidence is no longer in history", muted)),
    }
    lines
}

/// A message as escaped, wrapped text lines (the first [`DETAIL_CAP`]
/// bytes; the rest is said).
fn message_lines(msg: &HttpMessage, state: &AppState, cols: u16) -> Vec<Line<'static>> {
    let theme = &state.theme;
    let bytes = msg.as_bytes();
    let cut = bytes.len() > DETAIL_CAP;
    let shown = bytes.get(..DETAIL_CAP.min(bytes.len())).unwrap_or(bytes);
    let text = String::from_utf8_lossy(shown);
    let base = Style::default().fg(theme.text);
    let mut out = Vec::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() {
            out.push(Line::raw(""));
            continue;
        }
        out.extend(crate::ui::escape::wrap_escaped(line, base, theme, cols));
    }
    if cut {
        out.push(Line::styled(
            format!("… {} more bytes", bytes.len() - DETAIL_CAP),
            theme.muted(),
        ));
    }
    out
}

/// The detail view, from its scroll position; its lines and the first one
/// shown.
fn render_detail(
    state: &AppState,
    m: &FindingsMenu,
    inner: Rect,
    frame: &mut Frame,
) -> Option<(usize, usize)> {
    if inner.height == 0 || inner.width < 3 {
        return None;
    }
    let cols = inner.width.saturating_sub(2);
    let lines = detail_lines(state, m, cols);
    let buf = frame.buffer_mut();
    let top = m.scroll.min(lines.len().saturating_sub(1));
    for (i, line) in lines
        .iter()
        .skip(top)
        .take(usize::from(inner.height))
        .enumerate()
    {
        let y = inner.y + u16::try_from(i).unwrap_or(0);
        buf.set_line(inner.x.saturating_add(1), y, line, cols);
    }
    Some((lines.len(), top))
}
