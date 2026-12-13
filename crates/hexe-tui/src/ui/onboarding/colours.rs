//! "Your colours" (`docs/ux/onboarding.md` §7): the palette rows, the
//! accent swatches, the custom hex field and two buttons, drawn over the
//! app it previews (the screen behind is not dimmed: it *is* the preview).
//!
//! ```text
//! ┏ Your colours ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
//! ┃ Pick a palette and an accent; the screen behind shows each choice.          ┃
//! ┃ Nothing is saved until Use this. Settings › Display changes them later.     ┃
//! ┃                                                                              ┃
//! ┃ Palette                                                                      ┃
//! ┃▸ Match my terminal    (detected: dark) follows your terminal's background    ┃
//! ┃  Graphite             the dark workbench                                     ┃
//! ┃  …                                                                           ┃
//! ┃                                                                              ┃
//! ┃ Accent                                                                       ┃
//! ┃ █ Default  █ Ember  █ Plum  █ Berry  █ Indigo  █ Teal  █ Moss  Custom…       ┃
//! ┃ Custom  #7d2a9a   adjusted to #8f3fae for this palette                       ┃
//! ┃                                                                              ┃
//! ┃ [ Use this ]  [ Skip ]                                                       ┃
//! ┗━ ↑↓ palette · ←→ accent · Tab part · Enter use · Esc skip ━━━━━━━━━━━━━━━━━━━┛
//! ```
//!
//! Pure: drawn from the state; rows are [`HitTarget::Label`]s (press
//! previews, double press uses), swatches are buttons (press previews),
//! `[ Use this ]` / `[ Skip ]` fire on release. Key names come from the live
//! keymap. Every line is whole words: a line that does not fit takes a
//! shorter wording, wraps or is left out, it is never cut inside a word.

use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use ratatui::Frame;

use super::super::{width, word_wrap, MIN_HEIGHT};
use crate::action::Action;
use crate::app::AppState;
use crate::hit::{HitMap, HitTarget};
use crate::keymap::Context;
use crate::onboarding::colours::{ColCmd, ColoursChoice, Focus, PaletteRow, Swatch};
use crate::theme::accent::{self, AccentChoice};
use crate::theme::{Depth, Variant};

/// Widest the card gets (as "Your terminal": an 80-column screen edge to
/// edge).
pub const MAX_WIDTH: u16 = 80;
/// Tallest the card gets.
pub const MAX_HEIGHT: u16 = 22;
/// Cells of the palette name column (marker included).
const NAME: u16 = 22;

/// The intro's sentences, most important first.
pub const INTRO: [&str; 3] = [
    "Pick a palette and an accent; the screen behind shows each choice.",
    "Nothing is saved until Use this.",
    "Settings › Display changes them later.",
];

/// The card's rect in `area` for a body `h` rows tall (centred; the whole
/// area when small).
fn rect(area: Rect, h: u16) -> Rect {
    let w = area.width.min(MAX_WIDTH);
    let (y, h) = if area.height >= MIN_HEIGHT {
        let room = area.height.saturating_sub(2);
        let h = room.min(MAX_HEIGHT).min(h.saturating_add(2));
        (area.y + 1 + (room - h) / 2, h)
    } else {
        (area.y, area.height)
    };
    Rect {
        x: area.x + (area.width - w) / 2,
        y,
        width: w,
        height: h,
    }
}

/// The live key of `action` in the card's chain.
fn key(state: &AppState, action: Action) -> Option<String> {
    let labels = state.labeler();
    let chain = [Context::List];
    labels
        .chords(&action, &chain)
        .into_iter()
        .find(|c| labels.deliverable(c))
        .map(|c| labels.full(&c))
}

/// The border's key hints from the live keymap, dropping from the front
/// until they fit `room` cells.
fn key_hints(state: &AppState, choice: &ColoursChoice, room: u16) -> String {
    let rows = match (key(state, Action::ScrollUp), key(state, Action::ScrollDown)) {
        (Some(u), Some(d)) if width(&u) == 1 && width(&d) == 1 => Some(format!("{u}{d} palette")),
        (Some(u), Some(d)) => Some(format!("{u}/{d} palette")),
        (None, Some(d)) => Some(format!("{d} palette")),
        _ => None,
    };
    let cancel = if choice.first_start { "skip" } else { "cancel" };
    let mut parts: Vec<String> = rows
        .into_iter()
        .chain(Some("←→ accent".to_owned()))
        .chain(key(state, Action::FocusNext).map(|k| format!("{k} part")))
        .chain(key(state, Action::Confirm).map(|k| format!("{k} use")))
        .chain(key(state, Action::Cancel).map(|k| format!("{k} {cancel}")))
        .collect();
    loop {
        let text = format!(" {} ", parts.join(" · "));
        if width(&text) <= room {
            return text;
        }
        if parts.len() <= 1 {
            return String::new();
        }
        parts.remove(0);
    }
}

/// The one muted line about the colour depth, or a warning about the
/// accent, in its forms (longest first). `None` when there is nothing to
/// say.
pub fn note_forms(state: &AppState) -> Option<(Vec<String>, bool)> {
    let depth = state.theme.depth();
    if depth == Depth::C16 {
        return Some((
            vec![
                "Your terminal shows 16 colours · palettes and accents differ only a little here"
                    .to_owned(),
                "16 colours here · palettes and accents differ only a little".to_owned(),
                "16 colours · they differ only a little".to_owned(),
            ],
            false,
        ));
    }
    if depth == Depth::None {
        let why = if state.theme_inputs.env.no_color {
            "NO_COLOR"
        } else {
            "[ui] color"
        };
        return Some((
            vec![
                format!("Colour is off ({why}) · these apply when colour is on"),
                format!("Colour is off ({why}) · applies when it is on"),
                "Colour is off".to_owned(),
            ],
            false,
        ));
    }
    let near = state.theme.accent_note.and_then(|n| n.near)?;
    Some((
        vec![
            format!("! Close to {near} here · status colours may be harder to tell apart"),
            format!("! Close to {near} here · harder to tell apart"),
            format!("! Close to {near}"),
        ],
        true,
    ))
}

/// The custom field's note: what the colour became, or why it is none.
pub fn custom_note(state: &AppState, choice: &ColoursChoice) -> (String, bool) {
    if choice.custom.text().trim().is_empty() {
        let text = if choice.invalid_use {
            "! type a colour first, like #7d2a9a"
        } else {
            "type a colour, like #7d2a9a"
        };
        return (text.to_owned(), choice.invalid_use);
    }
    let Some(asked) = choice.custom_colour() else {
        return ("! not a colour · #rrggbb".to_owned(), true);
    };
    match state.theme.accent_note {
        Some(n) if n.adjusted_from == Some(asked) => {
            (format!("adjusted to {} for this palette", n.hex), false)
        }
        Some(n) if n.hex == asked => ("used as it is in this palette".to_owned(), false),
        // theme.toml sets the accent itself.
        _ if state.theme.accent_note.is_none() => (
            "theme.toml sets the accent; it wins over this".to_owned(),
            false,
        ),
        _ => (String::new(), false),
    }
}

/// The ways `forms` can be drawn in `w` cells, preferred first: the first
/// form whole on up to two lines, then each shorter form on one line, then
/// the last form wrapped.
fn fit(forms: &[String], w: u16) -> Vec<Vec<String>> {
    let mut v = Vec::new();
    if let Some(first) = forms.first() {
        let lines = word_wrap(first, w);
        if lines.len() <= 2 {
            v.push(lines);
        }
    }
    v.extend(
        forms
            .iter()
            .skip(1)
            .filter(|f| width(f) <= w)
            .map(|f| vec![f.clone()]),
    );
    if let Some(last) = forms.last() {
        v.push(word_wrap(last, w));
    }
    v
}

/// One swatch as drawn: its index, the block (when colour can show it),
/// and the name.
struct Chip {
    index: usize,
    block: Option<ratatui::style::Color>,
    name: &'static str,
}

impl Chip {
    fn width(&self) -> u16 {
        width(self.name) + if self.block.is_some() { 2 } else { 0 }
    }
}

/// The swatches laid out in lines of at most `w` cells.
fn chip_lines(state: &AppState, choice: &ColoursChoice, w: u16) -> Vec<Vec<Chip>> {
    let depth = state.theme.depth();
    let palette = state.theme.palette();
    let blocks = matches!(depth, Depth::TrueColor | Depth::C256);
    let colour = |a: AccentChoice| {
        let (hex, c256) = accent::swatch(a, palette);
        if depth == Depth::C256 {
            ratatui::style::Color::Indexed(c256)
        } else {
            hex.color()
        }
    };
    let mut lines: Vec<Vec<Chip>> = vec![Vec::new()];
    let mut used = 0u16;
    for (index, s) in Swatch::ALL.iter().enumerate() {
        let a = match s {
            Swatch::Default => Some(AccentChoice::Default),
            Swatch::Preset(p) => Some(AccentChoice::Preset(*p)),
            Swatch::Custom => choice.custom_colour().map(AccentChoice::Custom),
        };
        let chip = Chip {
            index,
            block: a.filter(|_| blocks).map(colour),
            name: s.title(),
        };
        let need = chip.width() + if used == 0 { 0 } else { 2 };
        if used > 0 && used + need > w {
            lines.push(Vec::new());
            used = 0;
        }
        used += chip.width() + if used == 0 { 0 } else { 2 };
        if let Some(line) = lines.last_mut() {
            line.push(chip);
        }
    }
    lines
}

/// What the body shows, top to bottom.
enum Part {
    Intro(String),
    Blank,
    Heading(&'static str),
    Row(usize),
    Chips(usize),
    Custom,
    Note(String, bool),
    Buttons,
}

/// The body for `rows` inner rows: the rows, swatches, the custom field
/// (when chosen) and the buttons always; then, as room allows, the note,
/// the headings, the spacing and the intro.
fn layout(state: &AppState, choice: &ColoursChoice, cw: u16, rows: u16, chips: usize) -> Vec<Part> {
    let intro = {
        let mut best = Vec::new();
        for n in (1..=INTRO.len()).rev() {
            let lines = word_wrap(&INTRO.get(..n).unwrap_or_default().join(" "), cw);
            best = lines;
            if best.len() <= 2 {
                break;
            }
        }
        best
    };
    let note = note_forms(state).map(|(forms, warn)| (fit(&forms, cw), warn));
    let custom = choice.current_swatch() == Swatch::Custom;
    let n = |v: usize| u16::try_from(v).unwrap_or(u16::MAX);
    let need = n(PaletteRow::ALL.len()) + n(chips) + u16::from(custom) + 1;
    let mut room = rows.saturating_sub(need);
    // The note: its preferred form that still fits.
    let note = note.and_then(|(options, warn)| {
        let pick = options.into_iter().find(|l| n(l.len()) <= room)?;
        room -= n(pick.len());
        Some((pick, warn))
    });
    let with_note = note.is_some();
    let mut take = |cost: u16| {
        if cost <= room {
            room -= cost;
            true
        } else {
            false
        }
    };
    let accent_head = take(1);
    let gap_buttons = take(1);
    let palette_head = take(1);
    let with_intro = !intro.is_empty() && take(n(intro.len()));
    let gap_intro = with_intro && take(1);
    let gap_accent = take(1);
    let mut v = Vec::new();
    if with_intro {
        v.extend(intro.into_iter().map(Part::Intro));
    }
    if gap_intro {
        v.push(Part::Blank);
    }
    if palette_head {
        v.push(Part::Heading("Palette"));
    }
    v.extend((0..PaletteRow::ALL.len()).map(Part::Row));
    if gap_accent {
        v.push(Part::Blank);
    }
    if accent_head {
        v.push(Part::Heading("Accent"));
    }
    v.extend((0..chips).map(Part::Chips));
    if custom {
        v.push(Part::Custom);
    }
    if let (true, Some((lines, warn))) = (with_note, note) {
        v.extend(lines.into_iter().map(|l| Part::Note(l, warn)));
    }
    if gap_buttons {
        v.push(Part::Blank);
    }
    v.push(Part::Buttons);
    v
}

/// The row's detected mark for `Match my terminal`.
fn detected(state: &AppState) -> &'static str {
    match state.colours_detected() {
        Variant::Dark => "(detected: dark)",
        Variant::Light => "(detected: light)",
    }
}

/// Draws the card `choice` over `area`.
pub fn render(
    state: &AppState,
    choice: &ColoursChoice,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
) {
    let theme = &state.theme;
    // Lay out for the tallest card first, then shrink to what it needs.
    let outer = rect(area, MAX_HEIGHT);
    let cw = outer.width.saturating_sub(4);
    let lines = chip_lines(state, choice, cw);
    let parts = layout(
        state,
        choice,
        cw,
        outer.height.saturating_sub(2),
        lines.len(),
    );
    let body = u16::try_from(parts.len()).unwrap_or(u16::MAX);
    let rect = rect(area, body);
    frame.render_widget(Clear, rect);
    let block = super::super::overlay::overlay_block(state, "Your colours");
    let inner = block.inner(rect);
    hits.push(rect, HitTarget::Overlay);
    let room = rect.width.saturating_sub(4);
    let block = block.title_bottom(
        Line::styled(key_hints(state, choice, room), theme.muted()).alignment(Alignment::Left),
    );
    frame.render_widget(block, rect);
    if inner.height < 8 || inner.width < 20 {
        return;
    }
    let content = Rect {
        x: inner.x + 1,
        width: inner.width.saturating_sub(2),
        ..inner
    };
    let text = Style::default().fg(theme.text);
    for (n, part) in parts.iter().enumerate() {
        let y = inner.y + u16::try_from(n).unwrap_or(u16::MAX);
        if y >= inner.bottom() {
            break;
        }
        let line_rect = Rect::new(content.x, y, content.width, 1);
        match part {
            Part::Blank => {}
            Part::Intro(s) => frame.render_widget(
                Paragraph::new(Span::styled(s.as_str(), theme.muted())),
                line_rect,
            ),
            Part::Heading(h) => frame.render_widget(
                Paragraph::new(Span::styled(*h, text.add_modifier(Modifier::BOLD))),
                line_rect,
            ),
            Part::Row(i) => palette_row(
                state,
                choice,
                *i,
                Rect::new(inner.x, y, inner.width, 1),
                frame,
                hits,
            ),
            Part::Chips(l) => {
                if let Some(chips) = lines.get(*l) {
                    chip_line(state, choice, chips, line_rect, frame, hits);
                }
            }
            Part::Custom => custom_line(state, choice, line_rect, frame, hits),
            Part::Note(s, warn) => {
                let st = if *warn {
                    Style::default().fg(theme.warn)
                } else {
                    theme.muted()
                };
                frame.render_widget(Paragraph::new(Span::styled(s.as_str(), st)), line_rect);
            }
            Part::Buttons => buttons(state, choice, line_rect, frame, hits),
        }
    }
}

fn palette_row(
    state: &AppState,
    choice: &ColoursChoice,
    i: usize,
    r: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
) {
    let theme = &state.theme;
    let Some(row) = PaletteRow::ALL.get(i).copied() else {
        return;
    };
    let selected = i == choice.palette;
    let focused = choice.focus == Focus::Palettes;
    let base = match (selected, focused) {
        (true, true) => theme.selected().add_modifier(Modifier::BOLD),
        (true, false) => Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        _ => Style::default().fg(theme.text),
    };
    let marker = if selected { "▸ " } else { "  " };
    let name = format!("{marker}{}", row.title());
    let pad = usize::from(NAME.saturating_sub(width(&name)).max(1));
    let mut spans = vec![Span::styled(format!("{name}{}", " ".repeat(pad)), base)];
    let mut used = width(&name) + u16::try_from(pad).unwrap_or(0);
    let muted = theme.muted().patch(Style {
        bg: base.bg,
        ..Style::default()
    });
    // Whole phrases only: the mark first, then the hint if it fits.
    let mut extras = Vec::new();
    if row == PaletteRow::Auto {
        extras.push(detected(state).to_owned());
    }
    extras.push(row.hint().to_owned());
    for (n, e) in extras.into_iter().enumerate() {
        let sep = if n == 0 { 0 } else { 1 };
        if used + sep + width(&e) > r.width.saturating_sub(1) {
            break;
        }
        if sep == 1 {
            spans.push(Span::styled(" ", muted));
        }
        used += sep + width(&e);
        spans.push(Span::styled(e, muted));
    }
    if selected {
        // The selection band runs the full row.
        spans.push(Span::styled(
            " ".repeat(usize::from(r.width.saturating_sub(used))),
            base,
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), r);
    hits.push(
        r,
        HitTarget::Label {
            press: Box::new(Action::Colours(ColCmd::Palette(i))),
            double: Box::new(Action::Colours(ColCmd::Use)),
            middle: Box::new(Action::Colours(ColCmd::Palette(i))),
        },
    );
}

fn chip_line(
    state: &AppState,
    choice: &ColoursChoice,
    chips: &[Chip],
    r: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
) {
    let theme = &state.theme;
    let focused = matches!(choice.focus, Focus::Accents | Focus::Custom);
    let mut x = r.x;
    for chip in chips {
        let w = chip.width().min(r.right().saturating_sub(x));
        if w == 0 {
            break;
        }
        let selected = chip.index == choice.swatch;
        let name = match (selected, focused) {
            (true, true) => theme.selected().add_modifier(Modifier::BOLD),
            (true, false) => Style::default()
                .fg(theme.text)
                .add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
            _ => Style::default().fg(theme.text),
        };
        let mut spans = Vec::new();
        if let Some(c) = chip.block {
            spans.push(Span::styled("█", name.fg(c)));
            spans.push(Span::styled(" ", name));
        }
        spans.push(Span::styled(chip.name, name));
        let cell = Rect::new(x, r.y, w, 1);
        frame.render_widget(Paragraph::new(Line::from(spans)), cell);
        hits.push(
            cell,
            HitTarget::Button(Box::new(Action::Colours(ColCmd::Accent(chip.index)))),
        );
        x = x.saturating_add(w).saturating_add(2);
    }
}

fn custom_line(
    state: &AppState,
    choice: &ColoursChoice,
    r: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
) {
    let theme = &state.theme;
    let focused = choice.focus == Focus::Custom;
    let head = "Custom  ";
    let field_w: u16 = 9;
    let text = choice.custom.text();
    let mut spans = vec![Span::styled(head, theme.muted())];
    let field = Style::default().fg(theme.text).bg(theme.surface_raised);
    let field = if theme.reverse_states() {
        Style::default().add_modifier(Modifier::UNDERLINED)
    } else {
        field
    };
    // The field: its text, the caret (reverse) when focused, padded.
    let chars: Vec<char> = text.chars().collect();
    let caret = choice.custom.caret().min(chars.len());
    let shown: String = chars.iter().take(usize::from(field_w)).collect();
    if focused {
        let before: String = shown.chars().take(caret).collect();
        let at: String = shown
            .chars()
            .nth(caret)
            .map_or(" ".to_owned(), String::from);
        let after: String = shown.chars().skip(caret + 1).collect();
        spans.push(Span::styled(before, field));
        spans.push(Span::styled(at, field.add_modifier(Modifier::REVERSED)));
        spans.push(Span::styled(after, field));
    } else {
        spans.push(Span::styled(shown.clone(), field));
    }
    let typed = u16::try_from(shown.chars().count()).unwrap_or(field_w)
        + u16::from(focused && caret >= shown.chars().count());
    spans.push(Span::styled(
        " ".repeat(usize::from(field_w.saturating_sub(typed))),
        field,
    ));
    let (note, warn) = custom_note(state, choice);
    let used = width(head) + field_w + 2;
    if !note.is_empty() && used + width(&note) <= r.width {
        spans.push(Span::raw("  "));
        let st = if warn {
            Style::default().fg(theme.warn)
        } else {
            theme.muted()
        };
        spans.push(Span::styled(note, st));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), r);
    // Ctrl+A (E8): the selected text wears the selection tokens.
    let field_x = r.x.saturating_add(width(head));
    crate::line_input::paint_selection(
        &choice.custom,
        0,
        field_x,
        r.y,
        field_x.saturating_add(field_w).min(r.right()),
        theme,
        frame.buffer_mut(),
    );
    hits.push(
        Rect::new(r.x, r.y, (width(head) + field_w).min(r.width), 1),
        HitTarget::Button(Box::new(Action::Colours(ColCmd::Accent(
            Swatch::ALL.len() - 1,
        )))),
    );
}

fn buttons(
    state: &AppState,
    choice: &ColoursChoice,
    r: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
) {
    let theme = &state.theme;
    let mut x = r.x;
    for (label, cmd, focus) in [
        ("[ Use this ]", ColCmd::Use, Focus::Use),
        (choice.skip_label(), ColCmd::Skip, Focus::Skip),
    ] {
        let w = width(label).min(r.right().saturating_sub(x));
        if w == 0 {
            break;
        }
        // The default button is filled while no button holds focus.
        let filled =
            choice.focus == focus || (cmd == ColCmd::Use && !matches!(choice.focus, Focus::Skip));
        let cell = Rect::new(x, r.y, w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(label, theme.button(false, filled))),
            cell,
        );
        hits.push(
            cell,
            HitTarget::ReleaseButton(Box::new(Action::Colours(cmd))),
        );
        x = x.saturating_add(w).saturating_add(2);
    }
}

#[cfg(test)]
mod tests;
