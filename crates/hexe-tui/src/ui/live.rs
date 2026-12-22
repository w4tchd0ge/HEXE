//! Q8's surfaces (`docs/design/tutorial.md` storyboards A and E,
//! `docs/ux/tour.md` §3, §11, §12, §15): pure, from state.
//!
//! - **The first-start question** (storyboard A) and **the practice list**:
//!   cards drawn like the tutorial map (a thick `border_focus` frame on
//!   `surface`, the status line their own).
//! - **The tip strip** (storyboard E): three rows above the status line, in
//!   the layout (the panes give up its rows, so nothing is covered); no
//!   dimming; `[ OK ]` and `[ Don't show again ]` are hit targets.
//! - **A first-visit tour step**: the tutorial's callout at its anchor,
//!   the anchor lit and nothing dimmed.

use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use ratatui::Frame;

use super::{ellipsize, width, word_wrap};
use crate::action::Action;
use crate::app::AppState;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::shell::glyphs::Glyphs;
use crate::theme::Depth;
use crate::tutorial::anchor::{self, Region, Scene};
use crate::tutorial::model;
use crate::tutorial::{Card, CardButton, CardKind, Mode, TutorialCmd};

/// Layout note of Q8's surfaces (tests): slot 0 the tour's lit anchor,
/// slot 1 the tour's box, slot 2 the tip strip.
pub const LIVE_NOTE: usize = usize::MAX - 4;
/// [`LIVE_NOTE`] slot of a tour step's resolved anchor.
pub const TOUR_ANCHOR: usize = 0;
/// [`LIVE_NOTE`] slot of the tour's box.
pub const TOUR_BOX: usize = 1;
/// [`LIVE_NOTE`] slot of the tip strip.
pub const TIP_STRIP: usize = 2;
/// Rows the tip strip takes.
pub const STRIP_ROWS: u16 = 3;
/// Widest card (as the tutorial map).
const CARD_MAX: u16 = 70;
/// Widest tour box.
const TOUR_MAX: u16 = 64;
/// Most lines of a tour card's words (its two or three facts, QA-2304).
const TOUR_LINES: usize = 3;
/// Under this width a tip shows its short line.
const SHORT_BELOW: u16 = 70;

// ---- the cards ---------------------------------------------------------------

/// One line of a card, and the row it selects (a hit target).
struct CardLine {
    line: Line<'static>,
    hit: Option<Action>,
}

fn plain(line: Line<'static>) -> CardLine {
    CardLine { line, hit: None }
}

/// `words` wrapped to a card's `inner` width, one cell in.
fn prose(lines: &mut Vec<CardLine>, words: &str, inner: u16, style: Style) {
    for l in word_wrap(words, inner.saturating_sub(2)) {
        lines.push(plain(Line::styled(format!(" {l}"), style)));
    }
}

/// The question or the practice list.
pub fn draw_card(state: &AppState, card: &Card, area: Rect, frame: &mut Frame, hits: &mut HitMap) {
    let theme = &state.theme;
    let w = area.width.saturating_sub(4).min(CARD_MAX);
    let inner = w.saturating_sub(2);
    let text = Style::default().fg(theme.text);
    let no_colour = theme.depth() == Depth::None;
    let mark_on = if theme.glyphs == Glyphs::Plain || no_colour {
        ">"
    } else {
        "▸"
    };
    let mut lines: Vec<CardLine> = Vec::new();
    let (title, corner, buttons, status, right) = match card.kind {
        CardKind::Question => {
            prose(
                &mut lines,
                "How much help do you want? You can change this in Settings.",
                inner,
                text,
            );
            lines.push(plain(Line::default()));
            for (i, mode) in Mode::ALL.into_iter().enumerate() {
                let (name, time, what) = mode.row();
                let on = i == card.row;
                let mark = if on { mark_on } else { " " };
                let row = format!("{mark} {name:<18}{time:<6}   {what}");
                // Without colour the `>` marker and the reverse bar say
                // which row is selected (a trailing word was cut at 80
                // columns).
                let st = if on { theme.selected() } else { text };
                // Padded to the width: the reverse bar spans the row.
                let row = format!("{:<w$}", ellipsize(&row, inner), w = usize::from(inner));
                lines.push(CardLine {
                    line: Line::styled(row, st),
                    hit: Some(Action::Tutorial(TutorialCmd::QuestionRow(i))),
                });
            }
            lines.push(plain(Line::default()));
            prose(
                &mut lines,
                "The demo shop runs on this machine. Nothing leaves it.",
                inner,
                text,
            );
            lines.push(plain(Line::default()));
            let enter = key(state, &Action::Confirm, "Enter");
            let esc = key(state, &Action::Cancel, "Esc");
            (
                "Welcome to HEXE".to_owned(),
                String::new(),
                vec![CardButton::Start],
                ("Welcome", "first start".to_owned()),
                format!("{enter} choose · {esc} decide later "),
            )
        }
        _ => {
            let tasks = model::practice();
            let done = tasks
                .iter()
                .filter(|t| state.tutorial.progress.practiced(&t.id))
                .count();
            let example = state.in_example();
            let esc = key(state, &Action::Cancel, "Esc");
            if example {
                prose(
                    &mut lines,
                    "Tasks for you in the demo shop. Each ticks itself off.",
                    inner,
                    text,
                );
                lines.push(plain(Line::default()));
                for (i, t) in tasks.iter().enumerate() {
                    let on = i == card.row;
                    let mark = if on { mark_on } else { " " };
                    let box_ = if state.tutorial.progress.practiced(&t.id) {
                        "[x]"
                    } else {
                        "[ ]"
                    };
                    let hint = "[ Hint ]";
                    let room = inner.saturating_sub(width(hint) + 2);
                    let left = format!("{mark} {box_} {}", t.task);
                    let left = format!("{:<w$}", ellipsize(&left, room), w = usize::from(room));
                    let st = if on { theme.selected() } else { text };
                    lines.push(CardLine {
                        line: Line::from(vec![
                            Span::styled(left, st),
                            Span::styled(hint, theme.button(false, false)),
                        ]),
                        hit: Some(Action::Tutorial(TutorialCmd::PracticeHint(i))),
                    });
                    if state.tutorial.hint == Some(i) {
                        let words = format!("Hint: {}", t.hint);
                        for l in word_wrap(&words, inner.saturating_sub(6)) {
                            lines.push(plain(Line::styled(format!("      {l}"), theme.muted())));
                        }
                    }
                }
                lines.push(plain(Line::default()));
                let enter = key(state, &Action::Confirm, "Enter");
                (
                    "Practice".to_owned(),
                    format!("{done} of {} done", tasks.len()),
                    vec![CardButton::Close],
                    ("Practice", "example project".to_owned()),
                    format!("{enter} hint · {esc} close "),
                )
            } else {
                prose(
                    &mut lines,
                    "Practice runs in the example project, against its demo shop on this machine.",
                    inner,
                    text,
                );
                lines.push(plain(Line::default()));
                (
                    "Practice".to_owned(),
                    format!("{done} of {} done", tasks.len()),
                    vec![CardButton::OpenExample, CardButton::Close],
                    ("Practice", "example project".to_owned()),
                    format!("{esc} close "),
                )
            }
        }
    };
    let h = u16::try_from(lines.len())
        .unwrap_or(u16::MAX)
        .saturating_add(4)
        .min(area.height.saturating_sub(2));
    let y = area.y + area.height.saturating_sub(h) / 2;
    let rect = Rect::new(
        area.x + (area.width.saturating_sub(w)) / 2,
        y.max(area.y + 1),
        w,
        h,
    );
    frame.render_widget(Clear, rect);
    let mut block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Thick)
        .border_style(Style::default().fg(theme.border_focus))
        .title(Span::styled(format!(" {title} "), theme.accented()))
        .style(Style::default().bg(theme.surface).fg(theme.text));
    if !corner.is_empty() {
        block = block.title_top(
            Line::from(vec![
                Span::styled(format!(" {corner} "), theme.muted()),
                Span::styled("━", Style::default().fg(theme.border_focus)),
            ])
            .alignment(ratatui::layout::Alignment::Right),
        );
    }
    let body = block.inner(rect);
    frame.render_widget(block, rect);
    hits.push(rect, HitTarget::Overlay);
    let shown = usize::from(body.height.saturating_sub(2));
    for (i, l) in lines.into_iter().take(shown).enumerate() {
        let ly = body.y.saturating_add(u16::try_from(i).unwrap_or(u16::MAX));
        let r = Rect::new(body.x, ly, body.width, 1);
        frame.render_widget(Paragraph::new(l.line), r);
        if let Some(a) = l.hit {
            hits.push(r, HitTarget::Button(Box::new(a)));
        }
    }
    let by = body.bottom().saturating_sub(2);
    let mut x = body.x.saturating_add(2);
    for (i, b) in buttons.into_iter().enumerate() {
        let label = format!("[ {} ]", b.label());
        let lw = width(&label);
        if x.saturating_add(lw) > body.right() {
            break;
        }
        frame
            .buffer_mut()
            .set_stringn(x, by, &label, usize::from(lw), theme.button(false, i == 0));
        hits.push(
            Rect::new(x, by, lw, 1),
            HitTarget::Button(Box::new(Action::Tutorial(TutorialCmd::Card(b)))),
        );
        x = x.saturating_add(lw).saturating_add(2);
    }
    draw_card_status(state, area, status.0, &status.1, &right, frame.buffer_mut());
}

/// The live key of `a` in the bare `[global]` keys a card reads.
fn key(state: &AppState, a: &Action, or: &str) -> String {
    state
        .labeler()
        .compact_preferring(a, &[crate::keymap::Context::Tutorial], None)
        .unwrap_or_else(|| or.to_owned())
}

/// A card's status line: ` <head> │ <label>` left, `right` right.
fn draw_card_status(
    state: &AppState,
    area: Rect,
    head: &str,
    label: &str,
    right: &str,
    buf: &mut Buffer,
) {
    let theme = &state.theme;
    let status = Rect::new(area.x, area.bottom().saturating_sub(1), area.width, 1);
    let bar = Style::default().bg(theme.surface).fg(theme.text);
    for xx in status.left()..status.right() {
        if let Some(c) = buf.cell_mut(Position::new(xx, status.y)) {
            c.reset();
            c.set_style(bar);
        }
    }
    let (hx, _) = buf.set_stringn(
        status.x,
        status.y,
        format!(" {head} "),
        usize::from(status.width),
        Style::default()
            .fg(theme.accent)
            .bg(theme.surface)
            .add_modifier(Modifier::BOLD),
    );
    let rx = status.right().saturating_sub(width(right));
    let label = format!("│ {label}");
    buf.set_stringn(
        hx,
        status.y,
        ellipsize(&label, rx.saturating_sub(hx).saturating_sub(1)),
        usize::from(rx.saturating_sub(hx)),
        bar,
    );
    buf.set_stringn(rx, status.y, right, usize::from(width(right)), bar);
}

// ---- the tip strip -------------------------------------------------------------

/// The tip strip in `rect` (three rows above the status line).
pub fn draw_tip(state: &AppState, rect: Rect, buf: &mut Buffer, hits: &mut HitMap) {
    let Some(tip) = state.tutorial.tip.and_then(|i| model::tips().get(i)) else {
        return;
    };
    let theme = &state.theme;
    let base = theme.base();
    buf.set_style(rect, base);
    for y in rect.top()..rect.bottom() {
        for x in rect.left()..rect.right() {
            if let Some(c) = buf.cell_mut(Position::new(x, y)) {
                c.reset();
                c.set_style(base);
            }
        }
    }
    // Row 1: `─ Tip ──…`.
    let rule = Style::default().fg(theme.border);
    let plain = theme.glyphs == Glyphs::Plain;
    let dash = if plain { "-" } else { "─" };
    for x in rect.left()..rect.right() {
        if let Some(c) = buf.cell_mut(Position::new(x, rect.y)) {
            c.set_symbol(dash);
            c.set_style(rule);
        }
    }
    buf.set_string(
        rect.x.saturating_add(1),
        rect.y,
        " Tip ",
        Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
    );
    // Row 2: the line (the short one when narrow).
    let text = if rect.width < SHORT_BELOW {
        &tip.short
    } else {
        &tip.text
    };
    let line = state.live_fill(text);
    let room = rect.width.saturating_sub(2);
    buf.set_stringn(
        rect.x + 1,
        rect.y + 1,
        ellipsize(&line, room),
        usize::from(room),
        Style::default().fg(theme.text),
    );
    // Row 3: the buttons left (accent on `[ OK ]` only), the key line
    // right.
    let y = rect.y + 2;
    let mut x = rect.x + 1;
    for (label, cmd, default) in [
        ("[ OK ]", TutorialCmd::TipOk, true),
        ("[ Don't show again ]", TutorialCmd::TipNever, false),
    ] {
        let w = width(label);
        if x.saturating_add(w) > rect.right() {
            break;
        }
        let st = if default {
            theme.button(false, false)
        } else {
            Style::default().fg(theme.text)
        };
        buf.set_stringn(x, y, label, usize::from(w), st);
        hits.push(
            Rect::new(x, y, w, 1),
            HitTarget::Button(Box::new(Action::Tutorial(cmd))),
        );
        x = x.saturating_add(w).saturating_add(2);
    }
    let free = rect.right().saturating_sub(x).saturating_sub(1);
    if let Some(right) = tip_keys(state, free) {
        let rx = rect.right().saturating_sub(width(&right) + 1);
        buf.set_stringn(rx, y, &right, usize::from(width(&right)), theme.muted());
    }
    hits.name(rect, Region::TipStrip);
    hits.note(LIVE_NOTE, TIP_STRIP, LayoutNote::Area(rect));
}

/// The strip's key line in `free` cells (QA-1934): the keyboard route to
/// `Don't show again` from the live keymap (its `[tip]` key when the user
/// bound one, else the palette key and the action's name), with `any key
/// carries on` in front when it fits; that part goes first when narrow.
pub(crate) fn tip_keys(state: &AppState, free: u16) -> Option<String> {
    let never = Action::Tutorial(TutorialCmd::TipNever);
    let labels = state.labeler();
    let mut chain = vec![crate::keymap::Context::Tip];
    chain.extend(state.tool_chain());
    let route = match labels.compact_preferring(&never, &chain, None) {
        Some(k) => vec![format!("{k} don't show again")],
        None => {
            let pal = labels
                .compact_preferring(&Action::CommandPalette, &state.tool_chain(), None)
                .unwrap_or_else(|| "palette".to_owned());
            vec![
                format!("{pal} palette › Don't show again"),
                format!("{pal} › Don't show again"),
            ]
        }
    };
    let carry = "any key carries on";
    // The route matters more than the reminder: `any key carries on` is
    // dropped before the route shortens, and shown alone only when no route
    // fits.
    let mut candidates: Vec<String> = route
        .first()
        .map(|r| format!("{carry} · {r}"))
        .into_iter()
        .collect();
    candidates.extend(route);
    candidates.push(carry.to_owned());
    candidates.into_iter().find(|c| width(c) <= free)
}

// ---- a first-visit tour ----------------------------------------------------------

/// The tour on screen, over the finished frame: one card (QA-2304), its
/// anchor lit (nothing dimmed), the card in free space that never covers
/// the anchor; `[ OK ]` and `[ Don't show again ]`. It takes no key: any
/// key carries on and counts as `[ OK ]`.
pub fn draw_tour(state: &AppState, frame: &mut Frame, hits: &mut HitMap) {
    let Some((ti, si)) = state.tutorial.tour else {
        return;
    };
    let Some(tour) = model::tours().get(ti) else {
        return;
    };
    let Some(step) = tour.steps.get(si) else {
        return;
    };
    let area = frame.area();
    let theme = &state.theme;
    let scene = Scene {
        screen: area,
        context_row: crate::shell::top_panel::rows(area.height),
        ..Scene::default()
    };
    let lit = step
        .anchors
        .iter()
        .find_map(|a| anchor::resolve(a, hits, &scene));
    if let Some(r) = lit {
        hits.note(LIVE_NOTE, TOUR_ANCHOR, LayoutNote::Area(r));
        super::tutorial::mark_lit(frame.buffer_mut(), r, area, theme);
    }
    let keep: Vec<Rect> = lit
        .and_then(|r| super::tutorial::inked(frame.buffer_mut(), r.intersection(area)))
        .into_iter()
        .collect();
    let w = area.width.saturating_sub(4).min(TOUR_MAX);
    let inner = w.saturating_sub(4);
    let mut words = word_wrap(&state.live_fill(&step.words), inner);
    words.truncate(TOUR_LINES);
    // Frame (2) + words + the key line + buttons.
    let h = u16::try_from(words.len()).unwrap_or(2).saturating_add(4);
    let room = super::tutorial::under_bar(area);
    let Some((rect, tail_top)) = super::tutorial::place_clear(room, lit, &keep, w, h) else {
        return;
    };
    frame.render_widget(Clear, rect);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Thick)
        .border_style(Style::default().fg(theme.border_focus))
        .title(Span::styled(
            format!(" Tour · {} ", tour.title),
            theme.accented(),
        ))
        .style(Style::default().bg(theme.surface).fg(theme.text));
    let body = block.inner(rect);
    frame.render_widget(block, rect);
    hits.push(rect, HitTarget::Overlay);
    hits.note(LIVE_NOTE, TOUR_BOX, LayoutNote::Area(rect));
    let text_rect = Rect {
        x: body.x.saturating_add(1),
        width: body.width.saturating_sub(2),
        height: body.height.saturating_sub(2),
        ..body
    };
    let lines: Vec<Line> = words
        .into_iter()
        .map(|l| Line::styled(l, Style::default().fg(theme.text)))
        .collect();
    frame.render_widget(Paragraph::new(lines), text_rect);
    // The row above the buttons: any key carries on (the tour takes none).
    let hint_y = body.bottom().saturating_sub(2);
    if hint_y > text_rect.y {
        let hint = "any key carries on";
        frame.buffer_mut().set_stringn(
            text_rect.x,
            hint_y,
            ellipsize(hint, text_rect.width),
            usize::from(text_rect.width),
            theme.muted(),
        );
    }
    let row = Rect::new(
        text_rect.x,
        body.bottom().saturating_sub(1),
        text_rect.width,
        1,
    );
    let left = [("[ OK ]", TutorialCmd::TourNext)];
    let right = [("[ Don't show again ]", TutorialCmd::TipNever)];
    let buf = frame.buffer_mut();
    let style = theme.button(false, false);
    let mut x = row.x;
    for (label, cmd) in left {
        let lw = width(label);
        buf.set_stringn(x, row.y, label, usize::from(lw), theme.button(false, true));
        hits.push(
            Rect::new(x, row.y, lw, 1),
            HitTarget::Button(Box::new(Action::Tutorial(cmd))),
        );
        x = x.saturating_add(lw).saturating_add(2);
    }
    let total: u16 = right
        .iter()
        .map(|(l, _)| width(l).saturating_add(2))
        .sum::<u16>()
        .saturating_sub(2);
    let mut rx = row.right().saturating_sub(total).max(x);
    for (label, cmd) in right {
        let lw = width(label);
        if rx.saturating_add(lw) > row.right() {
            break;
        }
        buf.set_stringn(rx, row.y, label, usize::from(lw), style);
        hits.push(
            Rect::new(rx, row.y, lw, 1),
            HitTarget::Button(Box::new(Action::Tutorial(cmd))),
        );
        rx = rx.saturating_add(lw).saturating_add(2);
    }
    // The tail, set into the edge facing the anchor when it touches it.
    let touching = |a: &Rect| {
        rect.x < a.right() && a.x < rect.right() && (rect.bottom() == a.y || rect.y == a.bottom())
    };
    if let Some(a) = lit.filter(touching) {
        let tx = (a.x + a.width / 2).clamp(rect.x + 2, rect.right().saturating_sub(3));
        let plain = theme.glyphs == Glyphs::Plain;
        let (glyph, ty) = if tail_top {
            (if plain { "^" } else { "▲" }, rect.y)
        } else {
            (
                if plain { "v" } else { "▼" },
                rect.bottom().saturating_sub(1),
            )
        };
        if let Some(cell) = buf.cell_mut(Position::new(tx, ty)) {
            cell.set_symbol(glyph);
            cell.set_style(Style::default().fg(theme.border_focus).bg(theme.surface));
        }
    }
}
