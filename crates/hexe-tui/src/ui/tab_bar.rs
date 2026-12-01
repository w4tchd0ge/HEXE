//! The tool tab bar: one clickable label per tool, the active one
//! highlighted. Labels are padded by one cell on each side and sit next to
//! each other with no extra gap, so names are two spaces apart and all 13
//! tools fit from 117 columns. When the labels do not fit, the strip scrolls so the active
//! tool is always visible and `‹` / `›` markers (clickable: previous / next
//! tool) show that more tools are hidden on that side. The wheel anywhere
//! on the row switches tool ([`HitTarget::TabBar`]).

use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::Span;
use ratatui::widgets::{Block, Paragraph};
use ratatui::Frame;

use super::{ellipsize, width};
use crate::action::Action;
use crate::app::AppState;
use crate::hit::{HitMap, HitTarget};
use crate::tools::tab::TabId;

/// Cells reserved on each side for an overflow marker (`‹ ` / ` ›`).
const MARKER: u16 = 2;

/// Which tabs are visible.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Strip {
    /// First visible tab.
    pub first: usize,
    /// Last visible tab (inclusive).
    pub last: usize,
    /// True when the strip is scrolled (markers are drawn).
    pub overflow: bool,
}

/// Picks the visible window of tabs with `widths` (label cells, already
/// padded; no gap between tabs) in `avail` cells, always containing
/// `active`. Grows alternately left and right of the active tab.
pub fn strip(widths: &[u16], active: usize, avail: u16) -> Strip {
    let n = widths.len();
    if n == 0 {
        return Strip {
            first: 0,
            last: 0,
            overflow: false,
        };
    }
    let active = active.min(n - 1);
    let total: u32 = widths.iter().map(|w| u32::from(*w)).sum::<u32>();
    if total <= u32::from(avail) {
        return Strip {
            first: 0,
            last: n - 1,
            overflow: false,
        };
    }
    let room = u32::from(avail.saturating_sub(2 * MARKER));
    let (mut first, mut last) = (active, active);
    let mut used = u32::from(widths.get(active).copied().unwrap_or(0));
    loop {
        let mut grew = false;
        if first > 0 {
            let w = u32::from(widths.get(first - 1).copied().unwrap_or(0));
            if used + w <= room {
                first -= 1;
                used += w;
                grew = true;
            }
        }
        if last + 1 < n {
            let w = u32::from(widths.get(last + 1).copied().unwrap_or(0));
            if used + w <= room {
                last += 1;
                used += w;
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    Strip {
        first,
        last,
        overflow: true,
    }
}

/// Longest project name shown in the tab bar (chars).
const PROJECT_MAX_CELLS: u16 = 24;

/// ` ◆ acme ` for the tab bar's right edge; empty without a project.
/// Names come from a file: hidden characters are drawn as `·`.
pub fn project_label(name: &str) -> String {
    if name.is_empty() {
        return String::new();
    }
    format!(" ◆ {} ", project_name(name, PROJECT_MAX_CELLS))
}

/// A project name for display: hidden characters as `·`, cut to `max`
/// cells with `…`.
pub fn project_name(name: &str, max: u16) -> String {
    let clean: String = name
        .chars()
        .take(usize::from(max) + 1)
        .map(|c| {
            if hexe_core::http::display::is_hidden_char(c) {
                '·'
            } else {
                c
            }
        })
        .collect();
    ellipsize(&clean, max)
}

/// A tab's title as the tab bar draws it. A built-in's is its own. A
/// plugin's is untrusted: it is cleaned again here (hidden characters as
/// `·`, a leading marker stripped), cut to 24 cells with `…` and led by
/// the plugin marker, which hexe draws and a title cannot fake
/// (`docs/ux/plugin-views.md` section 2).
pub fn tab_title(state: &AppState, entry: &crate::tools::tab::TabEntry) -> String {
    use crate::tools::plugin_tab::{clean_title, marker, TITLE_CELLS};
    if entry.key().as_builtin().is_some() {
        return entry.desc.title.to_string();
    }
    let title = clean_title(&entry.desc.title, usize::from(TITLE_CELLS) + 1);
    format!(
        "{} {}",
        marker(&state.theme),
        ellipsize(&title, TITLE_CELLS)
    )
}

/// True if the tab bar, `width` cells wide, shows the project name (every
/// tool label fits beside it); the status bar then leaves it out.
pub fn shows_project(state: &AppState, width_cells: u16) -> bool {
    let label = project_label(&state.project.name);
    if label.is_empty() {
        return false;
    }
    let tools_w = state
        .tools
        .iter_ordered()
        .map(|e| width(&format!(" {} ", tab_title(state, e))))
        .fold(0u16, u16::saturating_add);
    tools_w.saturating_add(width(&label)) < width_cells
}

/// Draws the tab bar into the one-row `area`.
pub fn render(state: &AppState, area: Rect, frame: &mut Frame, hits: &mut HitMap) {
    let theme = &state.theme;
    frame.render_widget(
        Block::default().style(Style::default().bg(theme.surface)),
        area,
    );
    // The whole row, beneath everything else: the wheel anywhere on it
    // switches tool.
    hits.push(area, HitTarget::TabBar);
    // The registry's tabs in order; `slots[n]` is the tab of the n-th label.
    let slots: Vec<TabId> = state.tools.iter_ordered().map(|e| e.id()).collect();
    let labels: Vec<String> = state
        .tools
        .iter_ordered()
        .map(|e| {
            let (i, title) = (e.id(), tab_title(state, e));
            // P0.3: unseen hook flags wait in the Extensions activity log.
            let chip = (i == crate::tools::ToolId::Extensions.tab())
                .then(|| crate::app::hooks_app::flags_chip(state.hook_flags_unseen))
                .flatten();
            match chip {
                Some(c) => format!(" {title} {c} "),
                None => format!(" {title} "),
            }
        })
        .collect();
    let widths: Vec<u16> = labels.iter().map(|l| width(l)).collect();
    // The open project (V0), right-aligned, only where every tool fits
    // beside it: the tools never give way to it.
    let project = project_label(&state.project.name);
    let project_w = width(&project);
    let avail = if shows_project(state, area.width) {
        let rect = Rect::new(
            area.x.saturating_add(area.width).saturating_sub(project_w),
            area.y,
            project_w,
            1,
        );
        frame.render_widget(
            Paragraph::new(Span::styled(
                project,
                Style::default().fg(theme.text_muted).bg(theme.surface),
            )),
            rect,
        );
        hits.push(rect, HitTarget::Button(Box::new(Action::ProjectOpen)));
        area.width.saturating_sub(project_w)
    } else {
        area.width
    };
    let area = Rect {
        width: avail,
        ..area
    };
    // The strip counts in tab-bar positions, the app in slots. An active
    // slot with no tab has no position: the strip starts at the first tab.
    let active = state.tools.position(state.active).unwrap_or(0);
    let s = strip(&widths, active, area.width);

    let right_edge = area.x.saturating_add(area.width);
    let mut x = area.x;
    if s.overflow {
        if s.first > 0 {
            let rect = Rect::new(x, area.y, MARKER.min(area.width), 1);
            frame.render_widget(Paragraph::new(Span::styled("‹ ", theme.accented())), rect);
            hits.push(rect, HitTarget::Button(Box::new(Action::TabPrev)));
        }
        x = x.saturating_add(MARKER);
    }
    let content_end = if s.overflow {
        right_edge.saturating_sub(MARKER)
    } else {
        right_edge
    };
    let shown = slots.iter().zip(&labels).take(s.last + 1).skip(s.first);
    for (&i, label) in shown {
        let room = content_end.saturating_sub(x);
        if room == 0 {
            break;
        }
        let text = ellipsize(label, room);
        let w = width(&text);
        let warn = state.tools.view(i).is_some_and(|t| t.tab_warn());
        let style = if i == state.active {
            theme.active_tab()
        } else if warn {
            Style::default().fg(theme.warn).bg(theme.surface)
        } else {
            Style::default().fg(theme.text_muted).bg(theme.surface)
        };
        let rect = Rect::new(x, area.y, w, 1);
        frame.render_widget(Paragraph::new(Span::styled(text, style)), rect);
        hits.push(rect, HitTarget::Tab(i));
        x = x.saturating_add(w);
    }
    if s.overflow && s.last + 1 < labels.len() {
        let rect = Rect::new(
            right_edge.saturating_sub(MARKER),
            area.y,
            MARKER.min(area.width),
            1,
        );
        frame.render_widget(Paragraph::new(Span::styled(" ›", theme.accented())), rect);
        hits.push(rect, HitTarget::Button(Box::new(Action::TabNext)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_fits_without_markers() {
        let s = strip(&[5, 5, 5], 1, 15);
        assert_eq!(
            s,
            Strip {
                first: 0,
                last: 2,
                overflow: false
            }
        );
    }

    #[test]
    fn overflow_keeps_the_active_tab_visible() {
        let widths = [10u16; 13];
        for active in 0..13 {
            let s = strip(&widths, active, 40);
            assert!(s.overflow);
            assert!(s.first <= active && active <= s.last, "{active}: {s:?}");
            let used: u16 = (s.first..=s.last).map(|i| widths[i]).sum::<u16>();
            assert!(used <= 40 - 2 * MARKER, "{active}: {s:?}");
        }
        // Grows on both sides of a middle tab.
        let s = strip(&widths, 6, 40);
        assert!(s.first < 6 && s.last > 6, "{s:?}");
    }

    #[test]
    fn one_cell_short_overflows() {
        assert!(!strip(&[5, 5, 5], 1, 15).overflow);
        assert!(strip(&[5, 5, 5], 1, 14).overflow);
    }

    #[test]
    fn degenerate_inputs_do_not_panic() {
        assert!(!strip(&[], 0, 10).overflow);
        let s = strip(&[50], 0, 10);
        assert_eq!((s.first, s.last), (0, 0));
        let s = strip(&[50, 50], 7, 0);
        assert_eq!((s.first, s.last), (1, 1));
        let _ = strip(&[u16::MAX; 20], 3, u16::MAX);
    }
}
