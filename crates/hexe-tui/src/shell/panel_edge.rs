//! The left panel's right edge (`docs/ux/shell.md` L10 "The edge"): the
//! drag that sets the panel's width, and the button in its middle that
//! collapses the panel or brings it back.
//!
//! The edge is the `│` right of the panel. While the panel is collapsed it
//! is the screen's first column, so the button never goes away. Its press is
//! a [`HitTarget::PaneGutter`] of the shell's own boundaries ([`EDGE`],
//! [`BUTTON`]): a press that moves is a resize wherever on the edge it
//! starts, a press that does not is the button's click
//! ([`HitTarget::tap`]).
//!
//! The button takes no cell but the edge's own. Under the pointer it keeps
//! its size and turns the theme's accent colour ([`look`]).

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;

use super::glyphs::Glyph;
use super::levels;
use super::quick_menu::ShellCmd;
use crate::action::{Action, MouseAt};
use crate::app::AppState;
use crate::hit::{HitMap, HitTarget};
use crate::theme::Theme;

/// The boundary number of the edge itself (no split of a tool has it).
pub const EDGE: usize = usize::MAX;
/// The boundary number of the edge under the button.
pub const BUTTON: usize = usize::MAX - 1;
/// Who the edge's gutter belongs to: the shell, no tab (slots count up from
/// zero and are never reused, so none reaches this one).
const SHELL: crate::tools::tab::TabId = crate::tools::tab::TabId(u32::MAX);
/// Cells one keyboard step moves the edge.
const STEP: i32 = 3;

/// The button's rows, in the middle of the edge.
const ROWS: u16 = 3;

/// How the button looks: its arrow, which points where the panel goes, and
/// the style of its cells. Without colours a gap in the line shows it, and
/// reverse video the pointer on it.
fn look(hovered: bool, collapsed: bool, theme: &Theme) -> (&'static str, Style) {
    let arrow = theme.glyphs.glyph(if collapsed {
        Glyph::MoreRight
    } else {
        Glyph::MoreLeft
    });
    let style = if hovered {
        theme.active_tab()
    } else if theme.reverse_states() {
        Style::default().fg(theme.text)
    } else {
        theme.selected()
    };
    (arrow, style)
}

/// Where the edge is: its column and rows, and whether the panel is
/// collapsed behind it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Edge {
    /// The edge's cells (one column).
    pub rect: Rect,
    /// The panel is collapsed.
    pub collapsed: bool,
}

impl Edge {
    /// The button's cells.
    fn button(&self) -> Rect {
        let r = self.rect;
        let h = ROWS.min(r.height);
        Rect::new(r.x, r.y + (r.height - h) / 2, r.width, h)
    }
}

/// Draws `edge`, a `│` with the button in its middle, and records its
/// presses.
pub fn render(edge: Edge, hovered: bool, buf: &mut Buffer, hits: &mut HitMap, theme: &Theme) {
    if edge.rect.is_empty() {
        return;
    }
    let gutter = |boundary| HitTarget::PaneGutter {
        tool: SHELL,
        boundary,
    };
    super::draw_edge(buf, edge.rect, theme);
    hits.push(edge.rect, gutter(EDGE));
    let at = edge.button().intersection(buf.area);
    let (arrow, style) = look(hovered, edge.collapsed, theme);
    for y in at.top()..at.bottom() {
        for x in at.left()..at.right() {
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.reset();
                cell.set_style(theme.base().patch(style));
            }
        }
    }
    let middle = (at.x + at.width / 2, at.y + at.height / 2);
    if let Some(cell) = buf.cell_mut(middle) {
        cell.set_symbol(arrow);
    }
    hits.push(at, gutter(BUTTON));
    hits.place(at, button_id(), crate::ui::roles::Part::Body);
}

/// The button's node, `#panel-button`.
pub fn button_id() -> hexe_core::tree::NodeId {
    hexe_core::tree::NodeId::root(&crate::dispatch::root_key())
        .child(&hexe_core::tree::NodeKey::slot("panel-button"))
}

/// A drag of the edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EdgeDrag {
    /// The press cell it started from.
    origin: (u16, u16),
    /// The panel's width then (0: collapsed).
    base: u16,
}

impl AppState {
    /// The panel's columns with its edge at a terminal `width`: 0 where
    /// there is no panel, 1 while it is collapsed.
    pub fn panel_cols(&self, width: u16) -> u16 {
        if self.rail_shown_at(width) {
            self.rail_cols(width)
        } else {
            u16::from(width >= levels::RAIL_FROM)
        }
    }

    /// The pointer is on the button.
    pub fn edge_hovered(&self) -> bool {
        let on = |t: &HitTarget| t.gutter().is_some_and(|(_, b)| b == BUTTON);
        self.pointer
            .as_ref()
            .and_then(|p| p.region.as_ref())
            .is_some_and(|r| on(&r.target))
            && self.overlay.is_none()
    }

    /// One event of a drag of the edge: the width follows the pointer from
    /// where the drag began. Pulling a collapsed panel's edge brings the
    /// panel back.
    pub(crate) fn drag_edge(&mut self, from: &MouseAt, to: &MouseAt, end: bool) {
        let Some(screen) = self.screen.map(|r| r.width) else {
            return;
        };
        // It follows the pointer: no motion of its own.
        self.eyecandy.hold(crate::eyecandy::motion::Thing::Panel);
        let origin = (from.column, from.row);
        let base = match self.rail.drag {
            Some(d) if d.origin == origin => d.base,
            _ if self.rail_shown_at(screen) => self.rail_width_at(screen),
            _ => 0,
        };
        self.rail.drag = (!end).then_some(EdgeDrag { origin, base });
        let want = i32::from(base) + i32::from(to.column) - i32::from(from.column);
        if self.rail.hidden && want >= i32::from(levels::RAIL_MIN / 2) {
            self.rail.hidden = false;
        }
        if !self.rail.hidden {
            self.set_rail_width(want, screen);
        }
        if end {
            self.save_rail_layout();
        }
        self.dirty = true;
    }

    /// Makes the panel `want` cells wide on a terminal of `screen` columns.
    /// A width that draws as the one shown leaves the saved one alone (a
    /// wide panel on a narrow terminal keeps its width for later).
    fn set_rail_width(&mut self, want: i32, screen: u16) {
        let want = u16::try_from(want.max(0)).unwrap_or(u16::MAX);
        let new = levels::rail_width(screen, Some(want));
        if new != self.rail_width_at(screen) {
            self.rail.width = Some(new);
        }
    }

    /// The panel's width, without its edge, at a terminal of `screen`
    /// columns.
    fn rail_width_at(&self, screen: u16) -> u16 {
        levels::rail_width(screen, self.rail.width)
    }

    /// `shell.rail_wider` / `shell.rail_narrower` / `shell.rail_width_reset`,
    /// and the pane grow and shrink keys while the panel has the keys.
    pub(crate) fn resize_rail(&mut self, cmd: ShellCmd) {
        let screen = self.screen.map_or(0, |r| r.width);
        if !self.rail_shown_at(screen) {
            self.toast(self.no_rail_reason(), crate::toast::ToastLevel::Info);
            return;
        }
        let now = self.rail_width_at(screen);
        match cmd {
            ShellCmd::RailWider => self.set_rail_width(i32::from(now) + STEP, screen),
            ShellCmd::RailNarrower => self.set_rail_width(i32::from(now) - STEP, screen),
            _ => self.rail.width = None,
        }
        if self.rail_width_at(screen) == now && cmd != ShellCmd::RailWidthReset {
            self.toast(
                format!("The left panel stays at {now} columns here"),
                crate::toast::ToastLevel::Info,
            );
            return;
        }
        self.save_rail_layout();
        self.dirty = true;
    }

    /// Why no panel is drawn: hidden, or the terminal is too narrow.
    pub(crate) fn no_rail_reason(&self) -> String {
        if self.rail.hidden {
            "The left panel is collapsed".to_owned()
        } else {
            format!("The left panel shows from {} columns", levels::RAIL_FROM)
        }
    }

    /// The panel's own page or places have the keys.
    pub(crate) fn panel_has_keys(&self) -> bool {
        self.rail_focused()
            || (self.rail_shown()
                && super::tree::side_nodes(self).is_some_and(|side| {
                    fn focused(n: &hexe_core::tree::NodeSpec) -> bool {
                        n.state.contains(hexe_core::tree::NodeState::FOCUSED)
                            || n.children.iter().any(focused)
                    }
                    side.nodes.iter().any(focused)
                }))
    }
}

/// The action of a press on the button that did not move.
pub fn tap() -> Action {
    Action::Shell(ShellCmd::RailToggle)
}

#[cfg(test)]
#[path = "panel_edge_tests.rs"]
mod tests;
