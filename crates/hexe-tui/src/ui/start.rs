//! The startup prompt's screen (`[startup] mode = "prompt"`,
//! `docs/ux/projects.md` §11 and §12): the HEXE sign, the project picker
//! under it and the authorised-use line at the bottom. Pure, like
//! [`super::render`]: the moving sign ([`Sign`]) is state the prompt's
//! loop advances; this only draws it.

use ratatui::buffer::Cell;
use ratatui::layout::{Alignment, Position, Rect};
use ratatui::text::Line;
use ratatui::widgets::{Block, Paragraph};
use ratatui::Frame;

use super::roles::Part;
use super::{ellipsize, overlay, SCREEN_NOTE};
use crate::app::{AppState, Overlay};
use crate::hit::{HitMap, HitTarget};
use crate::project_picker::ProjectPicker;
use crate::startup::sign::{self, art, Geom, Sign, Val, SH, SW};
use crate::theme::sign::Kit;

/// Rows the compact layout's letters take, with the row above them.
const COMPACT_TOP: u16 = 1;
/// The smallest screen the compact layout (the letters, then the list)
/// is drawn on.
const COMPACT_MIN: (u16, u16) = (40, 16);

/// How the startup screen is laid out for a screen size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartLayout {
    /// The whole sign over the picker.
    Full(Geom),
    /// Only the letters over the picker; the picker's box.
    Compact(Rect),
    /// A title line and the picker, as small screens always had it.
    Tiny,
}

fn picker(state: &AppState) -> Option<&ProjectPicker> {
    match &state.overlay {
        Some(Overlay::Projects(p)) => Some(p),
        _ => None,
    }
}

/// The layout of the startup screen on `area`.
pub fn start_layout(state: &AppState, area: Rect) -> StartLayout {
    let Some(p) = picker(state) else {
        return StartLayout::Tiny;
    };
    let (pw, ph) = overlay::projects_size(state, p, area);
    let (w, h) = (area.width, area.height);
    if w >= Geom::MIN.0 && h >= Geom::MIN.1 {
        // The list keeps the last row free for the authorised-use line.
        let top = Geom::new(w, h, pw, ph).map_or(0, |g| g.top);
        let room = h.saturating_sub(top + SH + 1);
        if let Some(g) = Geom::new(w, h, pw, ph.min(room)) {
            return StartLayout::Full(g);
        }
    }
    if w >= COMPACT_MIN.0 && h >= COMPACT_MIN.1 {
        let y = COMPACT_TOP + art::BODY as u16 + 1;
        let pw = pw.min(w);
        return StartLayout::Compact(Rect::new(
            area.x + (w - pw) / 2,
            area.y + y,
            pw,
            ph.min(h.saturating_sub(y + 1)),
        ));
    }
    StartLayout::Tiny
}

/// The moving sign's layout on `area`; `None` when the screen is too
/// small for the sign and the list.
pub fn start_geom(state: &AppState, area: Rect) -> Option<Geom> {
    match start_layout(state, area) {
        StartLayout::Full(g) => Some(g),
        _ => None,
    }
}

fn floor_rect(g: &Geom) -> Rect {
    let (x0, y0, x1, y1) = g.floor;
    Rect::new(x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0))
}

/// Draws the startup prompt: the sign (moving with `sign`, else still),
/// the authorised-use line at the bottom and the project picker
/// ([`AppState::overlay`]).
pub fn render_startup(state: &AppState, sign: Option<&Sign>, frame: &mut Frame) -> HitMap {
    let mut hits = HitMap::new();
    let area = frame.area();
    hits.note(SCREEN_NOTE, 0, crate::hit::LayoutNote::Area(area));
    frame.render_widget(Block::default().style(state.theme.base()), area);
    let line = |y: u16| Rect {
        y: area.y.saturating_add(y),
        height: 1,
        ..area
    };
    let layout = start_layout(state, area);
    if area.height >= 3 {
        if layout == StartLayout::Tiny {
            frame.render_widget(
                Paragraph::new(Line::styled(
                    ellipsize("hexe · HTTP EXploitation Engine", area.width),
                    state.theme.accented(),
                ))
                .alignment(Alignment::Center),
                line(1),
            );
        }
        frame.render_widget(
            Paragraph::new(Line::styled(
                ellipsize(
                    "Only test systems you own or are authorised to test",
                    area.width,
                ),
                state.theme.muted(),
            ))
            .alignment(Alignment::Center),
            line(area.height - 1),
        );
    }
    let Some(p) = picker(state) else {
        return hits;
    };
    match layout {
        StartLayout::Tiny => {
            if let Some(o) = &state.overlay {
                overlay::render(state, o, area, frame, &mut hits);
            }
        }
        StartLayout::Compact(rect) => {
            hits.push(area, HitTarget::Backdrop);
            let kit = Kit::new(&state.theme);
            let x = area.x + (area.width.saturating_sub(art::W as u16)) / 2;
            sign::still(
                &kit,
                frame.buffer_mut(),
                Position::new(x, area.y + COMPACT_TOP),
                false,
            );
            overlay::draw_projects(state, p, rect, true, frame, &mut hits);
        }
        StartLayout::Full(g) => {
            hits.push(area, HitTarget::Backdrop);
            // The moving sign, when it was laid out for this screen.
            match sign.filter(|s| s.geom() == g) {
                Some(sign) => {
                    sign.render(frame.buffer_mut(), area);
                    hits.place_node(sign.rect(), crate::startup::sign_node(), Part::Body, None);
                    slide(state, p, sign, area, frame, &mut hits);
                }
                None => {
                    let kit = Kit::new(&state.theme);
                    let at = Position::new(g.sx, g.top);
                    sign::still(&kit, frame.buffer_mut(), at, true);
                    hits.place_node(
                        Rect::new(g.sx, g.top, SW, SH),
                        crate::startup::sign_node(),
                        Part::Body,
                        None,
                    );
                    overlay::draw_projects(state, p, floor_rect(&g), true, frame, &mut hits);
                }
            }
        }
    }
    hits
}

/// The picker sliding out from under the sign: its lower rows first,
/// glued to the sign's lower edge. Fully out, it is drawn as ever (with
/// its caret and its hit regions).
fn slide(
    state: &AppState,
    p: &ProjectPicker,
    sign: &Sign,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
) {
    let rect = floor_rect(&sign.geom());
    if sign.picker_out() {
        overlay::draw_projects(state, p, rect, true, frame, hits);
        return;
    }
    let shown = (f32::from(rect.height) * sign.val(Val::Picker)).round() as u16;
    let shown = shown.min(rect.height);
    if shown == 0 || rect.is_empty() {
        return;
    }
    let grab = |frame: &mut Frame| -> Vec<Cell> {
        let buf = frame.buffer_mut();
        rect.positions().map(|at| buf[at].clone()).collect()
    };
    let under = grab(frame);
    let mut scratch = HitMap::new();
    overlay::draw_projects(state, p, rect, false, frame, &mut scratch);
    let drawn = grab(frame);
    let buf = frame.buffer_mut();
    for (at, cell) in rect.positions().zip(under) {
        buf[at] = cell;
    }
    let top = sign.rect().bottom();
    let last = area.bottom().saturating_sub(1);
    let w = usize::from(rect.width);
    for r in 0..shown {
        let y = top.saturating_add(r);
        if y >= last {
            break;
        }
        let from = usize::from(rect.height - shown + r) * w;
        for (dx, cell) in drawn[from..from + w].iter().enumerate() {
            let x = rect.x.saturating_add(u16::try_from(dx).unwrap_or(u16::MAX));
            if let Some(dst) = buf.cell_mut(Position::new(x, y)) {
                *dst = cell.clone();
            }
        }
    }
}
