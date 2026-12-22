//! The top bar's panel (F11/F15, `docs/ux/shell.md` "The top bar panel"):
//! how many rows the shell gives the stats bar, and what is painted around
//! its entries. The entries themselves are [`super::stats_bar`]'s.
//!
//! ```text
//! 40 rows and up   ▄▄▄▄▄▄▄▄▄▄▄   half a row of air, then the band
//!                   entries
//!                  ▀▀▀▀▀▀▀▀▀▀▀   the band's end, then half a row of air
//! 30 to 39 rows     entries
//!                  ▀▀▀▀▀▀▀▀▀▀▀
//! under 30          entries      underlined across the whole row
//! ```
//!
//! The band is `surface_raised`. In 16 colours and without colour there is
//! no band: the panel ends in a `─` rule instead. In plain glyphs with
//! colours the edge rows are whole rows of band.
//!
//! Everything that must know where the panel is reads [`rows`] (a pure
//! function of the screen's height) or, in a drawn frame, the note
//! [`paint`] leaves ([`of`]).

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use super::glyphs::{Glyph, Glyphs, PANEL_BOTTOM, PANEL_TOP};
use crate::hit::{HitMap, LayoutNote};
use crate::theme::Theme;

/// The [`crate::ui::SCREEN_NOTE`] slot carrying the panel's rect.
pub const PANEL_SLOT: usize = 19;
/// Screen height from which the panel has its lower air (two rows).
const TWO_ROWS_FROM: u16 = 30;
/// Screen height from which it has air above too (three rows).
const THREE_ROWS_FROM: u16 = 40;

/// Rows the panel takes on a screen `height` rows high.
pub fn rows(height: u16) -> u16 {
    1 + u16::from(height >= TWO_ROWS_FROM) + u16::from(height >= THREE_ROWS_FROM)
}

/// The row of `panel` its entries are drawn on.
pub fn entry_row(panel: Rect) -> Rect {
    Rect {
        y: panel.y.saturating_add(u16::from(panel.height >= 3)),
        height: panel.height.min(1),
        ..panel
    }
}

/// The last row of `panel`: its lower edge (the entries' row when it is the
/// only one).
pub fn edge_row(panel: Rect) -> Rect {
    Rect {
        y: panel.bottom().saturating_sub(1).max(panel.y),
        height: panel.height.min(1),
        ..panel
    }
}

/// The part of `screen` an overlay is placed in: its first row is the
/// panel's last one, so "keep clear of the first row" means "stay below the
/// panel" at every height.
pub fn overlay_area(screen: Rect) -> Rect {
    let above = rows(screen.height).saturating_sub(1).min(screen.height);
    Rect {
        y: screen.y.saturating_add(above),
        height: screen.height - above,
        ..screen
    }
}

/// The panel of the frame `hits` was recorded in; `None` when it drew none
/// (the startup prompt, a terminal that is too small).
pub fn of(hits: &HitMap) -> Option<Rect> {
    hits.notes_for(crate::ui::SCREEN_NOTE)
        .find_map(|(slot, n)| match n {
            LayoutNote::Area(r) if slot == PANEL_SLOT => Some(r),
            _ => None,
        })
}

/// Paints `panel` without its entries and notes where it is. Pure.
pub fn paint(panel: Rect, buf: &mut Buffer, hits: &mut HitMap, theme: &Theme) {
    let panel = panel.intersection(buf.area);
    hits.note(crate::ui::SCREEN_NOTE, PANEL_SLOT, LayoutNote::Area(panel));
    buf.set_style(entry_row(panel), row_style(theme, panel.height));
    paint_edges(panel, buf, theme);
}

/// The style of the entries' row of a panel `height` rows high. On a panel
/// of one row the whole row is underlined: the only separation that needs
/// no further row and no colour.
pub fn row_style(theme: &Theme, height: u16) -> Style {
    let style = Style::default().bg(theme.surface_raised).fg(theme.text);
    if height > 1 {
        return style;
    }
    let style = style.add_modifier(Modifier::UNDERLINED);
    if theme.reverse_states() {
        style
    } else {
        style.underline_color(theme.text_disabled)
    }
}

/// Paints the rows of `panel` around its entries' row. A backdrop dims
/// foregrounds, and the band's half rows are foreground: it calls this again
/// ([`repaint_edges`]).
fn paint_edges(panel: Rect, buf: &mut Buffer, theme: &Theme) {
    let row = entry_row(panel).y;
    let band = theme.surface_raised;
    for y in panel.top()..panel.bottom() {
        if y == row {
            continue;
        }
        let air = Style::default().fg(band).bg(theme.bg);
        let (symbol, style) = match (theme.reverse_states(), theme.glyphs, y < row) {
            // No band to draw: air above, a rule below.
            (true, _, true) => (" ", theme.base()),
            (true, glyphs, false) => (glyphs.glyph(Glyph::Rule), theme.base().fg(theme.border)),
            (false, Glyphs::Plain, _) => (" ", Style::default().fg(theme.text).bg(band)),
            (false, Glyphs::Unicode, true) => (PANEL_TOP, air),
            (false, Glyphs::Unicode, false) => (PANEL_BOTTOM, air),
        };
        for x in panel.left()..panel.right() {
            if let Some(c) = buf.cell_mut((x, y)) {
                c.reset();
                c.set_symbol(symbol).set_style(style);
            }
        }
    }
}

/// After a backdrop has dimmed the frame of `hits`: the panel's edges in
/// their own colours again, or the underline of a one-row panel.
pub fn repaint_edges(hits: &HitMap, buf: &mut Buffer, theme: &Theme) {
    let Some(panel) = of(hits) else {
        return;
    };
    if panel.height == 1 {
        buf.set_style(panel, Style::default().add_modifier(Modifier::UNDERLINED));
    } else if !theme.reverse_states() {
        paint_edges(panel, buf, theme);
    }
}

/// Lights `rect`, an entry of `panel` under the pointer, over all the
/// panel's rows. The band is already as light as the `hover` token, so the
/// step up is `selection`; without colours the entry's row is underlined,
/// or bold where the whole row is underlined already.
pub fn paint_hover(panel: Rect, rect: Rect, buf: &mut Buffer, theme: &Theme) {
    let row = entry_row(panel).y;
    let rect = rect.intersection(panel).intersection(buf.area);
    for p in rect.positions() {
        let Some(cell) = buf.cell_mut(p) else {
            continue;
        };
        if theme.reverse_states() {
            if p.y == row {
                let how = if panel.height > 1 {
                    Modifier::UNDERLINED
                } else {
                    Modifier::BOLD
                };
                cell.set_style(Style::default().add_modifier(how));
            }
        } else if cell.bg == theme.surface_raised {
            cell.set_bg(theme.selection);
        } else if cell.fg == theme.surface_raised {
            cell.set_fg(theme.selection);
        }
    }
}

#[cfg(test)]
#[path = "top_panel_tests.rs"]
mod tests;
