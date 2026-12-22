//! Rendering for the Extensions tab (I2). Pure: it records hit regions and
//! performs no I/O (rule 4).

use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::Frame;

use super::tree::Ids;
use crate::engine::plugins::PluginRow;
use crate::hit::{HitMap, HitTarget};
use crate::theme::Theme;
use crate::tools::lens_tree::Placer;
use crate::tools::tab::TabId;
use crate::tools::{fill_marked, note_pane_gutters, pane_block, RenderCx, ToolView};
use crate::ui::escape::escaped_text;
use crate::ui::kit::form;

use super::{Extensions, DETAIL, LIST};

/// Layout-note slot of the detail pane's drawn scroll offset (its `y`),
/// read back by [`Extensions`]'s `on_layout` (PC3 review U1).
pub(super) const SCROLL_NOTE: usize = 0;
/// Layout-note slot of the list's room in rows (its `height`), the
/// dispatcher tree's window over the list (ST5).
pub(super) const ROWS_NOTE: usize = 1;

/// Draws the two panes and records their hit regions.
pub(super) fn render(
    ext: &Extensions,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let rects = ext.panes().rects_in(area, cx.theme.shell.geometry());
    let focus = ext.panes().focus();
    // ST5: the frame's tree (the list's rows as drawn, the Details
    // pane's buttons as the last frame laid them out); every pane, row
    // and button below is placed as its node.
    let rows = rects.first().map_or(1, |r| list_rows(ext, *r, cx));
    hits.note(
        index,
        ROWS_NOTE,
        crate::hit::LayoutNote::Area(Rect::new(0, 0, 0, u16::try_from(rows).unwrap_or(u16::MAX))),
    );
    let built = super::tree::build(ext, cx.show_focus, rows, &ext.controls);
    let nodes = super::tree::Nodes::new(built.spec, built.resolve);
    let hits = &mut Placer {
        map: hits,
        nodes: &nodes,
    };
    for (i, rect) in rects.iter().enumerate() {
        hits.node(
            *rect,
            Ids::pane(i),
            HitTarget::Pane {
                tool: index,
                pane: i,
            },
        );
    }
    // Gutters above the plain pane border, below any control a pane draws on
    // it (see the Oracle note).
    note_pane_gutters(hits, index, ext.panes(), area);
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

/// The list rows the pane at `rect` has room for (under a `grants.toml
/// unreadable` line when there is one): the tree's window.
pub(super) fn list_rows(ext: &Extensions, rect: Rect, cx: &RenderCx) -> usize {
    let inner = pane_block("", false, cx.theme).inner(rect);
    let grants = ext
        .plugins()
        .iter()
        .any(|r| r.pkg.as_deref().is_some_and(|p| p.grants_unreadable))
        && inner.height > 1;
    usize::from(inner.height.saturating_sub(u16::from(grants)))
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
        // PC6 §13.3: a folder that cannot be loaded.
        "INVALID" => Style::default().fg(theme.danger),
        _ => theme.muted(),
    }
}

fn render_list(
    ext: &Extensions,
    index: TabId,
    rect: Rect,
    focused: bool,
    frame: &mut Frame,
    hits: &mut Placer<'_>,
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

    // PC6 §13.7: an unreadable grants file is said first (fail closed).
    let mut inner = inner;
    if ext
        .plugins()
        .iter()
        .any(|r| r.pkg.as_deref().is_some_and(|p| p.grants_unreadable))
        && inner.height > 1
    {
        frame.render_widget(
            Paragraph::new(Line::styled(
                crate::ui::ellipsize("grants.toml unreadable · nothing granted", inner.width),
                Style::default().fg(theme.danger),
            )),
            Rect { height: 1, ..inner },
        );
        inner.y += 1;
        inner.height -= 1;
    }
    let rows = usize::from(inner.height);
    // Keep the selection visible by scrolling the window to it.
    let selected = ext.selected_index();
    let top = crate::ui::kit::scrollbar::follow_top(selected, rows);
    // A3: the rows end one cell before the bar while the list scrolls.
    let bar = crate::ui::kit::scrollbar::needed(ext.plugins().len() as u64, rows as u64);
    let row_w = inner.width.saturating_sub(u16::from(bar));
    for (line, plugin) in ext.plugins().iter().enumerate().skip(top).take(rows) {
        let y = inner.y + u16::try_from(line - top).unwrap_or(0);
        let line_rect = Rect {
            x: inner.x,
            y,
            width: row_w,
            height: 1,
        };
        let is_sel = line == selected;
        let base = if is_sel {
            theme.selected()
        } else {
            theme.base()
        };
        let mut spans = row_spans(plugin, is_sel, theme);
        // PC6 §13.2: one tag, right-aligned in `warn`, hidden first when
        // the row is narrow.
        if let Some(tag) = super::access::tag(plugin) {
            let used = spans
                .iter()
                .map(|s| crate::ui::width(&s.content))
                .fold(0u16, u16::saturating_add);
            let tw = crate::ui::width(tag);
            if used + tw + 2 <= row_w {
                let gap = row_w - used - tw - 1;
                spans.push(Span::styled(" ".repeat(usize::from(gap)), base));
                let style = if is_sel {
                    base.add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(theme.warn)
                };
                spans.push(Span::styled(tag, style));
            }
        }
        frame.render_widget(Paragraph::new(Line::from(spans)).style(base), line_rect);
        hits.node(
            line_rect,
            Ids::row(&plugin.id),
            HitTarget::Row {
                tool: index,
                pane: LIST,
                row: u64::try_from(line).unwrap_or(u64::MAX),
            },
        );
    }
    // A3: the list's scroll bar, over its last column; it moves the
    // selection, as the view follows it (`scroll_pane`).
    crate::ui::kit::scrollbar::pane_left(
        inner,
        (index, LIST),
        ext.plugins().len() as u64,
        top as u64,
        frame.buffer_mut(),
        hits,
        cx.theme,
    );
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
        "INVALID" if theme.glyphs == crate::shell::glyphs::Glyphs::Plain => "x",
        "INVALID" => "✗",
        _ => "○",
    };
    let marker = if selected { "▸ " } else { "  " };
    vec![
        Span::styled(marker.to_owned(), base),
        Span::styled(format!("{dot} "), st),
        Span::styled(format!("{:<8} ", plugin.state), st),
        Span::styled(shown_name(plugin, 22), base),
    ]
}

/// A plugin's name as Extensions draws it: through the chrome rule, the
/// one cleaner the consent dialog uses ([`form::chrome`], §13.5,
/// QA-2731), so no name can draw a rule, a marker or a button; its id
/// when nothing is left.
pub(super) fn shown_name(plugin: &PluginRow, max: u16) -> String {
    let name = form::chrome(&plugin.name, max);
    if name.is_empty() {
        form::chrome(&plugin.id, max)
    } else {
        name
    }
}

#[allow(clippy::too_many_arguments)]
fn render_detail(
    ext: &Extensions,
    index: TabId,
    rect: Rect,
    focused: bool,
    frame: &mut Frame,
    hits: &mut Placer<'_>,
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
    // The plugin's name, version and description through the chrome
    // rule (QA-2731; the consent dialog's cleaner); its id, faults and
    // reasons through the escape model (QA-2532).
    lines.push(Line::from(vec![Span::styled(
        shown_name(plugin, 128),
        theme.accented(),
    )]));
    let mut targets: Vec<(usize, u16, u16, crate::action::Action)> = Vec::new();
    // PC6: a directory plugin's rows (from its manifest until it runs;
    // an `INVALID` folder shows only why).
    let dir = plugin.pkg.as_deref().filter(|p| {
        matches!(
            p.kind,
            crate::engine::plugin_packages::PkgKind::Directory { .. }
        )
    });
    if let Some(pkg) = dir {
        let access_cursor = super::render_access::dir_lines(
            ext,
            plugin,
            pkg,
            inner.width,
            &mut lines,
            &mut targets,
            cx,
        );
        if pkg.invalid.is_some() {
            finish_detail(
                ext,
                index,
                inner,
                lines,
                targets,
                access_cursor,
                0,
                0,
                frame,
                hits,
                cx.theme,
            );
            return;
        }
        rest_of_detail(
            ext,
            index,
            plugin,
            inner,
            lines,
            targets,
            access_cursor,
            frame,
            hits,
            cx,
        );
        return;
    }
    lines.push(Line::from(vec![
        label("id"),
        Span::styled(escaped_text(&plugin.id), theme.base()),
    ]));
    // QA-2736: a bare script's rows as §13.2 names them — `version` carries
    // `api 1.2` inline (D9: a script cannot say its version), `source` names
    // the script file, and `state` is a row of its own. Anything else (a
    // native plugin, a built-in) keeps the combined rows it had.
    let stem = plugin.pkg.as_deref().and_then(|p| match &p.kind {
        crate::engine::plugin_packages::PkgKind::Script { stem } if !stem.is_empty() => {
            Some(stem.clone())
        }
        _ => None,
    });
    if let Some(stem) = stem {
        lines.push(Line::from(vec![
            label("version"),
            Span::styled(form::chrome(&plugin.version, 32), theme.base()),
            Span::styled("  api ", theme.muted()),
            Span::styled(form::chrome(&plugin.api_version, 16), theme.base()),
        ]));
        push_hung(
            &mut lines,
            vec![label("source")],
            &format!("{} · script {}.rhai", plugin.source, escaped_text(&stem)),
            theme.base(),
            9,
            inner.width,
        );
        lines.push(Line::from(vec![
            label("state"),
            Span::styled(plugin.state.to_owned(), state_style(plugin.state, theme)),
        ]));
    } else {
        lines.push(Line::from(vec![
            label("version"),
            Span::styled(form::chrome(&plugin.version, 32), theme.base()),
            Span::styled("  ", theme.base()),
            label("api"),
            Span::styled(form::chrome(&plugin.api_version, 16), theme.base()),
        ]));
        lines.push(Line::from(vec![
            label("source"),
            Span::styled(plugin.source.to_owned(), theme.base()),
            Span::styled("  ", theme.base()),
            label("state"),
            Span::styled(plugin.state.to_owned(), state_style(plugin.state, theme)),
        ]));
    }
    let surfaces = if plugin.surfaces.is_empty() {
        "none".to_owned()
    } else {
        plugin.surfaces.join(", ")
    };
    let unloaded = plugin.state == "UNLOADED";
    if unloaded {
        // A script says what it registers only when it runs.
        lines.push(Line::from(vec![
            label("surfaces"),
            Span::styled("unknown until loaded", theme.muted()),
        ]));
    } else {
        lines.push(Line::from(vec![
            label("surfaces"),
            Span::styled(surfaces, theme.base()),
        ]));
    }
    // PC6: a bare script can hold no access and cannot autoload; a
    // native shows what its code declares and holds.
    if let Some(pkg) = plugin.pkg.as_deref() {
        if pkg.kind == crate::engine::plugin_packages::PkgKind::Native {
            super::render_access::native_lines(pkg, inner.width, &mut lines, cx);
        } else {
            super::render_access::script_lines(pkg, inner.width, &mut lines, cx);
        }
    }
    rest_of_detail(
        ext, index, plugin, inner, lines, targets, None, frame, hits, cx,
    );
}

/// The detail's blocks after the plugin's own rows (settings and stores,
/// commands, views, keys, operations, description, fault, activity),
/// then the scroll and the hit regions.
#[allow(clippy::too_many_arguments)]
fn rest_of_detail(
    ext: &Extensions,
    index: TabId,
    plugin: &PluginRow,
    inner: Rect,
    mut lines: Vec<Line<'static>>,
    mut targets: Vec<(usize, u16, u16, crate::action::Action)>,
    access_cursor: Option<(usize, usize)>,
    frame: &mut Frame,
    hits: &mut Placer<'_>,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    // PC2: the settings section and the stored data, with their targets
    // (line, column, width, action).
    stored_lines(ext, plugin, inner.width, &mut lines, &mut targets, cx);
    // PC3: the plugin's commands, each a target that runs it.
    let cursor =
        commands_lines(ext, plugin, inner.width, &mut lines, &mut targets, cx).or(access_cursor);
    // TV5: where the views block starts, for its rows' hit regions.
    let views_at = lines.len();
    views_lines(ext, plugin, &mut lines, cx);
    let view_rows = ext.views_of(&plugin.id).count();
    keys_lines(ext, plugin, inner.width, &mut lines, cx);
    operations_lines(plugin, inner.width, &mut lines, cx);
    if !plugin.description.is_empty() {
        lines.push(Line::default());
        lines.push(Line::styled(
            form::chrome(&plugin.description, 512),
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
    finish_detail(
        ext, index, inner, lines, targets, cursor, views_at, view_rows, frame, hits, theme,
    );
}

/// Scrolls the detail's `lines`, records the hit regions of the view rows
/// (from line `views_at`, `view_rows` of them) and the buttons
/// (`targets`), and draws them.
#[allow(clippy::too_many_arguments)]
fn finish_detail(
    ext: &Extensions,
    index: TabId,
    inner: Rect,
    lines: Vec<Line<'static>>,
    targets: Vec<(usize, u16, u16, crate::action::Action)>,
    cursor: Option<(usize, usize)>,
    views_at: usize,
    view_rows: usize,
    frame: &mut Frame,
    hits: &mut Placer<'_>,
    theme: &Theme,
) {
    // A3: a detail that overflows gives its bar the last column (its
    // lines are laid out one cell short of the pane, U6, so only wrapped
    // text moves) and is laid out in the rest.
    let full = inner;
    let overflows = lines
        .iter()
        .map(|l| wrapped_rows(l, inner.width.saturating_sub(1)))
        .sum::<usize>()
        > usize::from(inner.height);
    let inner = if overflows && inner.width > 12 {
        Rect {
            width: inner.width - 1,
            ..inner
        }
    } else {
        inner
    };
    let (skip, most) = detail_skip(ext, &lines, cursor, inner);
    hits.note(
        index,
        SCROLL_NOTE,
        crate::hit::LayoutNote::Area(Rect::new(0, u16::try_from(skip).unwrap_or(u16::MAX), 0, 0)),
    );
    // TV5: a view's row is a hit target (a press goes to its tab). The
    // pane wraps its lines, so each line's place on screen is measured:
    // `starts[i]` is the screen row of line `skip + i` (QA-2700).
    let last = targets
        .iter()
        .map(|t| t.0 + 1)
        .chain(std::iter::once(views_at + view_rows))
        .max()
        .unwrap_or(0)
        .min(lines.len());
    let mut starts: Vec<usize> = Vec::new();
    let mut row = 0usize;
    for l in lines.get(skip..last).unwrap_or_default() {
        starts.push(row);
        row += wrapped_rows(l, inner.width);
        if row >= usize::from(inner.height) {
            break;
        }
    }
    let rows_of = |line: usize| -> Option<(u16, u16)> {
        let at = *starts.get(line.checked_sub(skip)?)?;
        let dy = u16::try_from(at).ok().filter(|d| *d < inner.height)?;
        let tall = lines.get(line).map_or(1, |l| wrapped_rows(l, inner.width));
        let tall = u16::try_from(tall).unwrap_or(1).min(inner.height - dy);
        Some((dy, tall))
    };
    for n in 0..view_rows {
        let Some((dy, tall)) = rows_of(views_at + n) else {
            continue;
        };
        hits.node(
            Rect::new(inner.x, inner.y.saturating_add(dy), inner.width, tall),
            Ids::view_row(n),
            HitTarget::Row {
                tool: index,
                pane: DETAIL,
                row: u64::try_from(n).unwrap_or(u64::MAX),
            },
        );
    }
    // PC2: the settings line and the delete buttons, on lines that are
    // laid out to fit (a line that still wraps, in a pane too narrow for
    // one button, gets no target: the keys and the row menu remain).
    // The buttons as this frame lays them out are the tree's controls.
    let actions: Vec<crate::action::Action> = targets.iter().map(|t| t.3.clone()).collect();
    let built = super::tree::build(ext, false, 0, &actions);
    let nodes = super::tree::Nodes::new(built.spec, built.resolve);
    for (k, (line, x, w, action)) in targets.into_iter().enumerate() {
        let Some((dy, 1)) = rows_of(line) else {
            continue;
        };
        if x < inner.width {
            nodes.place_as(
                hits.map,
                Rect::new(inner.x + x, inner.y + dy, w.min(inner.width - x), 1),
                Ids::control(k),
                HitTarget::Button(Box::new(action)),
            );
        }
    }
    let total = lines.len();
    let shown: Vec<Line> = lines.into_iter().skip(skip).collect();
    frame.render_widget(
        Paragraph::new(shown)
            .wrap(Wrap { trim: false })
            .alignment(Alignment::Left),
        inner,
    );
    // A3: the detail's scroll bar, in lines: the last line's screenful
    // starts at `most`.
    if inner.width < full.width {
        crate::ui::kit::scrollbar::pane_with_view(
            full,
            (index, DETAIL),
            total as u64,
            total.saturating_sub(most).max(1) as u64,
            skip as u64,
            frame.buffer_mut(),
            hits,
            theme,
        );
    }
}

/// The first line the detail pane shows: the stored offset, clamped so the
/// last line ends at the pane's bottom at most, and, after a key moved the
/// command cursor, moved so the cursor's lines (`cursor`: first line,
/// count) show whole (PC3 review U1).
fn detail_skip(
    ext: &Extensions,
    lines: &[Line<'static>],
    cursor: Option<(usize, usize)>,
    inner: Rect,
) -> (usize, usize) {
    let height = usize::from(inner.height);
    let rows: Vec<usize> = lines.iter().map(|l| wrapped_rows(l, inner.width)).collect();
    // The smallest offset whose lines fill the pane to its bottom.
    let mut most = rows.len();
    let mut filled = 0usize;
    while let Some(r) = most.checked_sub(1).and_then(|i| rows.get(i)) {
        if filled + r > height {
            break;
        }
        filled += r;
        most -= 1;
    }
    let mut skip = usize::from(ext.detail_offset()).min(most);
    if let (true, Some((at, n))) = (ext.reveal, cursor) {
        if at < skip {
            skip = at;
        } else {
            let tall =
                |from: usize| -> usize { rows.get(from..at + n).unwrap_or_default().iter().sum() };
            while skip < at && tall(skip) > height {
                skip += 1;
            }
        }
    }
    (skip, most)
}

/// The `commands` block (PC3, `docs/ux/plugin-views.md` §12.5): each
/// command with its live key, the plugin's suggestion (`suggests F5 ·
/// unbound`), `unbound`, or a key that cannot take effect (`✗ … taken ·
/// used by Quit`); the refused ones with why (three, then `+N more
/// refused`); the user's entries for commands the plugin does not have
/// (now); and the `keymap.toml` line that binds one. Every row is a
/// target that runs its command; the bind line copies its lines. Nothing
/// is drawn for a plugin with no command, no refusal and no entry.
///
/// Every line is laid out to fit `cols` less one cell of padding (U6): a
/// part that does not fit goes on the lines below, hung under its column,
/// never back at the pane's edge (U3). The cursor's row is drawn in the
/// `selection` style across the pane (U2). Returns the cursor row's first
/// line and its line count, so the pane can scroll it into view.
fn commands_lines(
    ext: &Extensions,
    plugin: &PluginRow,
    cols: u16,
    lines: &mut Vec<Line<'static>>,
    targets: &mut Vec<(usize, u16, u16, crate::action::Action)>,
    cx: &RenderCx,
) -> Option<(usize, usize)> {
    use crate::action::Action;
    use crate::app::plugin_commands::{bind_chord, lost_title, suggestion};
    use crate::keymap::plugin_cmd::table_name;
    use crate::tools::extensions::actions::ExtensionsCmd;
    use crate::tools::plugin_tab::clean_title;
    use crate::ui::{ellipsize, width};
    const LABEL: u16 = 9;
    const ID: u16 = 8;
    const TITLE: u16 = 16;
    // One cell between the text and the pane's right border.
    let cols = cols.saturating_sub(1);
    let theme = cx.theme;
    let keymap = cx.labels.keymap;
    let labels = &cx.labels;
    let plain = theme.glyphs == crate::shell::glyphs::Glyphs::Plain;
    let mark = if plain { "*" } else { "◇" };
    let cross = if plain { "x" } else { "✗" };
    let commands: Vec<_> = ext.commands_of(&plugin.id).collect();
    let refused: Vec<_> = ext.refused_commands_of(&plugin.id).collect();
    let table = table_name(&plugin.id);
    let entries: Vec<_> = keymap
        .plugin_command_entries()
        .iter()
        .filter(|e| Some(&e.table) == table.as_ref())
        .filter(|e| !commands.iter().any(|c| c.id == e.id))
        .collect();
    if commands.is_empty() && refused.is_empty() && entries.is_empty() {
        return None;
    }
    let mut first = true;
    let mut lead = || {
        let text = if first { "commands" } else { "" };
        first = false;
        Span::styled(format!("{text:<9}"), theme.muted())
    };
    let muted = theme.muted();
    let danger = Style::default().fg(theme.danger);
    let mut cursor = None;
    // The title column: as wide as the longest title and its gap, at
    // most `TITLE`, so short titles leave the state cell on their line.
    let title_col = commands
        .iter()
        .map(|c| width(&clean_title(&c.title, 64)).saturating_add(2))
        .max()
        .unwrap_or(TITLE)
        .min(TITLE);
    for (n, c) in commands.iter().enumerate() {
        let live = keymap.plugin_command_chords(&c.plugin, &c.id);
        let entry = keymap.plugin_command_entry(&c.plugin, &c.id);
        let bound = live
            .first()
            .or_else(|| entry.and_then(|e| e.chords.first()))
            .copied();
        // The state cell and whether the row is a `✗` row.
        let (state, style, lost) = if let Some(chord) = bound {
            (labels.full(&chord), theme.key_label(), false)
        } else if let Some((chord, why)) = entry.and_then(|e| e.lost.first()) {
            (
                format!(
                    "{} · taken · used by {}",
                    labels.full(chord),
                    lost_title(why)
                ),
                muted,
                true,
            )
        } else {
            match suggestion(keymap, c) {
                Ok(Some(chord)) => (
                    format!("suggests {} · unbound", labels.full(&chord)),
                    muted,
                    false,
                ),
                Ok(None) => ("unbound".to_owned(), muted, false),
                Err((chord, title)) => (
                    format!("{} · taken · used by {title}", labels.full(&chord)),
                    muted,
                    true,
                ),
            }
        };
        let sel = ext.command_cursor() == Some(n);
        let row_style = if sel {
            theme.selected()
        } else if lost {
            muted
        } else {
            theme.base()
        };
        let head = format!(
            "{} {:<id$}",
            if lost { cross } else { mark },
            ellipsize(&c.id, ID - 1),
            id = usize::from(ID)
        );
        let hang = LABEL + width(&head);
        let title = clean_title(&c.title, 64);
        let fits = hang + title_col + width(&state) <= cols;
        let title_cells = if fits {
            title_col
        } else {
            cols.saturating_sub(hang).min(TITLE * 2)
        };
        let title_shown = ellipsize(&title, title_cells.saturating_sub(2));
        let pad = usize::from(title_cells.min(title_col));
        // The selection fills the row up to the padding cell.
        let fill = |spans: &mut Vec<Span<'static>>| {
            let used = spans
                .iter()
                .map(|s| width(&s.content))
                .fold(0u16, u16::saturating_add);
            if sel && used < cols {
                spans.push(Span::styled(
                    " ".repeat(usize::from(cols - used)),
                    row_style,
                ));
            }
        };
        let mut spans = vec![
            lead(),
            Span::styled(head.clone(), row_style),
            Span::styled(format!("{title_shown:<pad$}"), row_style),
        ];
        let run = Action::PluginCommand {
            plugin: c.plugin.clone(),
            command: c.id.clone(),
        };
        let at = lines.len();
        let state_style = if sel { row_style } else { style };
        if fits {
            spans.push(Span::styled(state, state_style));
            fill(&mut spans);
            lines.push(Line::from(spans));
        } else {
            fill(&mut spans);
            lines.push(Line::from(spans));
            // The state under the title, wrapped at words, each line hung
            // under the title column.
            for part in wrap_words(&state, usize::from(cols.saturating_sub(hang))) {
                let mut spans = vec![
                    Span::raw(" ".repeat(usize::from(LABEL))),
                    Span::styled(" ".repeat(usize::from(hang - LABEL)), row_style),
                    Span::styled(part, state_style),
                ];
                fill(&mut spans);
                lines.push(Line::from(spans));
            }
        }
        for line in at..lines.len() {
            targets.push((line, LABEL, cols.saturating_sub(LABEL), run.clone()));
        }
        if sel {
            cursor = Some((at, lines.len() - at));
        }
    }
    let shown = refused.len().min(3);
    for r in refused.iter().take(shown) {
        let id = ellipsize(&clean_title(&r.id, 32), ID - 1);
        let head = vec![
            lead(),
            Span::styled(format!("{cross} "), danger),
            Span::styled(format!("{id:<8}"), muted),
            Span::styled("refused  ", muted),
        ];
        push_hung(lines, head, &r.reason, danger, LABEL + 2 + ID, cols);
    }
    if refused.len() > shown {
        lines.push(Line::from(vec![
            lead(),
            Span::styled(format!("+{} more refused", refused.len() - shown), muted),
        ]));
    }
    // The user's entries for commands the plugin does not have now. An
    // enabled plugin that registered no command is loaded all the same:
    // its entries name nothing it has (PC3 review nit).
    let loaded = !commands.is_empty() || plugin.state == "ENABLED";
    for e in entries {
        let Some(chord) = e.chords.first() else {
            continue;
        };
        let id = clean_title(&e.id, 32);
        let (text, hang) = if loaded {
            (
                format!("{cross} {} → {id} · no such command", labels.full(chord)),
                LABEL + 2,
            )
        } else {
            (
                format!("{} → {id} · plugin not loaded", labels.full(chord)),
                LABEL,
            )
        };
        push_hung(lines, vec![lead()], &text, muted, hang, cols);
    }
    // How to bind: the cursor's command, else the first unbound one.
    let bind = match ext.command_cursor() {
        Some(n) => commands.get(n).copied(),
        None => commands
            .iter()
            .find(|c| keymap.plugin_command_chords(&c.plugin, &c.id).is_empty())
            .copied(),
    };
    if let (Some(c), Some(table)) = (bind, table) {
        let entry = format!("{} = \"{}\"", c.id, bind_chord(keymap, c));
        let full = format!("bind in keymap.toml: [{table}]  {entry}");
        let head = format!("bind in keymap.toml: [{table}]");
        // One line; else the table line and the entry under it; else the
        // short form, wrapped under the gutter.
        let parts: Vec<String> = if LABEL + width(&full) <= cols {
            vec![full]
        } else if LABEL + width(&head) <= cols {
            vec![head, entry]
        } else {
            wrap_words(
                &format!("bind: keymap.toml [{table}]"),
                usize::from(cols.saturating_sub(LABEL)),
            )
        };
        for part in parts {
            targets.push((
                lines.len(),
                LABEL,
                width(&part),
                Action::Extensions(ExtensionsCmd::CopyCommandKey),
            ));
            lines.push(Line::from(vec![lead(), Span::styled(part, muted)]));
        }
    }
    cursor
}

/// `head` then `text` (in `style`) on one line when it fits in `cols`;
/// else the words that fit after `head` and the rest on the lines below,
/// each hung at column `hang`, never back at the pane's edge (PC3 review
/// U3). A first line with room for less than a short word puts all of
/// `text` below.
pub(super) fn push_hung(
    lines: &mut Vec<Line<'static>>,
    mut head: Vec<Span<'static>>,
    text: &str,
    style: Style,
    hang: u16,
    cols: u16,
) {
    use crate::ui::width;
    let used = head
        .iter()
        .map(|s| width(&s.content))
        .fold(0u16, u16::saturating_add);
    let first = usize::from(cols.saturating_sub(used));
    let rest = usize::from(cols.saturating_sub(hang)).max(1);
    let parts = if usize::from(width(text)) <= first {
        vec![text.to_owned()]
    } else if first < 8 {
        std::iter::once(String::new())
            .chain(wrap_words(text, rest))
            .collect()
    } else {
        wrap_hanging(text, first, rest)
    };
    let mut parts = parts.into_iter();
    if let Some(p) = parts.next().filter(|p| !p.is_empty()) {
        head.push(Span::styled(p, style));
    }
    lines.push(Line::from(head));
    for p in parts {
        lines.push(Line::from(vec![
            Span::raw(" ".repeat(usize::from(hang))),
            Span::styled(p, style),
        ]));
    }
}

/// `12 keys`, `1 key`.
pub(super) fn keys_text(n: usize) -> String {
    if n == 1 {
        "1 key".to_owned()
    } else {
        format!("{n} keys")
    }
}

/// A size in human units (`118 B`, `3.4 KiB`).
pub(super) fn size_text(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{}.{} KiB", bytes / 1024, (bytes % 1024) * 10 / 1024)
    } else {
        let kib = bytes / 1024;
        format!("{}.{} MiB", kib / 1024, (kib % 1024) * 10 / 1024)
    }
}

/// The `settings` and `stored` lines (PC2, `docs/ux/settings.md` section
/// 18.11): the plugin's settings section (a target that opens it), what
/// it stored per scope, and the delete buttons. Nothing is drawn for a
/// plugin with no section, no refusal and nothing stored. All chrome is
/// hexe's; the engine's reasons go through the chrome rule.
fn stored_lines(
    ext: &Extensions,
    plugin: &PluginRow,
    cols: u16,
    lines: &mut Vec<Line<'static>>,
    targets: &mut Vec<(usize, u16, u16, crate::action::Action)>,
    cx: &RenderCx,
) {
    use crate::action::Action;
    use crate::tools::extensions::ExtensionsCmd;
    use crate::tools::settings::actions::SettingsCmd;
    use hexe_core::plugin::StoreScope;
    const LABEL: usize = 9;
    let theme = cx.theme;
    let u = ext.stored();
    let label = |k: &str| Span::styled(format!("{k:<9}"), theme.muted());
    if let Some((n, s)) = u
        .sections
        .iter()
        .enumerate()
        .find(|(_, s)| s.plugin == plugin.id)
    {
        let count = if s.fields.len() == 1 {
            "1 field".to_owned()
        } else {
            format!("{} fields", s.fields.len())
        };
        let text = format!("{count} · ");
        let w = 9 + crate::ui::width(&text) + 4;
        targets.push((
            lines.len(),
            0,
            w,
            Action::Settings(SettingsCmd::OpenPlugin(
                u16::try_from(n).unwrap_or(u16::MAX),
            )),
        ));
        lines.push(Line::from(vec![
            label("settings"),
            Span::styled(text, theme.base()),
            Span::styled(
                "open",
                Style::default()
                    .fg(theme.accent)
                    .add_modifier(ratatui::style::Modifier::UNDERLINED),
            ),
        ]));
    } else if let Some((_, why)) = u.refused.iter().find(|(p, _)| *p == plugin.id) {
        lines.push(Line::from(vec![
            label("settings"),
            Span::styled(
                format!("✗ refused · {}", form::chrome(why, 80)),
                Style::default().fg(theme.danger),
            ),
        ]));
    }
    // By plugin id: `a.b` and `a-b` share a folder name, never a store.
    let stores: Vec<_> = u.stores.iter().filter(|s| s.plugin == plugin.id).collect();
    let problems: Vec<_> = u
        .store_problems
        .iter()
        .filter(|s| s.plugin == plugin.id)
        .collect();
    // The line shows for a plugin that registered a store, even an empty
    // one (`0 keys`, buttons disabled); a plugin with none has no line.
    if stores.is_empty() && problems.is_empty() {
        return;
    }
    // Each scope's parts, laid out with a 9-cell hanging indent and cut
    // only at ` · ` (or at words when one part is wider than the pane),
    // so every line fits and a hit row is a line (QA-2700, QA-2710).
    let mut atoms: Vec<(String, Style, bool)> = Vec::new();
    let mut can = [false, false];
    for (i, scope) in [StoreScope::Project, StoreScope::User]
        .into_iter()
        .enumerate()
    {
        let word = scope.label();
        let mut push = |parts: Vec<String>, style: Style| {
            for (n, part) in parts.into_iter().enumerate() {
                // A new scope starts after a muted ` · `.
                atoms.push((part, style, n == 0));
            }
        };
        if let Some(p) = problems.iter().find(|p| p.scope == scope) {
            // Another plugin's file is never deleted for this one.
            can[i] = !hexe_core::plugin::StoreProblem::is_foreign(&p.reason);
            push(
                vec![
                    format!("{word} ✗ unreadable"),
                    form::chrome(&p.reason, 40),
                    "left untouched".to_owned(),
                ],
                Style::default().fg(theme.danger),
            );
        } else if scope == StoreScope::Project && !u.project_open {
            push(
                vec![word.to_owned(), "no project open".to_owned()],
                theme.muted(),
            );
        } else {
            match stores.iter().find(|s| s.scope == scope && s.keys > 0) {
                Some(s) => {
                    can[i] = true;
                    push(
                        vec![format!("{word} {}", keys_text(s.keys)), size_text(s.bytes)],
                        theme.base(),
                    );
                }
                None => push(vec![format!("{word} 0 keys")], theme.base()),
            }
        }
    }
    let width = usize::from(cols).max(LABEL + 8);
    let mut spans = vec![label("stored")];
    let mut used = LABEL;
    let mut row_empty = true;
    for (text, style, new_scope) in atoms {
        let sep_style = if new_scope { theme.muted() } else { style };
        let w = usize::from(crate::ui::width(&text));
        let need = if row_empty { w } else { 3 + w };
        if !row_empty && used + need > width {
            lines.push(Line::from(std::mem::take(&mut spans)));
            spans.push(Span::raw(" ".repeat(LABEL)));
            used = LABEL;
            row_empty = true;
        }
        if !row_empty {
            spans.push(Span::styled(" · ", sep_style));
            used += 3;
        }
        if used + w <= width {
            spans.push(Span::styled(text, style));
            used += w;
        } else {
            // Wider than a whole line: at words, each line indented.
            let room = width.saturating_sub(used).max(1);
            let rest = width.saturating_sub(LABEL).max(1);
            let mut parts = wrap_hanging(&text, room, rest).into_iter().peekable();
            while let Some(part) = parts.next() {
                used += usize::from(crate::ui::width(&part));
                spans.push(Span::styled(part, style));
                if parts.peek().is_some() {
                    lines.push(Line::from(std::mem::take(&mut spans)));
                    spans.push(Span::raw(" ".repeat(LABEL)));
                    used = LABEL;
                }
            }
        }
        row_empty = false;
    }
    lines.push(Line::from(spans));
    // The buttons under it, kept whole: side by side when both fit, else
    // one per line; a disabled one says why on a click.
    let buttons = [
        ("[ Delete project… ]", ExtensionsCmd::DeleteProjectStore),
        ("[ Delete user… ]", ExtensionsCmd::DeleteUserStore),
    ];
    let both = LABEL
        + buttons
            .iter()
            .map(|(t, _)| usize::from(crate::ui::width(t)))
            .sum::<usize>()
        + 2;
    let one_line = both <= usize::from(cols);
    let mut spans = vec![Span::raw(" ".repeat(LABEL))];
    let mut x = LABEL;
    for (i, (text, cmd)) in buttons.into_iter().enumerate() {
        if i > 0 {
            if one_line {
                spans.push(Span::raw("  "));
                x += 2;
            } else {
                lines.push(Line::from(std::mem::take(&mut spans)));
                spans.push(Span::raw(" ".repeat(LABEL)));
                x = LABEL;
            }
        }
        let w = usize::from(crate::ui::width(text));
        targets.push((
            lines.len(),
            u16::try_from(x).unwrap_or(u16::MAX),
            u16::try_from(w).unwrap_or(u16::MAX),
            Action::Extensions(cmd),
        ));
        let fg = if can.get(i).copied().unwrap_or(false) {
            theme.accent
        } else {
            theme.text_disabled
        };
        spans.push(Span::styled(text, Style::default().fg(fg)));
        x += w;
    }
    lines.push(Line::from(spans));
}

/// How many screen rows `line` takes in a pane `width` cells wide that
/// wraps at words (`Wrap { trim: false }`), measured by drawing it into a
/// scratch buffer with a marker line under it: exactly the rows the pane
/// shows, whatever the wrapper does with long words (QA-2700).
pub(super) fn wrapped_rows(line: &Line<'static>, width: u16) -> usize {
    use ratatui::buffer::Buffer;
    use ratatui::widgets::Widget;
    const MARK: &str = "\u{E000}";
    let w = line.width();
    if width == 0 || w <= usize::from(width) {
        return 1;
    }
    // Word wrapping wastes less than one row per row it fills.
    let most = (w / usize::from(width)).saturating_mul(2).saturating_add(3);
    let height = u16::try_from(most).unwrap_or(u16::MAX).min(1024);
    let area = Rect::new(0, 0, width, height);
    let mut buf = Buffer::empty(area);
    Paragraph::new(vec![line.clone(), Line::raw(MARK)])
        .wrap(Wrap { trim: false })
        .render(area, &mut buf);
    (0..height)
        .find(|&y| buf.cell((0, y)).is_some_and(|c| c.symbol() == MARK))
        .map_or(usize::from(height), usize::from)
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
pub(super) fn wrap_words(text: &str, room: usize) -> Vec<String> {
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
