//! "Your terminal" (Q9, `docs/ux/onboarding.md` §6.3): the list of
//! terminals with the detected row marked, the multiplexer boxes, the "This
//! sets" line and two buttons.
//!
//! ```text
//! ┏ Your terminal ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
//! ┃ HEXE thinks this is kitty. Is that right? This only picks which keys and     ┃
//! ┃ pictures to show first. Esc keeps auto.                                      ┃
//! ┃▸ kitty             (detected · KITTY_WINDOW_ID)                              ┃
//! ┃  WezTerm                                                                     ┃
//! ┃  …                                                                           ┃
//! ┃ Also inside:  [x] tmux   [ ] zellij   [ ] screen                             ┃
//! ┃ This sets: modified keys work · pictures: kitty · colour: truecolor          ┃
//! ┃ tmux may hide some keys and pictures                                         ┃
//! ┃ [ Use this ]  [ Skip ]                                                       ┃
//! ┗━ ↓ choose · Enter use · Esc skip (auto) ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
//! ```
//!
//! Pure: drawn from the state; rows are [`HitTarget::Label`]s (press
//! highlights, double press uses), boxes and buttons are buttons, the list's
//! geometry goes back through a layout note ([`TERM_NOTE`]). Key names in
//! the intro and the border come from the live keymap. Evidence from the
//! environment is drawn through the escaper (a hostile `TERM` draws no
//! control). Every line is whole words: a line that does not fit takes a
//! shorter wording or moves, it is never cut inside a word (60..200 cols).

use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use ratatui::Frame;

use super::super::{ellipsize, width, word_wrap, MIN_HEIGHT};
use crate::action::Action;
use crate::app::AppState;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::Context;
use crate::onboarding::terminal::{sets_forms, Focus, TermCmd, TerminalChoice};
use crate::terminal::profile::{Multiplexer, TerminalId, TerminalSetting};

/// Widest the dialog gets (it covers an 80-column screen edge to edge, as
/// the walkthrough does, so no pane border shows beside it).
pub const MAX_WIDTH: u16 = 80;
/// Tallest the dialog gets (everything shown, no scrolling).
pub const MAX_HEIGHT: u16 = 22;
/// The "tool" index of the list's layout note (no tool has it).
pub const TERM_NOTE: usize = usize::MAX - 3;
/// Cells of the name column.
const NAME: u16 = 19;
/// Rows under the list: blank, boxes, This sets, note (or blank), buttons.
const BOTTOM: u16 = 5;
/// Fewest list rows kept when the intro has to give way (60×16: five).
const MIN_LIST: u16 = 5;

/// The dialog's rect in `area` (centred; the whole area when small).
fn rect(area: Rect) -> Rect {
    let w = area.width.min(MAX_WIDTH);
    let (y, h) = if area.height >= MIN_HEIGHT {
        let room = area.height.saturating_sub(2);
        let h = room.min(MAX_HEIGHT);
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

/// The intro's sentences, most important first (§6.3). `esc` is the live
/// key that keeps auto (`None`: unbound, the sentence is left out).
pub fn intro_parts(choice: &TerminalChoice, esc: Option<&str>) -> Vec<String> {
    const WHY: &str = "This only picks which keys and pictures to show first.";
    const COULD_NOT_TELL: &str = "HEXE could not tell which terminal this is.";
    const PICK: &str = "Pick yours, or choose Other if it isn't listed.";
    let detected = choice.detected.terminal;
    if let TerminalSetting::Fixed(t) = choice.setting {
        let chosen = format!("Set to {} (your choice).", t.title());
        // QA-1884: a failed detection is never `HEXE detected Other`.
        if detected == TerminalId::Other {
            return vec![chosen, COULD_NOT_TELL.to_owned(), PICK.to_owned()];
        }
        return vec![
            format!("{chosen} HEXE detected {}.", detected.title()),
            WHY.to_owned(),
        ];
    }
    if detected == TerminalId::Other {
        return vec![COULD_NOT_TELL.to_owned(), PICK.to_owned()];
    }
    let mut v = vec![
        format!("HEXE thinks this is {}. Is that right?", detected.title()),
        WHY.to_owned(),
    ];
    if let Some(esc) = esc {
        v.push(format!("{esc} keeps auto."));
    }
    v
}

/// The intro wrapped to `w` cells in at most `rows` lines: the longest run
/// of whole sentences that fits, else the first sentence's first words.
fn intro_lines(parts: &[String], w: u16, rows: u16) -> Vec<String> {
    let rows = usize::from(rows);
    if rows == 0 {
        return Vec::new();
    }
    for n in (1..=parts.len()).rev() {
        let lines = word_wrap(&parts.get(..n).unwrap_or_default().join(" "), w);
        if lines.len() <= rows {
            return lines;
        }
    }
    let mut lines = word_wrap(parts.first().map_or("", String::as_str), w);
    lines.truncate(rows);
    lines
}

/// The "This sets" line for the highlighted row, in the longest wording
/// that fits `w` whole.
pub fn sets_line(choice: &TerminalChoice, w: u16) -> String {
    let forms = sets_forms(choice.cursor);
    forms
        .iter()
        .find(|f| width(f) <= w)
        .cloned()
        .unwrap_or_else(|| ellipsize(&forms[2], w))
}

/// What the ticked box adds, drawn under the "This sets" line.
pub fn box_note(m: Multiplexer) -> &'static str {
    match m {
        Multiplexer::Zellij => "zellij takes some Ctrl keys",
        Multiplexer::Tmux => "tmux may hide some keys and pictures",
        Multiplexer::Screen => "screen may hide some keys and pictures",
    }
}

/// The live key of `action` in the dialog's chain.
fn key(state: &AppState, action: Action) -> Option<String> {
    let labels = state.labeler();
    let chain = [Context::List];
    labels
        .chords(&action, &chain)
        .into_iter()
        .find(|c| labels.deliverable(c))
        .map(|c| labels.full(&c))
}

/// The border's key hints, from the live keymap (`{nav.down} choose ·
/// {nav.confirm} use · {nav.cancel} skip (auto)`), dropping from the front
/// until they fit `room` cells.
fn key_hints(state: &AppState, choice: &TerminalChoice, room: u16) -> String {
    let cancel = if choice.first_start {
        "skip (auto)"
    } else {
        "close"
    };
    let mut parts: Vec<String> = [
        (key(state, Action::ScrollDown), "choose"),
        (key(state, Action::Confirm), "use"),
        (key(state, Action::Cancel), cancel),
    ]
    .into_iter()
    .filter_map(|(k, verb)| k.map(|k| format!("{k} {verb}")))
    .collect();
    loop {
        let text = format!(" {} ", parts.join(" · "));
        if width(&text) <= room || parts.len() <= 1 {
            return if width(&text) <= room {
                text
            } else {
                String::new()
            };
        }
        parts.remove(0);
    }
}

/// Draws the dialog `choice` over `area`.
pub fn render(
    state: &AppState,
    choice: &TerminalChoice,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
) {
    let theme = &state.theme;
    let rect = rect(area);
    frame.render_widget(Clear, rect);
    let block = super::super::overlay::overlay_block(state, "Your terminal");
    let inner = block.inner(rect);
    hits.push(rect, HitTarget::Overlay);
    if inner.height < BOTTOM + 1 || inner.width < 12 {
        frame.render_widget(block, rect);
        return;
    }
    let content = Rect {
        x: inner.x + 1,
        width: inner.width.saturating_sub(2),
        ..inner
    };
    let rows = u16::try_from(TerminalId::ALL.len()).unwrap_or(u16::MAX);

    // The intro: all of it with a blank under it when there is room, else
    // as many whole sentences as leave MIN_LIST rows (one line at least).
    // `{esc} keeps auto` only where Esc is the skip (a reopen's Esc closes).
    let esc = key(state, Action::Cancel).filter(|_| choice.first_start && choice.is_auto());
    let parts = intro_parts(choice, esc.as_deref());
    let full = intro_lines(&parts, content.width, u16::MAX);
    let full_h = u16::try_from(full.len()).unwrap_or(u16::MAX);
    let h = inner.height;
    let (intro, gap) = if h >= full_h + 1 + rows + BOTTOM {
        (full, 1)
    } else if h >= full_h + rows + BOTTOM {
        (full, 0)
    } else if h >= BOTTOM + 2 {
        let budget = h.saturating_sub(BOTTOM + MIN_LIST).max(1);
        (intro_lines(&parts, content.width, budget), 0)
    } else {
        (Vec::new(), 0)
    };
    let top = u16::try_from(intro.len()).unwrap_or(0) + gap;
    let list_h = h.saturating_sub(top + BOTTOM).clamp(1, rows);
    let list = Rect {
        x: inner.x,
        y: inner.y + top,
        width: inner.width,
        height: list_h,
    };
    hits.note(TERM_NOTE, 0, LayoutNote::Area(list));

    // Scroll window (the state keeps the cursor inside it after a frame).
    let window = usize::from(list_h);
    let max_scroll = TerminalId::ALL.len().saturating_sub(window);
    let i = choice.cursor.index();
    let mut offset = choice.scroll.min(max_scroll);
    if i < offset {
        offset = i;
    } else if i >= offset + window {
        offset = i + 1 - window;
    }
    let below = TerminalId::ALL.len().saturating_sub(offset + window);
    let mut cue = Vec::new();
    if offset > 0 {
        cue.push(format!("↑ {offset} above"));
    }
    if below > 0 {
        cue.push(format!("↓ {below} more"));
    }
    let cue = if cue.is_empty() {
        String::new()
    } else {
        format!(" {} ", cue.join(" · "))
    };
    // Corners and a cell of border between the hints and the cue.
    let room = rect
        .width
        .saturating_sub(4)
        .saturating_sub(width(&cue))
        .saturating_sub(1);
    let mut block = block.title_bottom(
        Line::styled(key_hints(state, choice, room), theme.muted()).alignment(Alignment::Left),
    );
    if !cue.is_empty() {
        block = block.title_bottom(Line::styled(cue, theme.muted()).alignment(Alignment::Right));
    }
    frame.render_widget(block, rect);
    // A3: the list's scroll bar, on the right border beside it.
    crate::ui::kit::scrollbar::overlay(
        rect,
        list,
        0,
        TerminalId::ALL.len(),
        offset,
        frame.buffer_mut(),
        hits,
        theme,
    );

    for (n, line) in intro.iter().enumerate() {
        let y = content.y + u16::try_from(n).unwrap_or(0);
        frame.render_widget(
            Paragraph::new(Span::styled(ellipsize(line, content.width), theme.muted())),
            Rect::new(content.x, y, content.width, 1),
        );
    }

    let mark = super::clean(&choice.detected.mark(state.probe_facts()));
    let list_focused = choice.focus == Focus::List;
    for (row, t) in TerminalId::ALL.iter().enumerate().skip(offset).take(window) {
        let y = list.y + u16::try_from(row - offset).unwrap_or(0);
        let r = Rect::new(list.x, y, list.width, 1);
        let selected = *t == choice.cursor;
        let base = if selected {
            if list_focused {
                theme.selected().add_modifier(Modifier::BOLD)
            } else {
                Style::default().add_modifier(Modifier::BOLD)
            }
        } else {
            Style::default().fg(theme.text)
        };
        let marker = if selected { "▸ " } else { "  " };
        let name = format!("{marker}{}", t.title());
        let pad = usize::from(NAME.saturating_sub(width(&name)).max(1));
        let mut spans = vec![Span::styled(format!("{name}{}", " ".repeat(pad)), base)];
        if *t == choice.detected.terminal {
            let room = list.width.saturating_sub(NAME + 1);
            spans.push(Span::styled(
                ellipsize(&format!("({mark})"), room),
                theme.muted().patch(Style {
                    bg: base.bg,
                    ..Style::default()
                }),
            ));
        }
        let used = spans.iter().map(|s| width(&s.content)).sum::<u16>();
        if selected {
            // The selection band runs the full row.
            spans.push(Span::styled(
                " ".repeat(usize::from(list.width.saturating_sub(used))),
                base,
            ));
        }
        frame.render_widget(Paragraph::new(Line::from(spans)), r);
        hits.push(
            r,
            HitTarget::Label {
                press: Box::new(Action::Terminal(TermCmd::Select(*t))),
                double: Box::new(Action::Terminal(TermCmd::UseRow(*t))),
                middle: Box::new(Action::Terminal(TermCmd::Select(*t))),
            },
        );
    }

    // Boxes, This sets, the box's note, buttons (from the bottom up).
    let buttons_y = content.bottom().saturating_sub(1);
    let note_y = buttons_y.saturating_sub(1);
    let sets_y = note_y.saturating_sub(1);
    let boxes_y = sets_y.saturating_sub(1);

    let head = "Also inside:  ";
    frame.render_widget(
        Paragraph::new(Span::styled(head, theme.muted())),
        Rect::new(content.x, boxes_y, width(head).min(content.width), 1),
    );
    let mut x = content.x.saturating_add(width(head));
    for m in Multiplexer::ALL {
        let on = choice.multiplexer == Some(m);
        let text = format!("{} {}", if on { "[x]" } else { "[ ]" }, m.title());
        let w = width(&text).min(content.right().saturating_sub(x));
        if w == 0 {
            break;
        }
        let mut style = Style::default().fg(theme.text);
        if choice.focus == Focus::Box(m) {
            style = theme.selected().add_modifier(Modifier::BOLD);
        } else if on {
            style = style.add_modifier(Modifier::BOLD);
        }
        let r = Rect::new(x, boxes_y, w, 1);
        frame.render_widget(Paragraph::new(Span::styled(text, style)), r);
        hits.push(
            r,
            HitTarget::Button(Box::new(Action::Terminal(TermCmd::Toggle(m)))),
        );
        x = x.saturating_add(w).saturating_add(3);
    }

    frame.render_widget(
        Paragraph::new(Span::styled(
            sets_line(choice, content.width),
            Style::default().fg(theme.text),
        )),
        Rect::new(content.x, sets_y, content.width, 1),
    );
    if let Some(m) = choice.multiplexer {
        frame.render_widget(
            Paragraph::new(Span::styled(
                ellipsize(box_note(m), content.width),
                theme.muted(),
            )),
            Rect::new(content.x, note_y, content.width, 1),
        );
    }

    let mut x = content.x;
    for (label, cmd, focus) in [
        ("[ Use this ]", TermCmd::Use, Focus::Use),
        (choice.auto_label(), TermCmd::KeepAuto, Focus::KeepAuto),
    ] {
        let w = width(label).min(content.right().saturating_sub(x));
        if w == 0 {
            break;
        }
        // The default button is filled while nothing else holds focus.
        let filled = choice.focus == focus || (cmd == TermCmd::Use && list_focused);
        let r = Rect::new(x, buttons_y, w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(label, theme.button(false, filled))),
            r,
        );
        hits.push(r, HitTarget::ReleaseButton(Box::new(Action::Terminal(cmd))));
        x = x.saturating_add(w).saturating_add(2);
    }
}

#[cfg(test)]
mod tests;
