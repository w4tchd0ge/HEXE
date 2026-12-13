//! Drawing the "port in use" dialog (playtest C1, [`PortPrompt`], spec
//! `docs/ux/proxy-port.md`): a centred modal 58 cells wide at most, the
//! frame and title every overlay has, the screen behind dimmed. Pure:
//! every control is a click target carrying a [`PortCmd`].

use ratatui::layout::{Position, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use ratatui::Frame;

use crate::action::Action;
use crate::app::AppState;
use crate::hit::{HitMap, HitTarget};
use crate::port_prompt::{PortCmd, PortPrompt, Stop};
use crate::ui::{ellipsize, width};

/// Widest the dialog gets.
pub const MAX_WIDTH: u16 = 58;
/// Its height: six body rows and the frame.
pub const HEIGHT: u16 = 9;
/// Cells of the port field (five digits and the caret).
const FIELD: u16 = 7;
/// `[ Use this port ]`.
pub const USE: &str = "[ Use this port ]";
/// `[ Keep stopped ]`.
pub const KEEP: &str = "[ Keep stopped ]";
/// The checkbox: what it does, not the config key it writes (`[proxy]
/// listen`, named in `docs/CONFIG.md` and in the spec).
pub const SAVE_LABEL: &str = "Remember this port for next time";

fn put(frame: &mut Frame, r: Rect, text: &str, style: Style) {
    frame.render_widget(
        Paragraph::new(Span::styled(ellipsize(text, r.width), style)),
        r,
    );
}

/// Draws `p` and records its click targets.
pub fn render(state: &AppState, p: &PortPrompt, area: Rect, frame: &mut Frame, hits: &mut HitMap) {
    let theme = &state.theme;
    let w = area.width.saturating_sub(4).min(MAX_WIDTH);
    let h = HEIGHT.min(area.height);
    let rect = Rect::new(
        area.x + area.width.saturating_sub(w) / 2,
        area.y + area.height.saturating_sub(h) / 2,
        w,
        h,
    );
    frame.render_widget(Clear, rect);
    let title = ellipsize(&p.title(), rect.width.saturating_sub(4));
    let block = super::overlay::overlay_block(state, &title);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    hits.push(rect, HitTarget::Overlay);
    if inner.height < 6 || inner.width < 24 {
        return;
    }
    let row = |i: u16| {
        Rect::new(
            inner.x.saturating_add(1),
            inner.y.saturating_add(i),
            inner.width.saturating_sub(2),
            1,
        )
    };
    put(
        frame,
        row(0),
        "The proxy is stopped. Pick another port:",
        Style::default().fg(theme.text),
    );

    // The port field, and the address it is on.
    let r = row(1);
    let label = "Port ";
    let lw = width(label);
    put(frame, r, label, theme.muted());
    let field = Rect::new(
        r.x.saturating_add(lw),
        r.y,
        FIELD.min(r.width.saturating_sub(lw)),
        1,
    );
    let focused = p.focus == Stop::Port && p.trying.is_none();
    let field_style = if focused {
        theme.selected()
    } else {
        Style::default().fg(theme.text).bg(theme.surface_raised)
    };
    let text = format!(
        "{:<cells$}",
        p.input.text(),
        cells = usize::from(field.width)
    );
    put(frame, field, &text, field_style);
    hits.push(
        field,
        HitTarget::Button(Box::new(Action::PortPrompt(PortCmd::Focus(Stop::Port)))),
    );
    if focused {
        let caret = u16::try_from(p.input.caret())
            .unwrap_or(u16::MAX)
            .min(field.width.saturating_sub(1));
        frame.set_cursor_position(Position::new(field.x.saturating_add(caret), field.y));
    }
    let on = format!("on {}", p.failed.ip());
    let ox = field.right().saturating_add(2);
    if ox < r.right() {
        put(
            frame,
            Rect::new(ox, r.y, r.right() - ox, 1),
            &on,
            theme.muted(),
        );
    }

    // What the last try or entry came to.
    if let Some(port) = p.trying {
        put(
            frame,
            row(2),
            &format!("Starting the proxy on port {port}…"),
            theme.muted(),
        );
    } else if let Some(e) = &p.error {
        put(frame, row(2), e, theme.status(crate::theme::Status::Danger));
    }

    // The save checkbox.
    let r = row(3);
    let (mark, words, style) = if !p.can_save {
        (
            "[ ]",
            "Not saved · no config file to write to",
            theme.muted(),
        )
    } else {
        let st = if p.focus == Stop::Save {
            theme.selected()
        } else {
            Style::default().fg(theme.text)
        };
        (if p.save { "[x]" } else { "[ ]" }, SAVE_LABEL, st)
    };
    let line = format!("{mark} {words}");
    let cw = width(&line).min(r.width);
    put(frame, Rect::new(r.x, r.y, cw, 1), &line, style);
    if p.can_save {
        hits.push(
            Rect::new(r.x, r.y, cw, 1),
            HitTarget::Button(Box::new(Action::PortPrompt(PortCmd::ToggleSave))),
        );
    }

    // The buttons: Use is the default (Enter from the field runs it).
    let r = row(5);
    let use_on = p.focus != Stop::Keep;
    let uw = width(USE).min(r.width);
    let use_rect = Rect::new(r.x, r.y, uw, 1);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(USE, theme.button(false, use_on)))),
        use_rect,
    );
    hits.push(
        use_rect,
        HitTarget::ReleaseButton(Box::new(Action::PortPrompt(PortCmd::Use))),
    );
    let kx = use_rect.right().saturating_add(2);
    let kw = width(KEEP).min(r.right().saturating_sub(kx));
    if kw > 0 {
        let keep_rect = Rect::new(kx, r.y, kw, 1);
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                KEEP,
                theme.button(false, p.focus == Stop::Keep),
            ))),
            keep_rect,
        );
        hits.push(
            keep_rect,
            HitTarget::ReleaseButton(Box::new(Action::PortPrompt(PortCmd::Keep))),
        );
    }
}
