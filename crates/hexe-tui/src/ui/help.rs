//! The keybinding help overlay (`?`): a filter line, the focus chain it
//! describes, and the scrolling list of [`crate::help::Line`]s.
//!
//! ```text
//! ┏ Keyboard shortcuts ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
//! ┃› Type to filter keys and actions                                     ┃
//! ┃ Here: global > recast > editor                                     ┃
//! ┃                                                                      ┃
//! ┃ Recast                                                             ┃
//! ┃   Cast request ······························ Ctrl+Space  F5         ┃
//! ┃   Next request in history ················· Alt+→  Ctrl+Shift+. (kitty)
//! ┗ ↓ 192 more ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━ Esc close ━┛
//! ```
//!
//! It covers the body rows (the tab bar and status bar stay visible) at
//! most [`HELP_MAX_WIDTH`] wide; below the minimum terminal size it takes
//! the whole screen. Rows put the keys right-aligned after a dotted
//! leader; keys that do not fit drop from the right, then the title is
//! cut. The body is one [`HitTarget::Overlay`] (the wheel scrolls it) and
//! its geometry goes back to the state through a layout note
//! ([`HELP_NOTE`]).

use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use ratatui::Frame;

use super::{ellipsize, width, MIN_HEIGHT};
use crate::action::Action;
use crate::app::AppState;
use crate::help::{self, Help, KeyText, Row};
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::chain_label;
use crate::keymap::Context;

/// Widest the overlay gets.
pub const HELP_MAX_WIDTH: u16 = 100;
/// The "tool" index of the help body's layout note (no tool has it).
pub const HELP_NOTE: usize = usize::MAX;
/// Cells between two keys of a row.
const KEY_GAP: &str = "  ";
/// Indent of a row under its heading.
const ROW_INDENT: u16 = 3;

/// Longest project name in the header, in cells.
const PROJECT_MAX: u16 = 32;

/// `s` cut from the left to at most `max` cells (`…/projects/acme`), so a
/// path keeps its most telling end. Hidden characters show as `·`.
fn left_cut(s: &str, max: u16) -> String {
    use unicode_width::UnicodeWidthChar;
    let clean: Vec<char> = s
        .chars()
        .map(|c| {
            if hexe_core::http::display::is_hidden_char(c) || c.is_control() {
                '·'
            } else {
                c
            }
        })
        .collect();
    let all: String = clean.iter().collect();
    if width(&all) <= max {
        return all;
    }
    let room = usize::from(max.saturating_sub(1));
    let mut used = 0usize;
    let mut tail: Vec<char> = Vec::new();
    for c in clean.iter().rev() {
        let w = c.width().unwrap_or(0);
        if used + w > room {
            break;
        }
        used += w;
        tail.push(*c);
    }
    tail.reverse();
    let mut out = String::from("…");
    out.extend(tail);
    out
}

/// The overlay's rect in `area`.
fn rect(area: Rect) -> Rect {
    let w = area.width.min(HELP_MAX_WIDTH);
    let (y, h) = if area.height >= MIN_HEIGHT {
        (area.y.saturating_add(1), area.height.saturating_sub(2))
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

/// Spans of `keys`, deliverable ones in the key style, the others dimmed
/// with `(kitty)`.
fn key_spans(state: &AppState, keys: &[KeyText]) -> Vec<Span<'static>> {
    let theme = &state.theme;
    let mut out = Vec::new();
    for k in keys {
        if !out.is_empty() {
            out.push(Span::raw(KEY_GAP));
        }
        if k.is_word() {
            // `no key` (PC3): a muted word, not a chord.
            out.push(Span::styled(k.label.clone(), theme.muted()));
        } else if k.deliverable {
            out.push(Span::styled(k.label.clone(), theme.key_label()));
        } else {
            out.push(Span::styled(
                format!("{} ({})", k.label, k.marker),
                Style::default().fg(theme.text_disabled),
            ));
        }
    }
    out
}

/// Cells of `spans`.
fn spans_w(spans: &[Span]) -> u16 {
    spans
        .iter()
        .map(|s| width(&s.content))
        .fold(0u16, u16::saturating_add)
}

/// One row: `   Title ········ Key  Key `.
fn row_line(state: &AppState, row: &Row, w: u16) -> Line<'static> {
    let theme = &state.theme;
    let indent = " ".repeat(usize::from(ROW_INDENT));
    let room = w.saturating_sub(ROW_INDENT + 1);
    // PC3: a muted note after the title (` · suggests F5`), given way
    // before the title is cut.
    let note = row.note.as_deref().map(|n| format!(" · {n}"));
    let titled = |title_room: u16| -> Vec<Span<'static>> {
        let title = ellipsize(&row.title, title_room);
        let left = title_room.saturating_sub(width(&title));
        let mut spans = vec![Span::styled(title, Style::default().fg(theme.text))];
        if let Some(n) = note.as_deref().filter(|_| left > 4) {
            spans.push(Span::styled(ellipsize(n, left), theme.muted()));
        }
        spans
    };
    if row.keys.is_empty() {
        let mut spans = vec![Span::raw(indent)];
        spans.extend(titled(room));
        return Line::from(spans);
    }
    // Drop keys from the right until the title keeps a useful width (or
    // only one key is left).
    let want_title = width(&row.title).min(24);
    let mut n = row.keys.len();
    let mut keys = key_spans(state, &row.keys);
    while n > 1 && spans_w(&keys).saturating_add(want_title + 2) > room {
        n -= 1;
        keys = key_spans(state, row.keys.get(..n).unwrap_or_default());
    }
    let keys_w = spans_w(&keys);
    let title_room = room.saturating_sub(keys_w).saturating_sub(2);
    let title = titled(title_room);
    let dots = room
        .saturating_sub(spans_w(&title))
        .saturating_sub(keys_w)
        .saturating_sub(2);
    let mut spans = vec![Span::raw(indent)];
    spans.extend(title);
    spans.extend([
        Span::raw(" "),
        Span::styled(
            "·".repeat(usize::from(dots)),
            Style::default().fg(theme.border),
        ),
        Span::raw(" "),
    ]);
    if keys_w > room {
        // Even one key does not fit: cut it.
        let text: String = keys.iter().map(|s| s.content.as_ref()).collect();
        spans.truncate(1);
        spans.push(Span::styled(ellipsize(&text, room), theme.key_label()));
    } else {
        spans.extend(keys);
    }
    Line::from(spans)
}

/// Draws the help overlay for `h` over `area`.
pub fn render(state: &AppState, h: &Help, area: Rect, frame: &mut Frame, hits: &mut HitMap) {
    let theme = &state.theme;
    let mut rect = rect(area);
    // The palette's rule (J1 UX review): the bottom border never lands on
    // a pane's bottom border row, where the two would read as one line.
    if area.height >= MIN_HEIGHT && rect.height > 3 {
        let bottom = rect.y.saturating_add(rect.height).saturating_sub(1);
        if super::overlay::meets_border(frame.buffer_mut(), rect, bottom) {
            rect.height -= 1;
        }
    }
    frame.render_widget(Clear, rect);
    let src = state.help_source();
    let lines = help::content(&src, &h.query);
    let block = super::overlay::overlay_block(state, "Keyboard shortcuts")
        .title_bottom(Line::styled(" Esc close ", theme.muted()).alignment(Alignment::Right));
    let inner = block.inner(rect);
    hits.push(rect, HitTarget::Overlay);
    // QA-2052: ` Esc close ` in the bottom border closes it on a click (as
    // a click outside does).
    let close_w = super::width(" Esc close ");
    if rect.height >= 2 && rect.width > close_w + 2 {
        hits.push(
            Rect::new(
                rect.right().saturating_sub(1 + close_w),
                rect.bottom().saturating_sub(1),
                close_w,
                1,
            ),
            HitTarget::Button(Box::new(Action::Cancel)),
        );
    }
    hits.name(rect, crate::tutorial::anchor::Region::Help);
    if inner.height == 0 || inner.width == 0 {
        frame.render_widget(block, rect);
        return;
    }

    // Filter line, cursor at its end.
    // The shared one-line input (E8): caret, selection, scrolled window.
    crate::line_input::render_row(
        &h.query,
        Span::styled("› ", theme.accented()),
        "Type to filter keys and actions",
        inner,
        Style::default().fg(theme.text),
        true,
        theme,
        frame,
    );

    // The open project (`projects.md` §7), then the chain it describes,
    // when there is room for them.
    // Both sit at column 1 like the group headings, and a blank row ends
    // the header so it does not read as the first group (J1 UX review).
    let mut top = inner.y.saturating_add(1);
    if let Some(p) = src.project.as_ref().filter(|_| inner.height >= 8) {
        let name = super::project_name(&p.name, PROJECT_MAX);
        let mut spans = vec![Span::styled(format!(" Project {name}"), theme.muted())];
        if let Some(dir) = &p.dir {
            // ` Project ` and ` · `.
            let used = width(&name).saturating_add(9 + 3);
            let room = inner.width.saturating_sub(used);
            if room > 4 {
                spans.push(Span::styled(
                    format!(" · {}", left_cut(dir, room)),
                    theme.muted(),
                ));
            }
        }
        frame.render_widget(
            Paragraph::new(Line::from(spans)),
            Rect::new(inner.x, top, inner.width, 1),
        );
        top = top.saturating_add(1);
    }
    if inner.height >= 6 {
        let here = format!(" Here: {}", chain_label(&src.chain));
        frame.render_widget(
            Paragraph::new(Span::styled(ellipsize(&here, inner.width), theme.muted())),
            Rect::new(inner.x, top, inner.width, 1),
        );
        top = top.saturating_add(2);
    }
    let body = Rect {
        y: top,
        height: inner.height.saturating_sub(top - inner.y),
        ..inner
    };
    hits.note(HELP_NOTE, 0, LayoutNote::Area(body));

    let rows = usize::from(body.height);
    let offset = h.scroll.min(lines.len().saturating_sub(rows));
    // What is off screen, in the bottom border, when the list scrolls:
    // `↑ 12 above · ↓ 192 more` (J1 UX review: not `1–18 of 210`, which
    // reads as a count of shortcuts).
    let block = if lines.len() > rows && rows > 0 {
        let more = lines.len().saturating_sub(offset + rows);
        let mut cue = Vec::new();
        if offset > 0 {
            cue.push(format!("↑ {offset} above"));
        }
        if more > 0 {
            cue.push(format!("↓ {more} more"));
        }
        block.title_bottom(Line::styled(
            format!(" {} ", cue.join(" · ")),
            theme.muted(),
        ))
    } else {
        block
    };
    frame.render_widget(block, rect);
    if body.height == 0 {
        return;
    }
    // A3: the body's scroll bar, on the frame.
    crate::ui::kit::scrollbar::overlay(
        rect,
        body,
        0,
        lines.len(),
        offset,
        frame.buffer_mut(),
        hits,
        theme,
    );
    if lines.is_empty() {
        // The palette also finds actions without a key (J1 UX review).
        let palette = state
            .labeler()
            .primary_compact(&Action::CommandPalette, &[Context::Palette])
            .map_or_else(
                || "the palette searches every action".to_owned(),
                |k| format!("{k} searches every action"),
            );
        let text = format!(
            " No keys match \"{}\" · Backspace edits · {palette}",
            h.query.text()
        );
        frame.render_widget(
            Paragraph::new(Span::styled(ellipsize(&text, body.width), theme.muted())),
            body,
        );
        return;
    }
    let w = body.width;
    for (i, line) in lines.iter().skip(offset).take(rows).enumerate() {
        let y = body.y.saturating_add(u16::try_from(i).unwrap_or(u16::MAX));
        let r = Rect::new(body.x, y, w, 1);
        let drawn = match line {
            help::Line::Blank => continue,
            help::Line::Divider(text) => {
                Line::styled(ellipsize(&format!(" ── {text} ──"), w), theme.muted())
            }
            help::Line::Heading(title) => Line::styled(
                ellipsize(&format!(" {title}"), w),
                Style::default()
                    .fg(theme.accent)
                    .add_modifier(Modifier::BOLD),
            ),
            help::Line::Row(row) => {
                // The walkthrough row is a button (J3: reopen from Help).
                if row.title == help::WALKTHROUGH_ROW {
                    hits.push(
                        r,
                        HitTarget::Button(Box::new(Action::Walkthrough(
                            crate::onboarding::WalkCmd::Open,
                        ))),
                    );
                }
                if row.title == help::SETUP_ROW {
                    hits.push(
                        r,
                        HitTarget::Button(Box::new(Action::Setup(crate::setup::SetupCmd::Open))),
                    );
                }
                if row.title == help::COLOURS_ROW {
                    hits.push(
                        r,
                        HitTarget::Button(Box::new(Action::Colours(
                            crate::onboarding::colours::ColCmd::Choose,
                        ))),
                    );
                }
                if row.title == help::TERMINAL_ROW {
                    hits.push(
                        r,
                        HitTarget::Button(Box::new(Action::Terminal(
                            crate::onboarding::terminal::TermCmd::Choose,
                        ))),
                    );
                }
                row_line(state, row, w)
            }
            help::Line::Aside(text) => {
                let room = w.saturating_sub(ROW_INDENT + 3);
                Line::styled(
                    format!(
                        "{}↳ {}",
                        " ".repeat(usize::from(ROW_INDENT)),
                        ellipsize(text, room)
                    ),
                    Style::default().fg(theme.text_disabled),
                )
            }
        };
        frame.render_widget(Paragraph::new(drawn), r);
    }
}
