//! Drawing the discovered-URL table (L6): its breadcrumb title, the head
//! (`URLs · 37 of 52 kept · 15 not on this service · 10 000 cap`), the
//! filter bar with chips, the sortable column header, the rows and the
//! empty states; and, while the table has the tree's place, the selected
//! URL's details. Pure functions of the tool's state; every URL, type and
//! redirect goes through [`text::esc`].

use hexe_core::assets::{DiscoveredUrl, UrlTally};
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use super::render::{field, push, DLine, Role};
use super::urls::{is_new, last_job, UrlRow, UrlTable};
use super::{text, Services};
use crate::action::Action;
use crate::hit::{HitTarget, LayoutNote};
use crate::theme::Theme;
use crate::tools::proxy::columns;
use crate::tools::proxy::render::{empty_state, padded};
use crate::tools::tab::TabId;
use crate::tools::target::actions::{ServiceToggle, TargetCmd, UrlChip, UrlSort};
use crate::tools::target::{Target, SLOT_SVC_URLS};
use crate::tools::{pane_block, RenderCx, ToolView};

/// The filter field's placeholder.
pub const FILTER_PLACEHOLDER: &str = "status:200,403 size:!1234 type:json";

/// The filter text keeps at least this many cells before chips drop.
const MIN_TEXT: u16 = 14;

/// Fewest cells the path column keeps before other columns drop.
const MIN_PATH: usize = 16;

/// Marks a row marked for a multi-row action.
pub const MARK: &str = "✓";

/// Marks a URL new in the last run.
pub const NEW: &str = "•";

/// One optional column: header, width, sort.
struct Col {
    key: &'static str,
    head: &'static str,
    width: usize,
    sort: UrlSort,
}

/// Optional columns, in drop order reversed (Type drops first).
const COLS: [Col; 4] = [
    Col {
        key: "size",
        head: "Size",
        width: 9,
        sort: UrlSort::Size,
    },
    Col {
        key: "words",
        head: "Words",
        width: 7,
        sort: UrlSort::Words,
    },
    Col {
        key: "lines",
        head: "Lines",
        width: 6,
        sort: UrlSort::Lines,
    },
    Col {
        key: "type",
        head: "Type",
        width: 10,
        sort: UrlSort::Type,
    },
];

/// One column of the header row the tree lists (`nodes.rs`): its key
/// among the header's children, the drawn label, the sort a press runs
/// and whether the width sheds the column (it stays in the tree, §18).
pub(in crate::tools::target) struct TreeCol {
    pub key: &'static str,
    pub label: &'static str,
    pub sort: UrlSort,
    pub hidden: bool,
}

/// The header columns in display order, as the tree lists them. `width`
/// is the last frame's table width (the `urls_area` note); `None` (no
/// frame has drawn the table yet) sheds nothing. The status and path
/// columns are always drawn; the optional ones drop from the right.
pub(in crate::tools::target) fn tree_cols(width: Option<u16>) -> Vec<TreeCol> {
    let fit = width.map(|w| columns_for(usize::from(w)));
    let shed = |sort: UrlSort| {
        fit.as_ref()
            .is_some_and(|f| !f.iter().any(|c| c.sort == sort))
    };
    let mut out = vec![TreeCol {
        key: "status",
        label: "St",
        sort: UrlSort::Status,
        hidden: false,
    }];
    for c in COLS.iter() {
        out.push(TreeCol {
            key: c.key,
            label: c.head,
            sort: c.sort,
            hidden: shed(c.sort),
        });
    }
    out.push(TreeCol {
        key: "path",
        label: "Path",
        sort: UrlSort::Path,
        hidden: false,
    });
    out
}

/// Cells before the status: selection, mark, new.
const LEAD: usize = 3;
/// The status column.
const STATUS_W: usize = 3;

/// `1 234`: thousands grouped with a space.
pub fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// `json` for `application/json; charset=utf-8`, `html` for
/// `text/html`: the subtype (after a `+` suffix's plus), escaped.
pub fn short_type(ct: &str) -> String {
    let base = ct.split(';').next().unwrap_or_default().trim();
    let sub = base.split_once('/').map_or(base, |(_, s)| s);
    let sub = sub.rsplit_once('+').map_or(sub, |(_, s)| s);
    text::esc(&sub.to_ascii_lowercase())
}

/// The path and query of `u` (the origin is the service's).
pub fn shown_path(u: &DiscoveredUrl) -> String {
    hexe_core::assets::validate::http_url(&u.url)
        .map(|p| p.target)
        .unwrap_or_else(|_| u.url.clone())
}

/// The status colour: 2xx ok, 401/403 highlighted, other 4xx muted, 5xx
/// danger.
pub fn status_style(status: Option<u16>, theme: &Theme) -> Style {
    match status {
        Some(200..=299) => Style::default().fg(theme.ok),
        Some(300..=399) => Style::default().fg(theme.text),
        Some(401 | 403) => Style::default().fg(theme.warn).add_modifier(Modifier::BOLD),
        Some(500..=599) => Style::default().fg(theme.danger),
        _ => theme.muted(),
    }
}

/// `Map › 192.0.2.10:443 › URLs`: the lens names the Map (UA2 fix round).
pub fn breadcrumb_in(s: &Services) -> String {
    let root = crate::shell::lens::Lens::Map.title();
    let at = s
        .urls
        .as_ref()
        .and_then(|t| s.service(t.service))
        .and_then(|v| s.host(v.host_id).map(|h| text::esc(&text::host_port(h, v))));
    match at {
        Some(at) => format!("{root} › {at} › URLs"),
        None => format!("{root} › URLs"),
    }
}

/// The head: `URLs · 37 of 52 kept · 15 not on this service · 10 000 cap`
/// (the last run's tally when it dropped hits, else `URLs · 52`), then
/// `· 12 shown` while the filter narrows.
pub fn head_text(t: &UrlTable, urls: &[DiscoveredUrl], tally: Option<&UrlTally>) -> String {
    let n = |v: usize| grouped(u64::try_from(v).unwrap_or(u64::MAX));
    let dropped = tally.filter(|t| t.dropped() > 0);
    let mut parts = vec![match dropped {
        Some(tl) => format!(
            "URLs · {} of {} kept",
            grouped(tl.kept),
            grouped(tl.found())
        ),
        None => format!("URLs · {}", n(urls.len())),
    }];
    // What the view does comes before the drop details, which are cut
    // first when the pane is narrow (UX §15.24 #1, #3, #4).
    if t.filter.is_active() {
        parts.push(format!("{} shown", n(t.shown())));
    }
    if t.grouped {
        parts.push("grouped".to_owned());
    }
    parts.push(format!("sort {}", t.sort.label()));
    if let Some(tl) = dropped {
        if tl.foreign > 0 {
            parts.push(format!("{} not on this service", grouped(tl.foreign)));
        }
        if tl.invalid > 0 {
            parts.push(format!("{} invalid", grouped(tl.invalid)));
        }
        if tl.capped > 0 {
            parts.push(format!(
                "{} cap",
                n(hexe_core::assets::MAX_URLS_PER_SERVICE)
            ));
        }
    }
    parts.join(" · ")
}

/// Which optional columns fit in `width` cells (the path keeps
/// [`MIN_PATH`]).
fn columns_for(width: usize) -> Vec<&'static Col> {
    let mut cols: Vec<&Col> = COLS.iter().collect();
    let used = |cs: &[&Col]| LEAD + STATUS_W + cs.iter().map(|c| c.width + 2).sum::<usize>() + 2;
    while !cols.is_empty() && used(&cols) + MIN_PATH > width {
        cols.pop();
    }
    cols
}

/// Draws the table in `rect` as pane `pane` of the view.
#[allow(clippy::too_many_arguments)]
pub fn render_table(
    t: &Target,
    index: TabId,
    pane: usize,
    rect: Rect,
    focused: bool,
    frame: &mut Frame,
    hits: &mut crate::tools::target::nodes::Placer<'_>,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let s = &t.services;
    let Some(table) = &s.urls else { return };
    // Wide form (UX §15.24 #2): the selected URL's details stacked under
    // the table.
    let rect = if pane == super::super::SVC_DETAIL && rect.height >= WIDE_MIN_ROWS {
        let below = Rect {
            y: rect.y + rect.height - DETAIL_ROWS,
            height: DETAIL_ROWS,
            ..rect
        };
        render_stacked_detail(s, below, frame, hits, theme);
        Rect {
            height: rect.height - DETAIL_ROWS,
            ..rect
        }
    } else {
        rect
    };
    let title = breadcrumb_in(s);
    let block = pane_block(&title, focused, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let content = padded(inner, theme);
    if content.height < 3 || content.width < 12 {
        return;
    }
    let chain = t.pane_chain(pane);
    let results = s.results(table.service);
    let urls = s.table_urls();
    let tally = results.and_then(|r| r.tally.as_ref());
    let width = usize::from(content.width);
    // Head, with the marks count on the right.
    let head = head_text(table, urls, tally);
    let marks = (!table.marked.is_empty()).then(|| format!("{} marked", table.marked.len()));
    let marks_w = marks.as_deref().map_or(0, |m| columns::cells(m) + 2);
    let head_fit = columns::fit(
        &head,
        u16::try_from(width.saturating_sub(marks_w)).unwrap_or(0),
    );
    let warn = tally.is_some_and(|t| t.dropped() > 0);
    let mut spans = vec![Span::styled(
        head_fit.clone(),
        if warn {
            Style::default().fg(theme.warn)
        } else {
            Style::default().fg(theme.text).add_modifier(Modifier::BOLD)
        },
    )];
    if let Some(m) = &marks {
        let gap = width.saturating_sub(columns::cells(&head_fit) + columns::cells(m));
        spans.push(Span::raw(" ".repeat(gap)));
        spans.push(Span::styled(m.clone(), theme.accented()));
    }
    frame.render_widget(
        Paragraph::new(Line::from(spans)),
        Rect::new(content.x, content.y, content.width, 1),
    );
    let bar = Rect::new(content.x, content.y + 1, content.width, 1);
    render_bar(t, table, bar, focused, frame, hits, cx, &chain);
    let header = Rect::new(content.x, content.y + 2, content.width, 1);
    let body = Rect {
        y: content.y + 3,
        height: content.height - 3,
        ..content
    };
    hits.note(index, SLOT_SVC_URLS, LayoutNote::Area(body));
    let cols = columns_for(width);
    // Empty states.
    let empty: Option<Vec<String>> = match results {
        Some(r) if r.error.is_some() => Some(vec![
            "URLs unavailable".to_owned(),
            text::esc(r.error.as_deref().unwrap_or_default()),
        ]),
        None if s.results_loading(table.service) => Some(vec!["Loading URLs…".to_owned()]),
        None => Some(vec!["Loading URLs…".to_owned()]),
        Some(r) if r.urls.is_empty() => {
            let key = cx
                .labels
                .primary_full(&Action::Target(TargetCmd::RunAction), &chain)
                .unwrap_or_else(|| "r".to_owned());
            let mut lines = split_fit(
                &format!("No URLs yet · Run ▸ ffuf: common paths finds them · {key}"),
                width,
            );
            if let Some(n) = r.tally.as_ref().and_then(text::tally_text) {
                lines.push(n);
            }
            Some(lines)
        }
        Some(_) if table.rows().is_empty() => {
            let key = cx
                .labels
                .primary_full(
                    &Action::Target(TargetCmd::ServicesFilter(ServiceToggle::Clear)),
                    &chain,
                )
                .unwrap_or_else(|| "x".to_owned());
            Some(split_fit(
                &format!("No URL matches · {key} clears filters"),
                width,
            ))
        }
        Some(_) => None,
    };
    if let Some(lines) = empty {
        empty_state(
            &lines,
            Rect {
                y: header.y,
                height: body.height + 1,
                ..body
            },
            frame,
            theme,
        );
        return;
    }
    render_header(table, &cols, header, frame, hits, theme);
    let last = last_job(urls);
    for k in 0..body.height {
        let i = table.offset() + usize::from(k);
        let Some(row) = table.rows().get(i) else {
            break;
        };
        let r = Rect {
            y: body.y + k,
            height: 1,
            ..body
        };
        hits.push(
            r,
            HitTarget::Row {
                tool: index,
                pane,
                row: u64::try_from(i).unwrap_or(u64::MAX),
            },
        );
        let selected = table.selected() == Some(i);
        let line = row_line(table, row, urls, last, &cols, selected, width, theme);
        frame.render_widget(Paragraph::new(line), r);
    }
}

/// Rows the stacked URL detail takes in the wide form.
pub const DETAIL_ROWS: u16 = 12;
/// The wide form stacks the detail from this many rows.
const WIDE_MIN_ROWS: u16 = 24;

/// The selected URL's details in a box under the table (wide form).
fn render_stacked_detail(
    s: &Services,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut crate::tools::target::nodes::Placer<'_>,
    theme: &Theme,
) {
    let title = super::render::detail_title_urls(s);
    let block = pane_block(&title, false, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let content = padded(inner, theme);
    if content.height == 0 || content.width < 8 {
        return;
    }
    let mut out = Vec::new();
    detail_lines(s, &mut out);
    let width = usize::from(content.width);
    let lines: Vec<DLine> = out
        .into_iter()
        .flat_map(|l| super::render::hang_wrap(l, width))
        .collect();
    super::render::draw_lines(&lines, 0, content, frame, hits, theme);
}

/// `text` as one line if it fits `width`, else broken at its first ` · `.
fn split_fit(text: &str, width: usize) -> Vec<String> {
    if columns::cells(text) + 2 <= width {
        return vec![text.to_owned()];
    }
    match text.split_once(" · ") {
        Some((a, b)) => vec![a.to_owned(), b.to_owned()],
        None => vec![text.to_owned()],
    }
}

/// The filter bar: `/ filter…` (or the field) and the chips.
#[allow(clippy::too_many_arguments)]
fn render_bar(
    t: &Target,
    table: &UrlTable,
    bar: Rect,
    focused: bool,
    frame: &mut Frame,
    hits: &mut crate::tools::target::nodes::Placer<'_>,
    cx: &RenderCx,
    chain: &[crate::keymap::Context],
) {
    let _ = t;
    let theme = cx.theme;
    let filter = &table.filter;
    let clear = filter.is_active();
    let mut chips: Vec<UrlChip> = UrlChip::ALL.to_vec();
    let width = |v: &[UrlChip]| -> u16 {
        let w: usize = v.iter().map(|c| c.label().len() + 1).sum::<usize>()
            + if clear { "clear".len() + 1 } else { 0 };
        u16::try_from(w).unwrap_or(u16::MAX)
    };
    while !chips.is_empty() && width(&chips).saturating_add(MIN_TEXT) > bar.width {
        chips.pop();
    }
    let cw = width(&chips).min(bar.width);
    let mut x = bar.x + bar.width - cw;
    let mut place = |label: &str, style: Style, action: Action, x: &mut u16| {
        *x = x.saturating_add(1);
        let w = u16::try_from(label.len())
            .unwrap_or(0)
            .min((bar.x + bar.width).saturating_sub(*x));
        let r = Rect::new(*x, bar.y, w, 1);
        frame.render_widget(Paragraph::new(Span::styled(label.to_owned(), style)), r);
        hits.push(r, HitTarget::Button(Box::new(action)));
        *x = x.saturating_add(w);
    };
    for c in &chips {
        let style = if filter.is_on(*c) {
            Style::default()
                .fg(theme.key)
                .add_modifier(Modifier::BOLD | Modifier::REVERSED)
        } else {
            theme.muted()
        };
        place(
            c.label(),
            style,
            Action::Target(TargetCmd::UrlsChip(*c)),
            &mut x,
        );
    }
    if clear {
        place(
            "clear",
            Style::default().fg(theme.key).add_modifier(Modifier::BOLD),
            Action::Target(TargetCmd::ServicesFilter(ServiceToggle::Clear)),
            &mut x,
        );
    }
    let text_area = Rect {
        width: bar.width.saturating_sub(cw),
        ..bar
    };
    hits.push(text_area, HitTarget::Button(Box::new(Action::Search)));
    let line = match &table.field {
        Some(f) => {
            hits.text_field(text_area);
            let prefix = "Filter: ";
            let room = usize::from(text_area.width)
                .saturating_sub(prefix.len() + 1)
                .max(1);
            let chars: Vec<char> = f.text().chars().collect();
            let start = f.caret().saturating_sub(room);
            let shown: String = chars.iter().skip(start).take(room).collect();
            let before: String = chars
                .get(start..f.caret().min(chars.len()))
                .unwrap_or_default()
                .iter()
                .collect();
            if focused {
                let cx_ = prefix.len() + columns::cells(&text::esc(&before));
                let x = text_area.x + u16::try_from(cx_).unwrap_or(0);
                if x < text_area.x + text_area.width {
                    frame.set_cursor_position(Position::new(x, text_area.y));
                }
            }
            let mut spans = vec![
                Span::styled(prefix, theme.accented()),
                Span::styled(text::esc(&shown), Style::default().fg(theme.text)),
            ];
            if f.text().is_empty() {
                spans.push(Span::styled(
                    columns::fit(
                        FILTER_PLACEHOLDER,
                        text_area
                            .width
                            .saturating_sub(u16::try_from(prefix.len() + 1).unwrap_or(0)),
                    ),
                    theme.muted(),
                ));
            }
            Line::from(spans)
        }
        None if !filter.text.trim().is_empty() => Line::from(vec![
            Span::styled("Filter: ", theme.muted()),
            Span::styled(
                text::esc_fit(&filter.text, text_area.width.saturating_sub(8)),
                Style::default().fg(theme.text),
            ),
        ]),
        None => {
            let key = cx
                .labels
                .primary_compact(&Action::Search, chain)
                .unwrap_or_default();
            Line::from(vec![
                Span::styled(
                    key,
                    Style::default().fg(theme.key).add_modifier(Modifier::BOLD),
                ),
                Span::styled(" filter…", theme.muted()),
            ])
        }
    };
    frame.render_widget(Paragraph::new(line), text_area);
}

/// The column header; each label sorts by its column (the active one
/// bold, in the accent colour, with `▾`).
fn render_header(
    table: &UrlTable,
    cols: &[&Col],
    r: Rect,
    frame: &mut Frame,
    hits: &mut crate::tools::target::nodes::Placer<'_>,
    theme: &Theme,
) {
    let mut x = r.x + u16::try_from(LEAD).unwrap_or(0);
    let mut spans = vec![Span::raw(" ".repeat(LEAD))];
    let mut cell =
        |label: &str, w: usize, right: bool, sort: UrlSort, spans: &mut Vec<Span>, x: &mut u16| {
            let on = table.sort == sort;
            let text = if on {
                format!("{label}▾")
            } else {
                label.to_owned()
            };
            let shown = columns::pad(&text, u16::try_from(w).unwrap_or(0), right);
            let style = if on {
                theme.accented().add_modifier(Modifier::BOLD)
            } else {
                theme.muted()
            };
            let cw = u16::try_from(w).unwrap_or(0);
            let end = r.x + r.width;
            if *x < end {
                hits.push(
                    Rect::new(*x, r.y, cw.min(end - *x), 1),
                    HitTarget::Button(Box::new(Action::Target(TargetCmd::UrlsSortBy(sort)))),
                );
            }
            spans.push(Span::styled(shown, style));
            spans.push(Span::raw("  "));
            *x = x.saturating_add(cw + 2);
        };
    cell("St", STATUS_W, true, UrlSort::Status, &mut spans, &mut x);
    for c in cols {
        cell(c.head, c.width, true, c.sort, &mut spans, &mut x);
    }
    let path_w = usize::from(r.width).saturating_sub(usize::from(x - r.x));
    let label = if table.sort == UrlSort::Newest {
        "Path · newest▾"
    } else {
        "Path"
    };
    cell(
        label,
        // One more cell for the active sort's `▾`.
        path_w.min(columns::cells(label) + 1),
        false,
        UrlSort::Path,
        &mut spans,
        &mut x,
    );
    frame.render_widget(Paragraph::new(Line::from(spans)), r);
}

/// One row: a URL or a group.
#[allow(clippy::too_many_arguments)]
fn row_line(
    table: &UrlTable,
    row: &UrlRow,
    urls: &[DiscoveredUrl],
    last: Option<i64>,
    cols: &[&Col],
    selected: bool,
    width: usize,
    theme: &Theme,
) -> Line<'static> {
    let base = if selected {
        theme.selected()
    } else {
        Style::default().fg(theme.text)
    };
    let tint = |st: Style| {
        let c = st.fg.unwrap_or(theme.text);
        let t = theme.tint(base, c, selected);
        if st.add_modifier.contains(Modifier::BOLD) {
            t.add_modifier(Modifier::BOLD)
        } else {
            t
        }
    };
    let muted = tint(theme.muted());
    let mut spans: Vec<Span<'static>> = Vec::with_capacity(16);
    spans.push(Span::styled(
        if selected { "▸" } else { " " },
        tint(theme.accented()).add_modifier(Modifier::BOLD),
    ));
    let mut room = width.saturating_sub(1);
    match row {
        UrlRow::Url { index, nested } => {
            let Some(u) = urls.get(*index) else {
                return Line::from(spans);
            };
            let marked = table.marked.contains(&u.id);
            spans.push(Span::styled(
                if marked { MARK } else { " " },
                tint(theme.accented()),
            ));
            spans.push(Span::styled(
                if is_new(u, last) { NEW } else { " " },
                tint(theme.accented()),
            ));
            room = room.saturating_sub(2);
            let status = u.status.map_or_else(String::new, |c| c.to_string());
            push(
                &mut spans,
                &mut room,
                &columns::pad(&status, u16::try_from(STATUS_W).unwrap_or(3), true),
                tint(status_style(u.status, theme)),
            );
            for c in cols {
                push(&mut spans, &mut room, "  ", base);
                let v = match c.sort {
                    UrlSort::Size => u.length.map(grouped),
                    UrlSort::Words => u.words.map(grouped),
                    UrlSort::Lines => u.lines.map(grouped),
                    _ => u.content_type.as_deref().map(short_type),
                }
                .unwrap_or_else(|| "–".to_owned());
                let w = u16::try_from(c.width).unwrap_or(0);
                let right = c.sort != UrlSort::Type;
                push(&mut spans, &mut room, &columns::pad(&v, w, right), muted);
            }
            push(&mut spans, &mut room, "  ", base);
            if *nested {
                push(&mut spans, &mut room, "  ", base);
            }
            push(&mut spans, &mut room, &text::esc(&shown_path(u)), base);
            if let Some(r) = &u.redirect {
                push(&mut spans, &mut room, "  → ", muted);
                push(&mut spans, &mut room, &text::esc(r), muted);
            }
        }
        UrlRow::Group { key, members, open } => {
            let all = members
                .iter()
                .all(|i| urls.get(*i).is_some_and(|u| table.marked.contains(&u.id)));
            spans.push(Span::styled(
                if all { MARK } else { " " },
                tint(theme.accented()),
            ));
            let any_new = members
                .iter()
                .any(|i| urls.get(*i).is_some_and(|u| is_new(u, last)));
            spans.push(Span::styled(
                if any_new { NEW } else { " " },
                tint(theme.accented()),
            ));
            room = room.saturating_sub(2);
            // Lined up with the URL rows (UX §15.24 #5): the status and
            // size in their columns, the other columns when every member
            // agrees, then the count and the first paths under Path.
            let status = key.0.map_or_else(String::new, |c| c.to_string());
            push(
                &mut spans,
                &mut room,
                &columns::pad(&status, u16::try_from(STATUS_W).unwrap_or(3), true),
                tint(status_style(key.0, theme)),
            );
            let members_of: Vec<&DiscoveredUrl> =
                members.iter().filter_map(|i| urls.get(*i)).collect();
            let common = |f: &dyn Fn(&DiscoveredUrl) -> Option<String>| -> String {
                let first = members_of.first().and_then(|u| f(u));
                if members_of.iter().all(|u| f(u) == first) {
                    first.unwrap_or_else(|| "–".to_owned())
                } else {
                    "–".to_owned()
                }
            };
            for c in cols {
                push(&mut spans, &mut room, "  ", base);
                let v = match c.sort {
                    UrlSort::Size => key.1.map_or_else(|| "–".to_owned(), grouped),
                    UrlSort::Words => common(&|u| u.words.map(grouped)),
                    UrlSort::Lines => common(&|u| u.lines.map(grouped)),
                    _ => common(&|u| u.content_type.as_deref().map(short_type)),
                };
                let w = u16::try_from(c.width).unwrap_or(0);
                let right = c.sort != UrlSort::Type;
                let style = if c.sort == UrlSort::Size { base } else { muted };
                push(&mut spans, &mut room, &columns::pad(&v, w, right), style);
            }
            push(&mut spans, &mut room, "  ", base);
            push(
                &mut spans,
                &mut room,
                if *open { "▼ " } else { "▶ " },
                muted,
            );
            push(
                &mut spans,
                &mut room,
                &format!(
                    "{} URLs",
                    grouped(u64::try_from(members.len()).unwrap_or(0))
                ),
                base.add_modifier(Modifier::BOLD),
            );
            if !open {
                let paths: Vec<String> = members_of
                    .iter()
                    .take(4)
                    .map(|u| text::esc(&shown_path(u)))
                    .collect();
                push(
                    &mut spans,
                    &mut room,
                    &format!("  {}", paths.join(" ")),
                    muted,
                );
            }
        }
    }
    let used: usize = spans.iter().map(Span::width).sum();
    spans.push(Span::styled(" ".repeat(width.saturating_sub(used)), base));
    Line::from(spans)
}

/// The detail pane while the table has the tree's place: the selected
/// URL (or group) in full, with its buttons.
pub fn detail_lines(s: &Services, out: &mut Vec<DLine>) {
    let Some(table) = &s.urls else { return };
    let urls = s.table_urls();
    match table.selected_row() {
        Some(UrlRow::Url { index, .. }) => {
            if let Some(u) = urls.get(*index) {
                url_lines(table, u, last_job(urls), out);
            }
        }
        Some(UrlRow::Group { key, members, .. }) => {
            let status = key
                .0
                .map_or_else(|| "no status".to_owned(), |s| s.to_string());
            let size = key
                .1
                .map_or_else(|| "no size".to_owned(), |n| format!("{} B", grouped(n)));
            out.push(field(
                "Group",
                vec![(
                    format!("{} URLs · {status} · {size}", members.len()),
                    Role::Text,
                )],
            ));
            let mut l = DLine::one(
                "  One status and one size: likely one error page (soft 404)",
                Role::Muted,
            );
            l.hang = Some(2);
            out.push(l);
            let mut l = DLine::one("  Enter lists them · g ungroups", Role::Muted);
            l.hang = Some(2);
            out.push(l);
        }
        None => out.push(DLine::one("Select a URL", Role::Muted)),
    }
    if !table.marked.is_empty() {
        out.push(DLine::blank());
        // QA-213: name the menu item that exists for marked rows
        // (`Replay N marked…`), not `Replay selected…` (shown only with
        // nothing marked).
        let n = table.marked.len();
        out.push(field(
            "Marked",
            vec![
                (format!("{n} URLs"), Role::Accent),
                (format!(" · Replay {n} marked… in the menu"), Role::Muted),
            ],
        ));
    }
}

/// The fields of one URL.
fn url_lines(table: &UrlTable, u: &DiscoveredUrl, last: Option<i64>, out: &mut Vec<DLine>) {
    out.push(field("URL", vec![(text::esc(&u.url), Role::Text)]));
    let status_role = match u.status {
        Some(200..=299) => Role::Ok,
        Some(401 | 403) | Some(500..=599) => Role::Warn,
        Some(400..=499) | None => Role::Muted,
        Some(_) => Role::Text,
    };
    out.push(field(
        "Status",
        vec![(
            u.status
                .map_or_else(|| "none".to_owned(), |c| c.to_string()),
            status_role,
        )],
    ));
    let num = |v: Option<u64>, unit: &str| {
        v.map_or_else(|| "–".to_owned(), |n| format!("{}{unit}", grouped(n)))
    };
    out.push(field(
        "Body",
        vec![(
            format!(
                "{} · {} words · {} lines",
                num(u.length, " bytes"),
                num(u.words, ""),
                num(u.lines, "")
            ),
            Role::Text,
        )],
    ));
    if let Some(ct) = &u.content_type {
        out.push(field("Type", vec![(text::esc(ct), Role::Text)]));
    }
    if let Some(r) = &u.redirect {
        out.push(field(
            "Redirect",
            vec![(format!("→ {}", text::esc(r)), Role::Text)],
        ));
    }
    // L8: a URL an ffuf import filed names the import.
    let job = match (u.job_id, u.import_id) {
        (Some(j), _) => format!("job #{} · ", j.0),
        (None, Some(i)) => format!("import #{} · ", i.0),
        (None, None) => String::new(),
    };
    out.push(field(
        "Found",
        vec![(
            format!(
                "{job}{} → {}",
                text::stamp(u.first_seen),
                text::stamp(u.last_seen)
            ),
            Role::Text,
        )],
    ));
    if is_new(u, last) {
        out.push(field(
            "",
            vec![(format!("{NEW} new in the last run"), Role::Accent)],
        ));
    }
    if table.marked.contains(&u.id) {
        out.push(field("", vec![(format!("{MARK} marked"), Role::Accent)]));
    }
    out.push(DLine::blank());
    for (label, action) in [
        (SEND_BUTTON, Action::SendToRecast),
        (MAP_BUTTON, Action::Target(TargetCmd::UrlsShowInSiteMap)),
    ] {
        let mut line = DLine::one("  ", Role::Text);
        line.spans.push((label.to_owned(), Role::Button));
        line.button = Some(action);
        out.push(line);
    }
}

/// The detail's Send to Recast button.
pub const SEND_BUTTON: &str = "[ Send to Recast ]";
/// The detail's Show in Site map button.
pub const MAP_BUTTON: &str = "[ Show in Site map ]";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers() {
        assert_eq!(grouped(1234), "1 234");
        assert_eq!(grouped(10_000), "10 000");
        assert_eq!(grouped(12), "12");
        assert_eq!(short_type("application/json; charset=utf-8"), "json");
        assert_eq!(short_type("application/vnd.api+json"), "json");
        assert_eq!(short_type("TEXT/HTML"), "html");
        assert!(!short_type("x\u{1b}[2J").contains('\u{1b}'));
        assert_eq!(columns_for(200).len(), 4);
        assert_eq!(columns_for(40).len(), 1);
        assert_eq!(columns_for(20).len(), 0);
    }
}
