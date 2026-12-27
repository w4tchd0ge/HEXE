//! Drawing the scan params form (SC5, [`ParamsForm`],
//! `docs/ux/scanner-params.md` §2.2): a centred modal 62 cells wide (the
//! screen minus 4 below that), `surface` with the `border_focus` frame and
//! the bold accent title every overlay has. One row per field (label,
//! value, the default as a muted placeholder), a `danger` row under a field
//! with a problem (`!` first, so `none` loses nothing), the target and its
//! scope state, then `[ Scan ]` `[ Defaults ]` `[ Cancel ]`. Every value is
//! drawn through the escape model; a `secret` one as `•••`. Pure: every
//! control is a click target carrying a [`ParamsClick`].

use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use ratatui::Frame;

use crate::action::Action;
use crate::app::AppState;
use crate::hit::{HitMap, HitTarget};
use crate::scan_params::{Focus, ParamsClick, ParamsForm, VISIBLE_FIELDS};
use crate::tools::proxy::columns;
use crate::ui::escape::escaped_text;

/// The form's width (spec §2.2).
pub const WIDTH: u16 = 62;

/// Columns of the label column.
const LABEL_COLS: u16 = 16;

/// The rows the form needs: the frame (2), the text and a blank (2), one
/// row per shown field plus one per shown problem, a blank, the target and
/// the buttons (3).
fn height(f: &ParamsForm) -> u16 {
    let shown = shown_fields(f);
    let problems = shown.clone().filter(|&i| has_note(f, i)).count();
    u16::try_from(shown.len() + problems + 7).unwrap_or(u16::MAX)
}

/// Field `i` has a row under it: a problem, or a URL value's `in scope`.
fn has_note(f: &ParamsForm, i: usize) -> bool {
    f.problem(i).is_some() || f.url_state(i) == Some(true)
}

fn shown_fields(f: &ParamsForm) -> std::ops::Range<usize> {
    let end = (f.top + VISIBLE_FIELDS).min(f.fields.len());
    f.top.min(end)..end
}

/// Draws `f` centred in `area` and records its click targets.
pub fn render(state: &AppState, f: &ParamsForm, area: Rect, frame: &mut Frame, hits: &mut HitMap) {
    render_with(&state.theme, f, area, frame, hits);
}

/// [`render`] with only a theme (the Rerun form draws it over itself).
pub fn render_with(
    theme: &crate::theme::Theme,
    f: &ParamsForm,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
) {
    let w = if area.width >= WIDTH + 4 {
        WIDTH
    } else {
        area.width.saturating_sub(2).max(area.width.min(20))
    };
    let h = height(f).min(area.height);
    let rect = Rect {
        x: area.x + area.width.saturating_sub(w) / 2,
        y: area.y + area.height.saturating_sub(h) / 2,
        width: w,
        height: h,
    };
    frame.render_widget(Clear, rect);
    let title = columns::fit(&escaped_text(&f.title()), rect.width.saturating_sub(4));
    let block = ratatui::widgets::Block::default()
        .borders(ratatui::widgets::Borders::ALL)
        .border_type(ratatui::widgets::BorderType::Thick)
        .border_style(Style::default().fg(theme.border_focus))
        .title(Span::styled(format!(" {title} "), theme.accented()))
        .style(Style::default().bg(theme.surface).fg(theme.text));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    hits.push(rect, HitTarget::Overlay);
    if inner.height == 0 || inner.width < 4 {
        return;
    }
    let row = |y: u16| Rect::new(inner.x + 1, y, inner.width.saturating_sub(2), 1);
    let muted = Style::default().fg(theme.text_muted);
    let mut y = inner.y;
    let bottom = inner.bottom();
    put(frame, row(y), &escaped_text(&f.info), muted);
    y += 2;
    // The list scrolls: `▲`/`▼` on the frame's right edge.
    if f.top > 0 {
        put(
            frame,
            Rect::new(rect.right().saturating_sub(2), inner.y + 1, 1, 1),
            "▲",
            muted,
        );
    }
    for i in shown_fields(f) {
        if y + 3 >= bottom {
            break;
        }
        let Some(field) = f.fields.get(i) else {
            break;
        };
        let r = row(y);
        let focused = f.focus == Focus::Field(i);
        let mark = if focused { "▸ " } else { "  " };
        let mut label = field.spec.label.clone();
        if field.spec.required {
            label.push_str(" *");
        }
        let label_cols = LABEL_COLS.min(r.width / 2);
        let label_text = columns::fit(&format!("{mark}{}", escaped_text(&label)), label_cols);
        let band = if focused {
            theme.on_selection(Style::default())
        } else {
            Style::default()
        };
        frame.render_widget(Paragraph::new("").style(band), r);
        frame.render_widget(
            Paragraph::new(Span::styled(label_text, muted)).style(band),
            Rect::new(r.x, r.y, label_cols, 1),
        );
        let vr = Rect::new(
            r.x + label_cols + 1,
            r.y,
            r.width.saturating_sub(label_cols + 1),
            1,
        );
        let text = field.input.text();
        if text.is_empty() {
            let mut spans = vec![Span::styled("(none)", muted)];
            if let Some(d) = field.spec.default.as_deref().filter(|d| !d.is_empty()) {
                let shown = if field.spec.secret {
                    "•••".to_owned()
                } else {
                    escaped_text(d)
                };
                spans.push(Span::styled(format!("   default: {shown}"), muted));
            }
            frame.render_widget(Paragraph::new(Line::from(spans)).style(band), vr);
            if focused {
                frame.set_cursor_position(Position::new(vr.x, vr.y));
            }
        } else {
            let view = field.input.view(vr.width);
            let shown = if field.spec.secret {
                "•".repeat(view.shown.chars().count())
            } else {
                escaped_text(&view.shown)
            };
            put_styled(
                frame,
                vr,
                &shown,
                Style::default().fg(theme.text).patch(band),
            );
            if focused {
                let caret = view.caret.min(vr.width.saturating_sub(1));
                frame.set_cursor_position(Position::new(vr.x + caret, vr.y));
            }
        }
        hits.push(
            r,
            HitTarget::Button(Box::new(Action::ScanParamsClick(ParamsClick::Field(
                u8::try_from(i).unwrap_or(u8::MAX),
            )))),
        );
        y += 1;
        if let Some(p) = f.problem(i) {
            put(
                frame,
                Rect::new(vr.x, y, vr.width, 1),
                &format!("! {p}"),
                Style::default()
                    .fg(theme.danger)
                    .add_modifier(Modifier::BOLD),
            );
            y += 1;
        } else if f.url_state(i) == Some(true) {
            // A URL value's live scope state (out of scope is a problem).
            put(
                frame,
                Rect::new(vr.x, y, vr.width, 1),
                "in scope",
                Style::default().fg(theme.ok),
            );
            y += 1;
        }
    }
    if shown_fields(f).end < f.fields.len() {
        put(
            frame,
            Rect::new(
                rect.right().saturating_sub(2),
                bottom.saturating_sub(3),
                1,
                1,
            ),
            "▼",
            muted,
        );
    }
    // The target line and the buttons sit at the bottom.
    let target_y = bottom.saturating_sub(2);
    if target_y > inner.y {
        let state_word = if f.target_in_scope {
            Span::styled("in scope", Style::default().fg(theme.ok))
        } else {
            Span::styled("out of scope", Style::default().fg(theme.danger))
        };
        // The verdict keeps its cells; the target takes what is left.
        let room = row(target_y)
            .width
            .saturating_sub(super::width("Target  · ") + super::width(&state_word.content));
        let target = super::target_text::fit_target(&escaped_text(&f.target), room);
        let line = Line::from(vec![
            Span::styled(format!("Target {target} · "), muted),
            state_word,
        ]);
        frame.render_widget(Paragraph::new(line), row(target_y));
    }
    let bar = row(bottom.saturating_sub(1));
    let mut x = bar.x;
    let items = [
        (
            if f.is_rerun() { "[ Done ]" } else { "[ Scan ]" },
            ParamsClick::Scan,
            Focus::Scan,
            true,
        ),
        (
            "[ Defaults ]",
            ParamsClick::Defaults,
            Focus::Defaults,
            false,
        ),
        ("[ Cancel ]", ParamsClick::Cancel, Focus::Cancel, false),
    ];
    for (text, click, focus, default) in items {
        let wd = u16::try_from(columns::cells(text)).unwrap_or(0);
        let r = Rect::new(x, bar.y, wd.min(bar.right().saturating_sub(x)), 1);
        // `[ Scan ]` is the default: filled while focus is on a field too.
        let filled = f.focus == focus || (default && matches!(f.focus, Focus::Field(_)));
        let style = theme.button(false, filled);
        frame.render_widget(Paragraph::new(Span::styled(text, style)), r);
        hits.push(
            r,
            HitTarget::ReleaseButton(Box::new(Action::ScanParamsClick(click))),
        );
        x = x.saturating_add(wd + 3);
    }
    if f.intrusive {
        let note = "intrusive · asks again";
        let nw = u16::try_from(columns::cells(note)).unwrap_or(0);
        if x + nw <= bar.right() {
            put(
                frame,
                Rect::new(bar.right() - nw, bar.y, nw, 1),
                note,
                Style::default().fg(theme.warn),
            );
        }
    }
}

fn put(frame: &mut Frame, r: Rect, text: &str, style: Style) {
    put_styled(frame, r, text, style);
}

fn put_styled(frame: &mut Frame, r: Rect, text: &str, style: Style) {
    frame.render_widget(
        Paragraph::new(Span::styled(columns::fit(text, r.width), style)),
        r,
    );
}
