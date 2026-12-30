//! Dimming the panes that do not have focus (playtest K5, user decision
//! 2026-12-12: "dim the unfocused panes"; `[ui] dim_unfocused`).
//!
//! The focused pane keeps full contrast, its thick rule and its accent
//! title. Every other pane of the active tool is drawn **one step muted**:
//! body text (`text`) becomes `text_muted`, and so does the text of a
//! selected row (which keeps its `selection` band and its `▸`, so the row a
//! pane would act on stays findable). Rules were `border` already. Status,
//! severity, syntax and scope colours are left alone: they carry meaning,
//! and `text_muted` on `bg` (≥ 4.5) and on `selection` (≥ 3.0) are pairs the
//! contrast table already holds for every palette (`theme.md` §4), so a
//! dimmed pane stays readable in the dark and the light themes.
//!
//! **16 colours and no colour:** the muted tokens there are bright black or
//! nothing, and a selection is reverse video; dimming would cost legibility
//! or change nothing. The cue degrades to what the shell already draws: the
//! rule's weight (`━` against `─`), the `▸` and the bold title.
//!
//! It is one pass over the finished cells of the tool's panes, from the hit
//! map the frame recorded: no tool draws differently, and a tool that
//! records no pane for its focus (a view with its own layout) is left
//! undimmed rather than dimmed whole.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use crate::hit::HitMap;
use crate::theme::Theme;
use crate::tools::tab::TabId;

/// True when unfocused panes are dimmed with `theme`: the setting is on
/// and there are enough colours for a muted step.
pub fn applies(theme: &Theme) -> bool {
    theme.dim_unfocused && !theme.reverse_states()
}

/// Dims every pane of `tool` in `buf` but pane `focused`, inside `area`
/// (the tool's body). `hits` is the map of the frame being drawn, before
/// any overlay is recorded.
pub fn dim_unfocused(
    buf: &mut Buffer,
    hits: &HitMap,
    tool: TabId,
    focused: usize,
    area: Rect,
    theme: &Theme,
) {
    if !applies(theme) {
        return;
    }
    let area = area.intersection(*buf.area());
    if area.is_empty() {
        return;
    }
    // Which pane owns each cell: later regions win, as in hit-testing.
    let w = usize::from(area.width);
    let mut owner: Vec<Option<usize>> = vec![None; w * usize::from(area.height)];
    let mut seen_focus = false;
    for (rect, target) in hits.lowered() {
        // A pane, or a row, point or scroll bar recorded in one.
        let pane = match target.pane() {
            Some((t, pane)) if t == tool => Some(pane),
            // A form the tool drew over its panes belongs to none of them.
            _ if matches!(target, crate::hit::HitTarget::Overlay) => None,
            _ => continue,
        };
        seen_focus |= pane == Some(focused);
        let r = rect.intersection(area);
        for y in r.top()..r.bottom() {
            for x in r.left()..r.right() {
                let i = usize::from(y - area.y) * w + usize::from(x - area.x);
                if let Some(slot) = owner.get_mut(i) {
                    *slot = pane;
                }
            }
        }
    }
    // A view that records no pane for the focus draws its own cue.
    if !seen_focus {
        return;
    }
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            let i = usize::from(y - area.y) * w + usize::from(x - area.x);
            let dimmed = matches!(owner.get(i), Some(Some(p)) if *p != focused);
            if !dimmed {
                continue;
            }
            if let Some(cell) = buf.cell_mut((x, y)) {
                let on_selection = cell.bg == theme.selection;
                if on_selection && (cell.fg == theme.text || cell.fg == theme.selection_fg) {
                    // QA K5: a selected row stays at 4.5:1 on its band.
                    cell.fg = theme.selection_dim;
                } else if cell.fg == theme.text {
                    cell.fg = theme.text_muted;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hit::HitTarget;
    use crate::shell::Shell;
    use crate::theme::{Depth, Variant};
    use ratatui::style::Style;

    fn tool() -> TabId {
        crate::tools::ToolId::Proxy.tab()
    }

    /// A form over both panes keeps its full contrast (OPENAPI).
    #[test]
    #[allow(clippy::unwrap_used)]
    fn a_form_over_an_unfocused_pane_is_not_dimmed() {
        let theme = Theme::dark().with_shell(Shell::Lens);
        let (mut buf, mut hits) = frame(&theme);
        hits.push(Rect::new(8, 0, 6, 1), HitTarget::Overlay);
        dim_unfocused(&mut buf, &hits, tool(), 0, Rect::new(0, 0, 20, 3), &theme);
        let fg = |x: u16, y: u16| buf.cell((x, y)).unwrap().fg;
        assert_eq!(fg(10, 0), theme.text);
        assert_eq!(fg(10, 2), theme.selection_dim, "the pane under it still is");
    }

    /// Two panes side by side, each with body text, a muted word, a status
    /// colour and a selected row.
    fn frame(theme: &Theme) -> (Buffer, HitMap) {
        let mut buf = Buffer::empty(Rect::new(0, 0, 20, 3));
        let mut hits = HitMap::new();
        for (pane, x) in [(0usize, 0u16), (1, 10)] {
            let r = Rect::new(x, 0, 10, 3);
            hits.push(r, HitTarget::Pane { tool: tool(), pane });
            buf.set_string(x, 0, "text", Style::default().fg(theme.text));
            buf.set_string(x + 5, 0, "mute", Style::default().fg(theme.text_muted));
            buf.set_string(x, 1, "fail", Style::default().fg(theme.danger));
            buf.set_string(x, 2, "▸ row", theme.selected());
        }
        (buf, hits)
    }

    fn fg(buf: &Buffer, x: u16, y: u16) -> ratatui::style::Color {
        buf.cell((x, y))
            .map_or(ratatui::style::Color::Reset, |c| c.fg)
    }

    #[test]
    fn the_unfocused_pane_is_one_step_muted_and_the_focused_one_untouched() {
        let theme = Theme::dark().with_shell(Shell::Lens);
        let (mut buf, hits) = frame(&theme);
        let before = buf.clone();
        dim_unfocused(&mut buf, &hits, tool(), 0, Rect::new(0, 0, 20, 3), &theme);
        // Pane 0 (focused): every cell as drawn.
        for y in 0..3 {
            for x in 0..10 {
                assert_eq!(buf.cell((x, y)), before.cell((x, y)), "{x},{y}");
            }
        }
        // Pane 1: body text muted, the muted word and the status as drawn.
        assert_eq!(fg(&buf, 10, 0), theme.text_muted);
        assert_eq!(fg(&buf, 15, 0), theme.text_muted);
        assert_eq!(fg(&buf, 10, 1), theme.danger, "status colours stay");
        // The selected row keeps its band and its marker, its text the
        // dimmed step that still reads on the band.
        let row = buf.cell((10, 2)).cloned().unwrap_or_default();
        assert_eq!(row.bg, theme.selection);
        assert_eq!(row.fg, theme.selection_dim);
        assert_eq!(row.symbol(), "▸");
    }

    /// QA K5 (QA-2958): the text of an unfocused selected row reads at
    /// 4.5:1 or better on its band, dark and light, at both depths that dim.
    #[test]
    fn an_unfocused_selected_row_keeps_four_point_five_to_one() {
        use crate::theme::color::{contrast, xterm_rgb, Rgb};
        let rgb = |c: ratatui::style::Color| match c {
            ratatui::style::Color::Rgb(r, g, b) => Rgb(r, g, b),
            ratatui::style::Color::Indexed(i) => xterm_rgb(i),
            other => panic!("not a dimming colour: {other:?}"),
        };
        for variant in [Variant::Dark, Variant::Light] {
            for depth in [Depth::TrueColor, Depth::C256] {
                let theme = Theme::builtin(variant, depth).with_shell(Shell::Lens);
                assert!(applies(&theme));
                let (mut buf, hits) = frame(&theme);
                dim_unfocused(&mut buf, &hits, tool(), 0, Rect::new(0, 0, 20, 3), &theme);
                let row = buf.cell((12, 2)).cloned().unwrap_or_default();
                let ratio = contrast(rgb(row.fg), rgb(row.bg));
                assert!(ratio >= 4.5, "{variant:?} {depth:?}: {ratio:.2}");
            }
        }
    }

    #[test]
    fn off_by_setting_or_colour_depth() {
        let area = Rect::new(0, 0, 20, 3);
        let lens = Theme::dark().with_shell(Shell::Lens);
        let mut off = lens;
        off.dim_unfocused = false;
        let c16 = Theme::builtin(Variant::Dark, Depth::C16).with_shell(Shell::Lens);
        let none = Theme::builtin(Variant::Dark, Depth::None).with_shell(Shell::Lens);
        for theme in [off, c16, none] {
            assert!(!applies(&theme));
            let (mut buf, hits) = frame(&theme);
            let before = buf.clone();
            dim_unfocused(&mut buf, &hits, tool(), 0, area, &theme);
            assert_eq!(buf, before, "{:?} {:?}", theme.shell, theme.depth());
        }
        assert!(applies(&lens));
        assert!(applies(&Theme::light().with_shell(Shell::Lens)));
    }

    #[test]
    fn a_view_with_no_pane_for_the_focus_is_left_alone() {
        let theme = Theme::dark().with_shell(Shell::Lens);
        let (mut buf, hits) = frame(&theme);
        let before = buf.clone();
        dim_unfocused(&mut buf, &hits, tool(), 7, Rect::new(0, 0, 20, 3), &theme);
        assert_eq!(buf, before);
    }

    #[test]
    fn another_tools_panes_and_cells_outside_the_area_are_left_alone() {
        let theme = Theme::dark().with_shell(Shell::Lens);
        let (mut buf, mut hits) = frame(&theme);
        let other = crate::tools::ToolId::Recast.tab();
        hits.push(
            Rect::new(0, 0, 20, 3),
            HitTarget::Pane {
                tool: other,
                pane: 3,
            },
        );
        dim_unfocused(&mut buf, &hits, tool(), 0, Rect::new(0, 0, 20, 1), &theme);
        assert_eq!(fg(&buf, 10, 0), theme.text_muted, "row 0 is in the area");
        let row = buf.cell((10, 2)).cloned().unwrap_or_default();
        assert_eq!(row.fg, theme.selection_fg, "row 2 is outside it");
    }

    /// The pairs a dimmed pane draws are in the contrast table (theme.md
    /// §4), so every palette keeps a dimmed pane readable.
    #[test]
    fn the_dimmed_pairs_are_contrast_checked_for_every_palette() {
        use crate::theme::Tok;
        let checks = crate::theme::contrast_checks();
        let has = |fg: Tok, bg: Tok, min: f64| {
            checks
                .iter()
                .any(|c| c.fg == fg && c.bg == bg && c.min >= min)
        };
        assert!(has(Tok::TextMuted, Tok::Bg, 4.5));
        assert!(has(Tok::TextMuted, Tok::Selection, 3.0));
    }
}
