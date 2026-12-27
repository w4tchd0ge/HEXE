//! Drawing the Rerun with changes… form (Q5, mock 4 of
//! `docs/design/lens-shell-additions.md`, `menu-layout.md` §5.1). Pure: reads
//! the form, writes the frame and records the hit regions (every field, each
//! `▾`, each dropdown row and each button).
//!
//! The grid: 62 × 15, centred; ` Rerun scan ` on the top border's left and
//! ` was N of M requests · K issues ` on its right; a blank row, seven field
//! rows (marker, label 17, value), the message row, the foot note, a blank
//! row, the buttons, a blank row.

use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use ratatui::Frame;

use super::form::{calibrate_text, on_off, Field, RerunForm, ScopeState};
use super::tree::Ids;
use crate::action::{Action, ScannerCmd};
use crate::hit::HitTarget;
use crate::theme::Theme;
use crate::tools::lens_tree::Placer;
use crate::tools::RenderCx;
use crate::ui::{ellipsize, width};

/// The form's outer width (mock 4).
pub const FORM_W: u16 = 62;
/// The form's outer height (mock 4).
pub const FORM_H: u16 = 15;
/// Label column (after the 2-cell marker).
const LABEL_W: u16 = 17;
/// Most dropdown rows shown at once.
const PICK_ROWS: usize = 8;

/// The note under the fields.
pub const NOTE: &str = "Changed fields are marked. The first run stays listed.";

/// Draws the form centred in `area`, dimming what is under it.
pub fn render_form(
    f: &RerunForm,
    area: Rect,
    frame: &mut Frame,
    hits: &mut Placer<'_>,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    // Dim the list underneath; a click outside the form lands on the
    // backdrop and does nothing.
    frame
        .buffer_mut()
        .set_style(area, Style::default().fg(theme.border));
    hits.push(area, HitTarget::Backdrop);
    let w = FORM_W.min(area.width);
    // Below 15 rows the note row goes (60x16 keeps it: 14 + border).
    let note = area.height >= FORM_H;
    let h = if note { FORM_H } else { FORM_H - 1 }.min(area.height);
    if w < 40 || h < 12 {
        let msg = "Rerun scan · the window is too small";
        let r = Rect::new(area.x, area.y, area.width, 1.min(area.height));
        frame.render_widget(Paragraph::new(ellipsize(msg, area.width)), r);
        return;
    }
    let rect = Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    );
    frame.render_widget(Clear, rect);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Thick)
        .border_style(Style::default().fg(theme.border_focus))
        .title(Span::styled(" Rerun scan ", theme.accented()))
        .style(Style::default().bg(theme.surface).fg(theme.text));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    hits.push(rect, HitTarget::Overlay);
    // ST5: the form is its dialog node too (the raw region stays: the app
    // finds an open overlay's rectangle from it).
    hits.node(rect, Ids::form(), HitTarget::Overlay);
    // The right-hand caption, one rule cell before the corner.
    let (sent, budget, issues) = f.was;
    let s = if issues == 1 { "" } else { "s" };
    let caption = format!(" was {sent} of {budget} requests · {issues} issue{s} ");
    let cw = width(&caption);
    let title_w = width(" Rerun scan ") + 2;
    if cw + title_w + 2 <= rect.width {
        let x = rect.right().saturating_sub(cw + 2);
        frame.render_widget(
            Paragraph::new(Span::styled(caption, theme.muted())),
            Rect::new(x, rect.y, cw, 1),
        );
    }

    let row = |k: u16| Rect::new(inner.x, inner.y + k, inner.width, 1);
    let plain = theme.glyphs == crate::shell::glyphs::Glyphs::Plain;
    // SC5 §3: the Parameters row after Recipe, only for a check with
    // parameters; the note row gives way so the form keeps its height.
    let fields: Vec<Field> = f
        .tab_order()
        .into_iter()
        .filter(|x| !x.is_button())
        .collect();
    let extra = u16::try_from(fields.len().saturating_sub(7)).unwrap_or(0);
    let note = note && extra == 0;
    for (k, field) in fields.iter().enumerate() {
        let r = row(1 + u16::try_from(k).unwrap_or(0));
        draw_field(f, *field, r, plain, frame, hits, theme);
    }
    // The message row: a refusal, else why Run is off, else a warning.
    let msg = row(8 + extra);
    let message = message(f);
    if let Some((text, style)) = message {
        let text = ellipsize(&format!("  {text}"), msg.width);
        frame.render_widget(Paragraph::new(Span::styled(text, style(theme))), msg);
    }
    let mut next = 9 + extra;
    if note {
        frame.render_widget(
            Paragraph::new(Span::styled(
                ellipsize(&format!("  {NOTE}"), inner.width),
                theme.muted(),
            )),
            row(next),
        );
        next += 1;
    }
    draw_buttons(f, row(next + 1), frame, hits, theme);
    // The open dropdown, over the fields below its own.
    if let Some(p) = &f.picker {
        let k = fields.iter().position(|x| *x == p.field).unwrap_or(0);
        let at = row(1 + u16::try_from(k).unwrap_or(0));
        draw_picker(f, at, area, frame, hits, theme);
    } else if let Some(pf) = &f.params_form {
        // SC5 §3: the params form over the Rerun form.
        crate::ui::scan_params::render_with(theme, pf, area, frame, hits.map);
    } else if f.focus == Field::Target && f.params_form.is_none() {
        let r = row(7 + extra);
        hits.map.text_field(r);
        let x0 = r.x + 2 + LABEL_W;
        let cells = target_layout(f, r.right().saturating_sub(x0)).cells;
        let view = f.target.view(cells);
        frame.set_cursor_position(Position::new(x0 + view.caret, r.y));
    }
}

/// What the message row says, and its style.
/// A style chosen by the theme.
type StyleFn = fn(&Theme) -> Style;

fn message(f: &RerunForm) -> Option<(String, StyleFn)> {
    fn danger(t: &Theme) -> Style {
        Style::default().fg(t.danger)
    }
    fn warn(t: &Theme) -> Style {
        Style::default().fg(t.warn)
    }
    fn muted(t: &Theme) -> Style {
        t.muted()
    }
    if let Some(s) = &f.said {
        return Some((s.clone(), danger));
    }
    if let Some(b) = f.blocker() {
        // The scope state is already on the Target row; say the rest.
        let style: StyleFn = if b == "loading…" { muted } else { danger };
        return Some((b, style));
    }
    if !f.calibrate && f.chosen_check().is_some_and(|c| c.uses_calibration()) {
        return Some((
            "diff and anomaly need calibration · they will not fire".to_owned(),
            warn,
        ));
    }
    None
}

/// One field row: marker, label, value, `▾`, the changed mark.
fn draw_field(
    f: &RerunForm,
    field: Field,
    r: Rect,
    plain: bool,
    frame: &mut Frame,
    hits: &mut Placer<'_>,
    theme: &Theme,
) {
    let focused = f.focus == field && f.picker.is_none();
    let band = if focused {
        theme.selected()
    } else {
        Style::default()
    };
    // UX-03-08 #4 (F-MC-…): a dropdown field is a field of the form, not
    // a label: a click anywhere on its row opens its picker, as Enter does.
    let press = if field.is_dropdown() {
        ScannerCmd::FormOpen(field.index())
    } else {
        ScannerCmd::FormField(field.index())
    };
    hits.node(
        r,
        Ids::field(field),
        HitTarget::Button(Box::new(Action::Scanner(press))),
    );
    let marker = if focused { "▸ " } else { "  " };
    let mut spans = vec![
        Span::styled(marker, theme.base().patch(band)),
        Span::styled(
            format!("{:<w$}", field.label(), w = usize::from(LABEL_W)),
            theme.muted().patch(band),
        ),
    ];
    let loading = f.options.is_none() && field == Field::Point;
    let (value, value_style) = match field {
        Field::Check => {
            let fits = f.chosen_check().is_none_or(|c| c.fits_point(&f.point));
            let style = if f.chosen_check().is_none() || !fits {
                Style::default().fg(theme.danger)
            } else {
                theme.base()
            };
            (f.check_text(), style)
        }
        Field::Point if loading => ("loading…".to_owned(), theme.muted()),
        Field::Point => (RerunForm::point_label(&f.point), theme.base()),
        Field::Recipe => (f.recipe_text(), theme.base()),
        Field::MaxRequests => {
            let style = if f.max_value().is_ok() {
                theme.base()
            } else {
                Style::default().fg(theme.danger)
            };
            (f.max.clone(), style)
        }
        Field::Delay | Field::Jitter => {
            let style = if f.throttle_value().is_ok() {
                theme.base()
            } else {
                Style::default().fg(theme.danger)
            };
            let ms = if field == Field::Delay {
                format!("{} ms", f.delay)
            } else {
                format!("± {} ms", f.jitter)
            };
            (ms, style)
        }
        Field::Calibrate => (calibrate_text(f.calibrate, f.samples), theme.base()),
        Field::SharedCookies => (on_off(f.shared).to_owned(), theme.base()),
        Field::Target => (String::new(), theme.base()),
        Field::Params => (f.params_text(), theme.base()),
        _ => (String::new(), theme.base()),
    };
    let value_x = r.x + 2 + LABEL_W;
    let room = r.right().saturating_sub(value_x);
    // What follows the value: `▾`, the check's own budget, the changed mark.
    let mut tail: Vec<Span> = Vec::new();
    if field == Field::MaxRequests {
        if let (Ok(n), Some(own)) = (
            f.max_value(),
            f.chosen_check().map(|c| c.run_config().max_requests),
        ) {
            if n > own {
                tail.push(Span::styled(
                    format!(" · check says {own}"),
                    theme.muted().patch(band),
                ));
            }
        }
    }
    if field == Field::Check {
        if let Some(c) = f.chosen_check() {
            if !c.fits_point(&f.point) {
                tail.push(Span::styled(
                    format!(" · not for {}", f.point.context.taxonomy()),
                    Style::default().fg(theme.danger).patch(band),
                ));
            }
        }
    }
    if field == Field::Target {
        // QA-1880: the edited text first (what Run sends is what is shown),
        // then its live scope state, then the changed mark; `was <old>` only
        // gets the cells left over.
        draw_target(f, spans, room, band, plain, r, frame, theme);
        return;
    }
    if let Some(was) = f.was_text(field) {
        let mark = if plain { "*" } else { "▎" };
        tail.push(Span::styled("  ", band));
        tail.push(Span::styled(
            mark,
            Style::default().fg(theme.warn).patch(band),
        ));
        tail.push(Span::styled(
            format!(" was {was}"),
            theme.muted().patch(band),
        ));
    }
    let tail_w: u16 = tail.iter().map(|s| width(&s.content)).sum();
    let drop_w: u16 = if field.is_dropdown() { 2 } else { 0 };
    let max = room.saturating_sub(drop_w).saturating_sub(tail_w).max(4);
    let shown = ellipsize(&value, max);
    let vw = width(&shown);
    spans.push(Span::styled(shown, value_style.patch(band)));
    if field.is_dropdown() {
        spans.push(Span::styled(" ▾", theme.muted().patch(band)));
        let x = value_x + vw + 1;
        if x < r.right() {
            hits.node(
                Rect::new(x, r.y, 1, 1),
                Ids::field(field),
                HitTarget::Button(Box::new(Action::Scanner(ScannerCmd::FormOpen(
                    field.index(),
                )))),
            );
        }
    }
    spans.extend(tail);
    frame.render_widget(Paragraph::new(Line::from(spans)).style(band), r);
}

/// The Target row after its label: the edited text, its scope state, the
/// changed mark and as much of `was <old>` as fits (QA-1880).
#[allow(clippy::too_many_arguments)]
fn draw_target(
    f: &RerunForm,
    mut spans: Vec<Span<'static>>,
    room: u16,
    band: Style,
    plain: bool,
    r: Rect,
    frame: &mut Frame,
    theme: &Theme,
) {
    let layout = target_layout(f, room);
    let st = match &f.env.scope {
        ScopeState::Out | ScopeState::Bad(_) => Style::default().fg(theme.danger),
        ScopeState::In | ScopeState::Unknown => theme.muted(),
    };
    let view = f.target.view(layout.cells);
    let shown_w = width(&view.shown);
    spans.push(Span::styled(view.shown, theme.base().patch(band)));
    // Pad a scrolled view to the input's width (its caret cell is the gap's
    // first space), so the state stays put while typing.
    let pad = layout.cells.saturating_sub(1).saturating_sub(shown_w);
    if pad > 0 {
        spans.push(Span::styled(" ".repeat(usize::from(pad)), band));
    }
    if !layout.state.is_empty() {
        spans.push(Span::styled("  ", band));
        spans.push(Span::styled(layout.state, st.patch(band)));
    }
    if let Some(was) = layout.was {
        let mark = if plain { "*" } else { "▎" };
        spans.push(Span::styled("  ", band));
        spans.push(Span::styled(
            mark,
            Style::default().fg(theme.warn).patch(band),
        ));
        if !was.is_empty() {
            spans.push(Span::styled(
                format!(" was {was}"),
                theme.muted().patch(band),
            ));
        }
    }
    frame.render_widget(Paragraph::new(Line::from(spans)).style(band), r);
}

/// How the Target row shares its cells (QA-1880).
struct TargetLayout {
    /// Cells for the editable text (its caret included).
    cells: u16,
    /// The live scope state (`in scope`, `out of scope`, `not a target`).
    state: &'static str,
    /// `Some` when changed: the old value as it fits (empty: only the mark).
    was: Option<String>,
}

/// Fewest cells of the old value worth showing after ` was `.
const MIN_WAS: u16 = 8;

/// Splits `room` cells for the Target row: the edited text wins, then the
/// scope state, then the changed mark, then `was <old>`.
fn target_layout(f: &RerunForm, room: u16) -> TargetLayout {
    let state = match &f.env.scope {
        ScopeState::In => "in scope",
        ScopeState::Out => "out of scope",
        ScopeState::Bad(_) => "not a target",
        ScopeState::Unknown => "",
    };
    let state_w = if state.is_empty() {
        0
    } else {
        width(state) + 2
    };
    let old = f.was_text(Field::Target);
    // `  ▎` is three cells.
    let mark_w: u16 = if old.is_some() { 3 } else { 0 };
    // The text plus a cell for the caret at its end.
    let need = width(f.target.text()).saturating_add(1);
    let cells = need
        .min(room.saturating_sub(state_w).saturating_sub(mark_w))
        .max(1);
    let was = old.map(|old| {
        let left = room
            .saturating_sub(cells)
            .saturating_sub(state_w)
            .saturating_sub(mark_w);
        // ` was ` is five cells.
        let fit = left.saturating_sub(5);
        if fit > 0 && fit >= MIN_WAS.min(width(&old)) {
            ellipsize(&old, fit)
        } else {
            String::new()
        }
    });
    TargetLayout { cells, state, was }
}

/// `[ Run ]  [ Run as it was ]  [ Cancel ]`.
fn draw_buttons(f: &RerunForm, r: Rect, frame: &mut Frame, hits: &mut Placer<'_>, theme: &Theme) {
    let blocked = f.blocker().is_some();
    let mut x = r.x + 2;
    for (k, field) in [Field::Run, Field::RunAsWas, Field::Cancel]
        .into_iter()
        .enumerate()
    {
        let text = field.label();
        let w = width(text).min(r.right().saturating_sub(x));
        if w == 0 {
            break;
        }
        let focused = f.focus == field && f.picker.is_none();
        let style = match field {
            Field::Run if blocked => Style::default().fg(theme.text_disabled),
            Field::Run => theme.button(false, true),
            _ if focused => theme.selected(),
            _ => theme.base(),
        };
        let style = if focused {
            style.add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        } else {
            style
        };
        let rect = Rect::new(x, r.y, w, 1);
        frame.render_widget(Paragraph::new(Span::styled(text, style)), rect);
        hits.node(
            rect,
            Ids::form_button(k),
            HitTarget::ReleaseButton(Box::new(Action::Scanner(ScannerCmd::FormButton(
                u8::try_from(k).unwrap_or(2),
            )))),
        );
        x = x.saturating_add(w).saturating_add(2);
    }
}

/// The open dropdown under its field row.
fn draw_picker(
    f: &RerunForm,
    at: Rect,
    area: Rect,
    frame: &mut Frame,
    hits: &mut Placer<'_>,
    theme: &Theme,
) {
    let Some(p) = &f.picker else {
        return;
    };
    let x = at.x + 1 + LABEL_W;
    let longest = p
        .rows
        .iter()
        .map(|r| width(&r.label))
        .max()
        .unwrap_or(4)
        .clamp(12, 44);
    let w = (longest + 4).min(area.right().saturating_sub(x));
    let shown = p.rows.len().min(PICK_ROWS);
    let room_below = area.bottom().saturating_sub(at.y + 1);
    let h = (u16::try_from(shown).unwrap_or(1) + 2).min(room_below.max(3));
    let y = at.y + 1;
    let rect = Rect::new(x, y, w, h);
    frame.render_widget(Clear, rect);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.border_focus))
        .style(Style::default().bg(theme.surface).fg(theme.text));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    hits.push(rect, HitTarget::Overlay);
    let visible = usize::from(inner.height);
    let first = p.sel.saturating_sub(visible.saturating_sub(1));
    for (i, row) in p.rows.iter().enumerate().skip(first).take(visible) {
        let ry = inner.y + u16::try_from(i - first).unwrap_or(0);
        let r = Rect::new(inner.x, ry, inner.width, 1);
        let style = if i == p.sel {
            theme.selected()
        } else {
            theme.base()
        };
        let marker = if i == p.sel { "▸ " } else { "  " };
        let text = ellipsize(&format!("{marker}{}", row.label), inner.width);
        frame.render_widget(Paragraph::new(Span::styled(text, style)).style(style), r);
        hits.node(
            r,
            Ids::pick(i),
            HitTarget::Button(Box::new(Action::Scanner(ScannerCmd::FormPick(
                u16::try_from(i).unwrap_or(u16::MAX),
            )))),
        );
    }
}
