//! Drawing a Quick Cast form (QC2, [`CastForm`]): a centred modal with one
//! row per field (`Label   value`), the live preview line, the focused
//! field's help (or the error), the keys line and `[ Run ]  [ Cancel ]`.
//! Pure: every row is a click target carrying a [`CastFormClick`]; choice
//! fields show `‹ value ›` whose arrows cycle; the encode chain shows its
//! transforms, `‹ + candidate ›` and `[−]`.

use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use ratatui::Frame;

use crate::action::Action;
use crate::app::AppState;
use crate::hit::{HitMap, HitTarget};
use crate::tools::proxy::columns;
use crate::tools::quick_cast_form::{CastForm, CastFormClick, Field};
use crate::tools::recast::input::LineInput;

/// Widest the form gets.
const MAX_WIDTH: u16 = 76;
/// Label column width.
const LABEL_W: u16 = 12;

/// Draws `form` centred in `area` and records its click targets.
pub fn render(state: &AppState, form: &CastForm, area: Rect, frame: &mut Frame, hits: &mut HitMap) {
    let theme = &state.theme;
    let fields = form.fields();
    let n = u16::try_from(fields.len()).unwrap_or(u16::MAX);
    // Fields, blank, preview, help, keys, buttons + the border.
    let h = n.saturating_add(7).min(area.height);
    let w = area.width.saturating_sub(2).min(MAX_WIDTH);
    let rect = Rect {
        x: area.x + (area.width.saturating_sub(w)) / 2,
        y: area.y + (area.height.saturating_sub(h)) / 2,
        width: w,
        height: h,
    };
    frame.render_widget(Clear, rect);
    let title = columns::fit(&form.title(), w.saturating_sub(4));
    let block = super::overlay::overlay_block(state, &title);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    hits.push(rect, HitTarget::Overlay);
    if inner.width < 24 || inner.height < n.saturating_add(5) {
        return;
    }
    let row_w = inner.width.saturating_sub(2);
    for (k, f) in fields.iter().enumerate() {
        let y = inner.y + u16::try_from(k).unwrap_or(0);
        let row = Rect::new(inner.x + 1, y, row_w, 1);
        let focus = form.focus == *f;
        let bad = form.error.as_ref().is_some_and(|(e, _)| e == f);
        let label_style = match (focus, bad) {
            (_, true) => Style::default()
                .fg(theme.danger)
                .add_modifier(Modifier::BOLD),
            (true, false) => theme.accented(),
            (false, false) => Style::default().fg(theme.text),
        };
        frame.render_widget(
            Paragraph::new(Span::styled(f.label(), label_style)),
            Rect {
                width: LABEL_W,
                ..row
            },
        );
        let field = Rect {
            x: row.x + LABEL_W,
            width: row.width.saturating_sub(LABEL_W),
            ..row
        };
        hits.push(
            field,
            HitTarget::Button(Box::new(Action::CastForm(CastFormClick::Field(f.index())))),
        );
        if f.is_choice() {
            choice(form.choice(*f), *f, focus, field, frame, hits, state);
        } else if *f == Field::Encode {
            encode(form, focus, field, frame, hits, state);
        } else if let Some(input) = form.input(*f) {
            text(input, focus, placeholder(*f), field, frame, state);
            hits.text_field(field);
        }
    }
    let mut y = inner.y + n + 1;
    let line = |y: u16| Rect::new(inner.x + 1, y, row_w, 1);
    let (preview, style) = match &form.preview {
        Ok(p) => (p.clone(), theme.muted()),
        // A prompt until Run was tried (U9): no warning before any input.
        Err(e) if !form.tried => (e.clone(), theme.muted()),
        Err(e) => (format!("! {e}"), Style::default().fg(theme.warn)),
    };
    frame.render_widget(
        Paragraph::new(Span::styled(
            columns::fit(&columns::clean(&preview), row_w),
            style,
        )),
        line(y),
    );
    y += 1;
    // An error the preview line already says is not said twice (QA-2421):
    // the help line keeps the field's help then.
    let repeated = |e: &String| form.preview.as_ref().err() == Some(e);
    let (help, style) = match (&form.error, form.waiting) {
        (Some((_, e)), None) if repeated(e) => (form.help(), theme.muted()),
        (Some((_, e)), _) => (columns::clean(e), Style::default().fg(theme.danger)),
        (None, Some(_)) => ("Working…".to_owned(), theme.muted()),
        (None, None) => (form.help(), theme.muted()),
    };
    frame.render_widget(
        Paragraph::new(Span::styled(columns::fit(&help, row_w), style)),
        line(y),
    );
    y += 1;
    frame.render_widget(
        Paragraph::new(Span::styled(
            columns::fit(form.keys(), row_w),
            theme.muted(),
        )),
        line(y),
    );
    buttons(inner, inner.y + inner.height - 1, frame, hits, state);
}

/// Muted text in an empty field.
fn placeholder(f: Field) -> Option<&'static str> {
    match f {
        Field::Path | Field::File => Some("~/wordlists/words.txt"),
        Field::SaveAs => Some("(empty: run once)"),
        Field::Set => Some("'\"<>"),
        Field::Items => Some("a,b,c"),
        _ => None,
    }
}

/// A text field: underlined, scrolled to the caret, caret shown if focused.
fn text(
    input: &LineInput,
    focus: bool,
    placeholder: Option<&str>,
    rect: Rect,
    frame: &mut Frame,
    state: &AppState,
) {
    let theme = &state.theme;
    let base = Style::default()
        .fg(theme.text)
        .bg(theme.bg)
        .add_modifier(Modifier::UNDERLINED);
    let width = rect.width.min(40);
    let view = input.view(width);
    let (shown, style) = match placeholder.filter(|_| input.text().is_empty()) {
        Some(p) => (columns::fit(p, width), base.fg(theme.text_muted)),
        None => (columns::clean(&view.shown), base),
    };
    let pad = usize::from(width).saturating_sub(columns::cells(&shown));
    let mut spans = Vec::new();
    match view.selected.filter(|_| !input.text().is_empty()) {
        Some((s, e)) => {
            let chars: Vec<char> = shown.chars().collect();
            let part = |a: usize, b: usize| chars.get(a..b).map(|c| c.iter().collect::<String>());
            spans.push(Span::styled(part(0, s).unwrap_or_default(), style));
            spans.push(Span::styled(
                part(s, e).unwrap_or_default(),
                theme.selected(),
            ));
            spans.push(Span::styled(
                part(e, chars.len()).unwrap_or_default(),
                style,
            ));
        }
        None => spans.push(Span::styled(shown, style)),
    }
    spans.push(Span::styled(" ".repeat(pad), base));
    frame.render_widget(Paragraph::new(Line::from(spans)), rect);
    if focus {
        frame.set_cursor_position(Position::new(rect.x.saturating_add(view.caret), rect.y));
    }
}

/// `‹ value ›`, the arrows cycling it.
fn choice(
    value: &str,
    f: Field,
    focus: bool,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    state: &AppState,
) {
    let theme = &state.theme;
    let style = if focus {
        Style::default().fg(theme.key).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(theme.text)
    };
    let text = format!("‹ {value} ›");
    frame.render_widget(Paragraph::new(Span::styled(text.clone(), style)), rect);
    let w = u16::try_from(columns::cells(&text)).unwrap_or(0);
    let i = f.index();
    hits.push(
        Rect::new(rect.x, rect.y, 1, 1),
        HitTarget::Button(Box::new(Action::CastForm(CastFormClick::Prev(i)))),
    );
    hits.push(
        Rect::new(rect.x + w.saturating_sub(1), rect.y, 1, 1),
        HitTarget::Button(Box::new(Action::CastForm(CastFormClick::Next(i)))),
    );
    if focus {
        frame.set_cursor_position(Position::new(rect.x.saturating_add(2), rect.y));
    }
}

/// The encode chain: `url-encode-all → base64-encode  ‹ + hex-encode › [−]`.
fn encode(
    form: &CastForm,
    focus: bool,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    state: &AppState,
) {
    let theme = &state.theme;
    let chain = if form.encode.is_empty() {
        "none".to_owned()
    } else {
        form.encode.join(" → ")
    };
    let add = format!("‹ + {} ›", form.candidate());
    let remove = "[−]";
    let room =
        usize::from(rect.width).saturating_sub(columns::cells(&add) + columns::cells(remove) + 4);
    let chain = columns::fit(&chain, u16::try_from(room).unwrap_or(0));
    let key = if focus {
        Style::default().fg(theme.key).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(theme.text)
    };
    let mut x = rect.x;
    let put = |s: &str, x: u16, style: Style, frame: &mut Frame| {
        let w = u16::try_from(columns::cells(s)).unwrap_or(0);
        let r = Rect::new(x, rect.y, w.min(rect.right().saturating_sub(x)), 1);
        frame.render_widget(Paragraph::new(Span::styled(s.to_owned(), style)), r);
        r
    };
    let r = put(&chain, x, Style::default().fg(theme.text), frame);
    x = r.right().saturating_add(2);
    let r = put(&add, x, key, frame);
    let add_x = r.x;
    let i = Field::Encode.index();
    hits.push(
        Rect::new(r.x, r.y, 1, 1),
        HitTarget::Button(Box::new(Action::CastForm(CastFormClick::Prev(i)))),
    );
    hits.push(
        Rect::new(r.x + 2, r.y, r.width.saturating_sub(4), 1),
        HitTarget::Button(Box::new(Action::CastForm(CastFormClick::Add))),
    );
    hits.push(
        Rect::new(r.right().saturating_sub(1), r.y, 1, 1),
        HitTarget::Button(Box::new(Action::CastForm(CastFormClick::Next(i)))),
    );
    x = r.right().saturating_add(1);
    let r = put(remove, x, Style::default().fg(theme.text), frame);
    hits.push(
        r,
        HitTarget::Button(Box::new(Action::CastForm(CastFormClick::RemoveLast))),
    );
    if focus {
        frame.set_cursor_position(Position::new(add_x.saturating_add(2), rect.y));
    }
}

/// `[ Run ]   [ Cancel ]`, centred on row `y`.
fn buttons(inner: Rect, y: u16, frame: &mut Frame, hits: &mut HitMap, state: &AppState) {
    let theme = &state.theme;
    let items = [
        ("[ Run ]", Action::CastForm(CastFormClick::Run), true),
        ("[ Cancel ]", Action::Cancel, false),
    ];
    let gap: u16 = 3;
    let total: u16 = items
        .iter()
        .map(|(t, _, _)| u16::try_from(columns::cells(t)).unwrap_or(0))
        .sum::<u16>()
        + gap;
    let mut x = inner.x + inner.width.saturating_sub(total) / 2;
    for (text, action, primary) in items {
        let w = u16::try_from(columns::cells(text)).unwrap_or(0);
        let r = Rect::new(x, y, w.min(inner.right().saturating_sub(x)), 1);
        frame.render_widget(
            Paragraph::new(Span::styled(text, theme.button(false, primary))),
            r,
        );
        hits.push(r, HitTarget::ReleaseButton(Box::new(action)));
        x = x.saturating_add(w).saturating_add(gap);
    }
}
