//! Rendering for the Extensions tab (I2). Pure: it records hit regions and
//! performs no I/O (rule 4).

use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::Frame;

use crate::engine::plugins::PluginRow;
use crate::hit::{HitMap, HitTarget};
use crate::theme::Theme;
use crate::tools::tab::TabId;
use crate::tools::{fill_marked, note_pane_gutters, pane_block, RenderCx, ToolView};
use crate::ui::escape::escaped_text;

use super::{Extensions, DETAIL, LIST};

/// Draws the two panes and records their hit regions.
pub(super) fn render(
    ext: &Extensions,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let rects = ext.panes().rects_in(area, cx.theme.shell);
    let focus = ext.panes().focus();
    for (i, rect) in rects.iter().enumerate() {
        hits.push(
            *rect,
            HitTarget::Pane {
                tool: index,
                pane: i,
            },
        );
    }
    // Gutters above the plain pane border, below any control a pane draws on
    // it (see the Oracle note).
    note_pane_gutters(hits, index, ext.panes(), area, cx.theme.shell);
    if let Some(rect) = rects.first() {
        render_list(
            ext,
            index,
            *rect,
            cx.show_focus && focus == LIST,
            frame,
            hits,
            cx,
        );
    }
    if let Some(rect) = rects.get(1) {
        render_detail(
            ext,
            index,
            *rect,
            cx.show_focus && focus == DETAIL,
            frame,
            hits,
            cx,
        );
    }
    crate::shell::draw_separators(frame.buffer_mut(), &rects, cx.theme);
}

/// The colour a plugin state is drawn in.
fn state_style(state: &str, theme: &Theme) -> Style {
    match state {
        "ENABLED" => Style::default().fg(theme.ok).add_modifier(Modifier::BOLD),
        "FAULTED" => Style::default()
            .fg(theme.danger)
            .add_modifier(Modifier::BOLD),
        // Its `register` has not returned yet (TV5).
        "LOADING" => Style::default().fg(theme.warn),
        _ => theme.muted(),
    }
}

fn render_list(
    ext: &Extensions,
    index: TabId,
    rect: Rect,
    focused: bool,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let count = ext.plugins().len();
    let title = if count == 0 {
        "Extensions".to_owned()
    } else {
        format!("Extensions ({count})")
    };
    let block = pane_block(&title, focused, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);

    if ext.plugins().is_empty() {
        teach(ext, LIST, inner, frame, cx);
        return;
    }

    let rows = usize::from(inner.height);
    // Keep the selection visible by scrolling the window to it.
    let selected = ext.selected_index();
    let top = if selected >= rows {
        selected + 1 - rows
    } else {
        0
    };
    for (line, plugin) in ext.plugins().iter().enumerate().skip(top).take(rows) {
        let y = inner.y + u16::try_from(line - top).unwrap_or(0);
        let line_rect = Rect {
            x: inner.x,
            y,
            width: inner.width,
            height: 1,
        };
        let is_sel = line == selected;
        let base = if is_sel {
            theme.selected()
        } else {
            theme.base()
        };
        let spans = row_spans(plugin, is_sel, theme);
        frame.render_widget(Paragraph::new(Line::from(spans)).style(base), line_rect);
        hits.push(
            line_rect,
            HitTarget::Row {
                tool: index,
                pane: LIST,
                row: u64::try_from(line).unwrap_or(u64::MAX),
            },
        );
    }
}

/// The spans of one plugin row: `▸ ● FAULTED  name` — the state first so it is
/// never truncated; the name fills the rest (source is in the detail pane).
fn row_spans(plugin: &PluginRow, selected: bool, theme: &Theme) -> Vec<Span<'static>> {
    let base = if selected {
        theme.selected()
    } else {
        theme.base()
    };
    let st = if selected {
        base.add_modifier(Modifier::BOLD)
    } else {
        state_style(plugin.state, theme)
    };
    let dot = match plugin.state {
        "ENABLED" => "●",
        "FAULTED" => "✖",
        // New with TV5, so it has a plain form (`[ui] glyphs = "plain"`);
        // the state word beside it carries the meaning.
        "LOADING" if theme.glyphs == crate::shell::glyphs::Glyphs::Plain => "~",
        "LOADING" => "◌",
        _ => "○",
    };
    let marker = if selected { "▸ " } else { "  " };
    vec![
        Span::styled(marker.to_owned(), base),
        Span::styled(format!("{dot} "), st),
        Span::styled(format!("{:<8} ", plugin.state), st),
        Span::styled(truncate(&escaped_text(&plugin.name), 22), base),
    ]
}

#[allow(clippy::too_many_arguments)]
fn render_detail(
    ext: &Extensions,
    index: TabId,
    rect: Rect,
    focused: bool,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let block = pane_block("Details", focused, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);

    let Some(plugin) = ext.selected_row() else {
        // P0.3: a hook's flags land here with no plugin loaded too.
        if ext.activity().is_empty() && ext.flags_dropped() == 0 {
            teach(ext, DETAIL, inner, frame, cx);
        } else {
            let mut lines = Vec::new();
            activity_lines(ext, &mut lines, cx);
            let skip = usize::from(ext.detail_offset());
            let shown: Vec<Line> = lines.into_iter().skip(skip).collect();
            frame.render_widget(Paragraph::new(shown).wrap(Wrap { trim: false }), inner);
        }
        return;
    };

    let mut lines: Vec<Line> = Vec::new();
    let label = |k: &str| Span::styled(format!("{k:<9}"), theme.muted());
    // Plugin metadata and faults are the plugin's text: through the
    // escape model (QA-2532).
    lines.push(Line::from(vec![Span::styled(
        escaped_text(&plugin.name),
        theme.accented(),
    )]));
    lines.push(Line::from(vec![
        label("id"),
        Span::styled(escaped_text(&plugin.id), theme.base()),
    ]));
    lines.push(Line::from(vec![
        label("version"),
        Span::styled(escaped_text(&plugin.version), theme.base()),
        Span::styled("  ", theme.base()),
        label("api"),
        Span::styled(escaped_text(&plugin.api_version), theme.base()),
    ]));
    lines.push(Line::from(vec![
        label("source"),
        Span::styled(plugin.source.to_owned(), theme.base()),
        Span::styled("  ", theme.base()),
        label("state"),
        Span::styled(plugin.state.to_owned(), state_style(plugin.state, theme)),
    ]));
    let surfaces = if plugin.surfaces.is_empty() {
        "none".to_owned()
    } else {
        plugin.surfaces.join(", ")
    };
    lines.push(Line::from(vec![
        label("surfaces"),
        Span::styled(surfaces, theme.base()),
    ]));
    // TV5: where the views block starts, for its rows' hit regions.
    let views_at = lines.len();
    views_lines(ext, plugin, &mut lines, cx);
    let view_rows = ext.views_of(&plugin.id).count();
    keys_lines(ext, plugin, inner.width, &mut lines, cx);
    operations_lines(plugin, inner.width, &mut lines, cx);
    if !plugin.description.is_empty() {
        lines.push(Line::default());
        lines.push(Line::styled(
            escaped_text(&plugin.description),
            theme.muted(),
        ));
    }
    if let Some(fault) = &plugin.fault {
        lines.push(Line::default());
        lines.push(Line::from(vec![
            Span::styled("fault: ", Style::default().fg(theme.danger)),
            Span::styled(escaped_text(fault), Style::default().fg(theme.danger)),
        ]));
    }

    // Activity log (newest last).
    if !ext.activity().is_empty() || ext.flags_dropped() > 0 {
        lines.push(Line::default());
        activity_lines(ext, &mut lines, cx);
    }

    let skip = usize::from(ext.detail_offset());
    // TV5: a view's row is a hit target (a press goes to its tab). The
    // pane wraps its lines, so a row's place on screen is only known
    // while no line above it (or itself) wraps: then it is recorded;
    // else Enter is the way.
    let fits = lines
        .iter()
        .skip(skip)
        .take((views_at + view_rows).saturating_sub(skip))
        .all(|l| l.width() <= usize::from(inner.width));
    if fits {
        for n in 0..view_rows {
            let Some(row) = (views_at + n).checked_sub(skip) else {
                continue;
            };
            let Ok(dy) = u16::try_from(row) else {
                continue;
            };
            if dy >= inner.height {
                break;
            }
            hits.push(
                Rect::new(inner.x, inner.y.saturating_add(dy), inner.width, 1),
                HitTarget::Row {
                    tool: index,
                    pane: DETAIL,
                    row: u64::try_from(n).unwrap_or(u64::MAX),
                },
            );
        }
    }
    let shown: Vec<Line> = lines.into_iter().skip(skip).collect();
    frame.render_widget(
        Paragraph::new(shown)
            .wrap(Wrap { trim: false })
            .alignment(Alignment::Left),
        inner,
    );
}

/// The `views` block (TV3, `docs/ux/plugin-views.md` section 8): one row
/// per view the plugin registered (its id, its title, its panes, where it
/// shows), then the views that were refused, with why. All of it is the
/// plugin's text: ids are checked in core, titles are cleaned here.
fn views_lines(
    ext: &Extensions,
    plugin: &PluginRow,
    lines: &mut Vec<Line<'static>>,
    cx: &RenderCx,
) {
    use crate::tools::plugin_tab::{display_title, marker};
    let theme = cx.theme;
    let mut first = true;
    let lead = |first: &mut bool| {
        let text = if *first { "views" } else { "" };
        *first = false;
        Span::styled(format!("{text:<9}"), theme.muted())
    };
    for view in ext.views_of(&plugin.id) {
        let panes = match view.spec.panes.len() {
            1 => "1 pane ".to_owned(),
            n => format!("{n} panes"),
        };
        // A view is a place; one that asks for a lens that exists is
        // also listed in that lens's view switcher (TV5). A name no lens
        // has is said, and the view stays a place.
        let place = match (&view.fault, &view.spec.lens_hint) {
            (Some(_), _) => "error pane".to_owned(),
            (None, None) => "place".to_owned(),
            (None, Some(hint)) => match crate::tools::plugin_tab::hinted_lens(&view.spec) {
                Some(l) => format!("in {}", l.title()),
                None => format!("place · lens \"{}\" unknown", hint.as_str()),
            },
        };
        lines.push(Line::from(vec![
            lead(&mut first),
            Span::styled(format!("{} ", marker(theme)), theme.muted()),
            Span::styled(format!("{:<10} ", truncate(&view.view, 10)), theme.base()),
            Span::styled(
                format!("{:<14} ", truncate(&display_title(&view.spec), 14)),
                theme.base(),
            ),
            Span::styled(format!("{panes} · {place}"), theme.muted()),
        ]));
    }
    for refused in ext.refused_of(&plugin.id) {
        lines.push(Line::from(vec![
            lead(&mut first),
            Span::styled("✗ ", Style::default().fg(theme.danger)),
            Span::styled(
                format!(
                    "{:<10} ",
                    truncate(&crate::ui::escape::escaped_text(&refused.view), 10)
                ),
                theme.base(),
            ),
            Span::styled(
                format!(
                    "refused · {}",
                    crate::ui::escape::escaped_text(&refused.reason)
                ),
                theme.muted(),
            ),
        ]));
    }
}

/// The `ops` block (TX-T10): the transmutation operations the plugin
/// registered, by id (what a recipe names), then the ones refused, with
/// why. Ids are checked in core; the refused text is the plugin's, escaped.
fn operations_lines(plugin: &PluginRow, cols: u16, lines: &mut Vec<Line<'static>>, cx: &RenderCx) {
    let theme = cx.theme;
    let mut first = true;
    let lead = |first: &mut bool| {
        let text = if *first { "ops" } else { "" };
        *first = false;
        Span::styled(format!("{text:<9}"), theme.muted())
    };
    for id in &plugin.operations {
        lines.push(Line::from(vec![
            lead(&mut first),
            Span::styled(
                format!("{} ", crate::tools::plugin_tab::marker(theme)),
                theme.muted(),
            ),
            Span::styled(escaped_text(id), theme.base()),
        ]));
    }
    // A reason that does not fit goes on below with a hanging indent under
    // the mark, wrapped at words (UX TX-T10 U5).
    const INDENT: usize = 11;
    for (op, why) in &plugin.refused_operations {
        let op = format!("{} ", truncate(&escaped_text(op), 24));
        let head = 9 + 2 + op.chars().count();
        let text = format!("refused · {}", escaped_text(why));
        let first_room = usize::from(cols).saturating_sub(head).max(8);
        let rest_room = usize::from(cols).saturating_sub(INDENT).max(8);
        let mut parts = wrap_hanging(&text, first_room, rest_room).into_iter();
        lines.push(Line::from(vec![
            lead(&mut first),
            Span::styled("✗ ", Style::default().fg(theme.danger)),
            Span::styled(op, theme.base()),
            Span::styled(parts.next().unwrap_or_default(), theme.muted()),
        ]));
        for part in parts {
            lines.push(Line::from(vec![
                Span::raw(" ".repeat(INDENT)),
                Span::styled(part, theme.muted()),
            ]));
        }
    }
}

/// `text` cut at spaces into a first line of at most `first` characters
/// and further lines of at most `rest` (a word longer than a line is cut).
fn wrap_hanging(text: &str, first: usize, rest: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut line = String::new();
    for word in text.split(' ') {
        let room = if out.is_empty() { first } else { rest };
        let need = line.chars().count() + usize::from(!line.is_empty()) + word.chars().count();
        if !line.is_empty() && need > room {
            out.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
        let room = if out.is_empty() { first } else { rest };
        while line.chars().count() > room {
            let cut: String = line.chars().take(room).collect();
            let tail: String = line.chars().skip(room).collect();
            out.push(cut);
            line = tail;
        }
    }
    if !line.is_empty() || out.is_empty() {
        out.push(line);
    }
    out
}

/// The `keys` block (TV4, `docs/ux/plugin-views.md` section 8): for each
/// view of the plugin, the live keys of its actions (`suggested` by the
/// plugin or `yours`), then every key that was asked for and is not bound
/// with what has it (`✗ g → Label  taken · used by Go to top`), then the
/// user's bindings that name nothing the view has (`? …  unresolved`).
/// Read from the live keymap, so a rebind shows on the next frame. Labels
/// are the plugin's, cleaned; everything else is hexe's.
///
/// A reason that does not fit beside its key (`taken · used by <title>`
/// in a narrow pane) moves to the lines below, wrapped at words, so what
/// has the key is always readable in full.
fn keys_lines(
    ext: &Extensions,
    plugin: &PluginRow,
    cols: u16,
    lines: &mut Vec<Line<'static>>,
    cx: &RenderCx,
) {
    use crate::keymap::plugin::{KeyOrigin, LostWhy};
    let theme = cx.theme;
    let labels = &cx.labels;
    let mut first = true;
    let lead = |first: &mut bool| {
        let text = if *first { "keys" } else { "" };
        *first = false;
        Span::styled(format!("{text:<9}"), theme.muted())
    };
    // The origin of a live key (`suggested`, `yours`) is cut to the pane.
    let tail = |head: &str, text: &str| {
        let room = usize::from(cols).saturating_sub(9 + head.chars().count());
        truncate(text, room.max(1))
    };
    // A row of a key that is not live: its mark and head, then the
    // reason beside them when it fits, else on its own lines below.
    let explained = |lead: Span<'static>,
                     mark: Span<'static>,
                     head: String,
                     why: &str,
                     lines: &mut Vec<Line<'static>>| {
        let used = KEYS_LABEL + mark.content.chars().count() + head.chars().count();
        if used + why.chars().count() <= usize::from(cols) {
            lines.push(Line::from(vec![
                lead,
                mark,
                Span::styled(head, theme.muted()),
                Span::styled(why.to_owned(), theme.muted()),
            ]));
            return;
        }
        lines.push(Line::from(vec![
            lead,
            mark,
            Span::styled(head.trim_end().to_owned(), theme.muted()),
        ]));
        let indent = KEYS_LABEL + 2;
        let room = usize::from(cols).saturating_sub(indent).max(8);
        for part in wrap_words(why, room) {
            lines.push(Line::from(vec![
                Span::raw(" ".repeat(indent)),
                Span::styled(part, theme.muted()),
            ]));
        }
    };
    for view in ext.views_of(&plugin.id) {
        let Some(keys) = labels.keymap.plugin_keys_named(&view.key) else {
            continue;
        };
        let name = |action: &str| truncate(&ext.action_label(&plugin.id, &view.view, action), 16);
        let unresolved = keys.unresolved();
        for b in &keys.bound {
            if b.chords.is_empty() || unresolved.contains(&b.action.as_str()) {
                continue;
            }
            let shown: Vec<String> = b.chords.iter().map(|c| labels.full(c)).collect();
            let key = format!("{} ", shown.join(" "));
            let what = format!("→ {:<16} ", name(&b.action));
            let origin = match b.origin {
                KeyOrigin::Suggested => "suggested",
                KeyOrigin::User => "yours",
            };
            let origin = tail(&format!("{key}{what}"), origin);
            lines.push(Line::from(vec![
                lead(&mut first),
                Span::styled(key, theme.key_label()),
                Span::styled(what, theme.base()),
                Span::styled(origin, theme.muted()),
            ]));
        }
        for lost in &keys.lost {
            let key = lost.chord.map_or_else(
                || truncate(&crate::ui::escape::escaped_text(&lost.key), 16),
                |c| labels.full(&c),
            );
            let why = match &lost.why {
                LostWhy::UsedBy { title, .. } => format!("taken · used by {title}"),
                LostWhy::UsedByAction(other) => format!("taken · used by {}", name(other)),
                LostWhy::BadChord => "not a key".to_owned(),
            };
            let what = format!("{key} → {:<16} ", name(&lost.action));
            explained(
                lead(&mut first),
                Span::styled("✗ ", Style::default().fg(theme.danger)),
                what,
                &why,
                lines,
            );
        }
        for id in unresolved {
            let chords = keys.chords(id);
            let shown: Vec<String> = chords.iter().map(|c| labels.full(c)).collect();
            let what = if id.contains('.') {
                "unresolved · no such action of hexe"
            } else {
                "unresolved · the view has no such action"
            };
            let head = format!(
                "{}{:<16} ",
                if shown.is_empty() {
                    String::new()
                } else {
                    format!("{} → ", shown.join(" "))
                },
                truncate(&crate::ui::escape::escaped_text(id), 16)
            );
            explained(
                lead(&mut first),
                Span::styled("? ", Style::default().fg(theme.warn)),
                head,
                what,
                lines,
            );
        }
    }
}

/// Cells of the detail pane's label column (`keys     `).
const KEYS_LABEL: usize = 9;

/// `text` in lines of at most `room` characters, broken at spaces (a word
/// longer than a line is cut with `…`).
fn wrap_words(text: &str, room: usize) -> Vec<String> {
    let room = room.max(1);
    let mut out: Vec<String> = Vec::new();
    let mut line = String::new();
    for word in text.split(' ').filter(|w| !w.is_empty()) {
        let word = truncate(word, room);
        let len = line.chars().count();
        if len > 0 && len + 1 + word.chars().count() > room {
            out.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(&word);
    }
    if !line.is_empty() {
        out.push(line);
    }
    out
}

/// The activity log's heading (with `N flags not shown` when hook flags
/// never reached it, QA-2446) and its last ten entries, newest last.
fn activity_lines(ext: &Extensions, lines: &mut Vec<Line<'static>>, cx: &RenderCx) {
    let theme = cx.theme;
    let mut heading = vec![Span::styled("Activity", theme.accented())];
    if ext.flags_dropped() > 0 {
        heading.push(Span::styled(
            format!(
                " · {}",
                crate::app::hooks_app::flags_not_shown(ext.flags_dropped())
            ),
            theme.muted(),
        ));
    }
    lines.push(Line::from(heading));
    for entry in ext
        .activity()
        .iter()
        .rev()
        .take(10)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        lines.push(Line::from(vec![
            Span::styled(format!("{:<7} ", entry.source), theme.muted()),
            Span::styled(entry.summary.clone(), theme.base()),
        ]));
    }
}

/// The empty-state teaching text for a pane, centred.
fn teach(ext: &Extensions, pane: usize, area: Rect, frame: &mut Frame, cx: &RenderCx) {
    let theme = cx.theme;
    let chain = ext.pane_chain(pane);
    let lines: Vec<Line> = ext
        .panes()
        .specs()
        .get(pane)
        .map(|s| s.empty)
        .unwrap_or_default()
        .iter()
        .enumerate()
        .map(|(n, l)| {
            let filled = fill_marked(l, &chain, &cx.labels, &cx.values);
            let style = if n == 0 {
                Style::default().fg(theme.text).add_modifier(Modifier::BOLD)
            } else {
                theme.muted()
            };
            filled.line(style, theme)
        })
        .collect();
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

/// `s` cut to `max` chars with `…` when longer.
fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_owned()
    } else {
        let cut: String = s.chars().take(max.saturating_sub(1)).collect();
        format!("{cut}…")
    }
}
