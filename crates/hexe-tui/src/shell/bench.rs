//! The **Bench**: the rail section under the lenses, one entry per tool
//! that holds work in progress (`docs/design/lens-shell-bench-statsbar.md`
//! Part 1).
//!
//! The tab descriptor is the one source
//! ([`crate::tools::descriptor::TabDescriptor::bench`]): a tool whose
//! descriptor has a Bench entry gets a rail row with its item count, a
//! navigation-menu row (`bench.open.N`) and, while it holds no item, the
//! shared empty state ([`render_empty`]) in the body. Opening a row is
//! navigation only; it never creates an item.
//!
//! The empty state is drawn by the shell in both shells, in place of the
//! tool's own render: one line naming the tool as empty, one line saying
//! what goes there, and up to three hints for the actions that create the
//! first item from inside the empty tool. A hint shows the action's live
//! key and is a click target for the same action; an action with no
//! binding in the tool's key chain gets no hint.

use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::Frame;

use crate::hit::{HitMap, HitTarget};
use crate::keymap::Context;
use crate::tools::descriptor::BenchEntry;
use crate::tools::{fill_marked, wrap_empty_lines, Hint, RenderCx, ToolId};
use crate::ui::width;

/// Most hints an empty state shows.
pub const MAX_HINTS: usize = 3;

/// Between two hints.
const SEP: &str = " · ";

/// The Bench tools, in rail order: the tabs whose descriptor has a
/// [`BenchEntry`]. A tab that gains one gets its rail row, its
/// navigation-menu row and the empty state with no line here but the
/// table's length.
pub const BENCH: [ToolId; 3] = crate::tools::descriptor::bench_tools();

/// The Bench entry of `tool`'s descriptor, when it is a Bench tool.
pub fn descriptor(tool: ToolId) -> Option<&'static BenchEntry> {
    tool.desc().bench.as_ref()
}

/// The place of `tool` among the Bench rows.
pub fn position(tool: ToolId) -> Option<usize> {
    BENCH.iter().position(|t| *t == tool)
}

/// Draws the empty state of `d` centred in `area` and records one hit
/// target per hint. `chain` is the tool's key chain (the hints' keys and
/// the `{action.id}` marks are read from it). Pure.
pub fn render_empty(
    d: &BenchEntry,
    chain: &[Context],
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let theme = cx.theme;
    let title = Line::from(Span::styled(
        d.empty_title.as_ref(),
        Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
    ));
    let what = fill_marked(&d.empty_what, chain, &cx.labels, &cx.values).line(theme.muted(), theme);
    // The second line wraps on a narrow body; count its rows so the block
    // stays centred and the hints land under it.
    let what = wrap_empty_lines(vec![what], area.width);
    let what_rows = what
        .iter()
        .map(|l| {
            let w = u16::try_from(l.width()).unwrap_or(u16::MAX);
            w.div_ceil(area.width).max(1)
        })
        .fold(0u16, u16::saturating_add);

    // Only bound actions get a hint; hints drop from the end until the row
    // fits.
    let mut shown: Vec<(String, &Hint)> = d
        .hints
        .iter()
        .take(MAX_HINTS)
        .filter_map(|h| Some((cx.labels.primary_compact(&h.action, chain)?, h)))
        .collect();
    let hint_w = |(key, h): &(String, &Hint)| width(key) + 1 + width(h.verb);
    let row_w = |shown: &[(String, &Hint)]| {
        let gaps = u16::try_from(shown.len().saturating_sub(1)).unwrap_or(0) * width(SEP);
        shown.iter().map(hint_w).fold(gaps, u16::saturating_add)
    };
    while !shown.is_empty() && row_w(&shown) > area.width {
        shown.pop();
    }

    let hint_rows = if shown.is_empty() { 0 } else { 2 };
    let rows = 2u16.saturating_add(what_rows).saturating_add(hint_rows);
    let top = area.y + area.height.saturating_sub(rows) / 2;
    let bottom = area.bottom();
    let row = |y: u16, h: u16| Rect::new(area.x, y, area.width, h.min(bottom.saturating_sub(y)));

    frame.render_widget(
        Paragraph::new(title).alignment(Alignment::Center),
        row(top, 1),
    );
    let what_y = top.saturating_add(2);
    if what_y < bottom {
        frame.render_widget(
            Paragraph::new(what)
                .alignment(Alignment::Center)
                .wrap(Wrap { trim: true }),
            row(what_y, what_rows),
        );
    }
    let hint_y = what_y.saturating_add(what_rows).saturating_add(1);
    if shown.is_empty() || hint_y >= bottom {
        return;
    }
    let mut x = area.x + area.width.saturating_sub(row_w(&shown)) / 2;
    for (nth, item) in shown.iter().enumerate() {
        if nth > 0 {
            frame
                .buffer_mut()
                .set_string(x, hint_y, SEP, Style::default().fg(theme.border));
            x = x.saturating_add(width(SEP));
        }
        let (key, hint) = item;
        let w = hint_w(item);
        let line = Line::from(vec![
            Span::styled(key.clone(), theme.key_label()),
            Span::styled(format!(" {}", hint.verb), Style::default().fg(theme.text)),
        ]);
        frame.buffer_mut().set_line(x, hint_y, &line, w);
        hits.push(
            Rect::new(x, hint_y, w, 1),
            HitTarget::Button(Box::new(hint.action.clone())),
        );
        x = x.saturating_add(w);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::Action;

    #[test]
    fn the_bench_lists_recast_ritual_scanner_in_order() {
        assert_eq!(BENCH, [ToolId::Recast, ToolId::Ritual, ToolId::Scanner]);
        assert_eq!(position(ToolId::Ritual), Some(1));
        assert_eq!(position(ToolId::Proxy), None);
        // Only those three have an entry.
        for tool in ToolId::ALL {
            assert_eq!(
                descriptor(tool).is_some(),
                BENCH.contains(&tool),
                "{tool:?}"
            );
        }
    }

    #[test]
    fn every_entry_names_real_actions_and_at_most_three_hints() {
        for tool in BENCH {
            let d = descriptor(tool).expect("a Bench tool has an entry");
            assert!(d.hints.len() <= MAX_HINTS, "{tool:?}");
            assert!(
                d.empty_title.starts_with(tool.title()),
                "the first line names the tool: {}",
                d.empty_title
            );
            // Every `{…}` mark in the second line is an action id.
            let mut rest: &str = &d.empty_what;
            while let Some(open) = rest.find('{') {
                let after = &rest[open + 1..];
                let close = after.find('}').expect("a closed mark");
                let id = &after[..close];
                assert!(Action::from_id(id).is_some(), "unknown action {id}");
                rest = &after[close + 1..];
            }
        }
    }
}
