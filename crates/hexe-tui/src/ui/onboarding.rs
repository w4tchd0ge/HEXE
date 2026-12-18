//! The first-run walkthrough overlay (J3, `docs/ux/onboarding.md`): a step
//! strip, the step's body (scrolls when it does not fit) and a button row.
//!
//! ```text
//! ┏ First-run walkthrough · 2 of 4 ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
//! ┃ 1 Authorized use  ›  2 Trust the CA  ›  3 Proxy settings  ›  4 Check       ┃
//! ┃                                                                            ┃
//! ┃ CA file     /home/me/.local/state/hexe/ca/hexe-ca-cert.pem                 ┃
//! ┃ …                                                                          ┃
//! ┃ [ ◂ Back ]                               [ Copy commands ]  [ Next ▸ ]     ┃
//! ┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━ Enter next · Esc close ━┛
//! ```
//!
//! It covers the body rows (tab bar and status bar stay visible) at most
//! [`MAX_WIDTH`]×[`MAX_HEIGHT`], centred; below the minimum terminal size
//! it takes the whole screen. Every control is a [`HitTarget::Button`]
//! carrying a [`WalkCmd`]; the body is a [`HitTarget::Overlay`] (the wheel
//! scrolls it) and its geometry goes back to the state through a layout
//! note ([`WALK_NOTE`]).

use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use ratatui::Frame;

use super::overlay::command_rows;
use super::{ellipsize, width, word_wrap, MIN_HEIGHT};
use crate::action::Action;
use crate::app::AppState;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::onboarding::{self, Block, Mark, Platform, Step, WalkCmd, Walkthrough};

/// Widest the overlay gets.
pub const MAX_WIDTH: u16 = 84;
/// Tallest the overlay gets (a tall terminal gets it centred, not a
/// mostly empty box).
pub const MAX_HEIGHT: u16 = 26;
/// The "tool" index of the body's layout note (no tool has it).
pub const WALK_NOTE: usize = usize::MAX - 2;
/// Cells of a field or status label column.
const LABEL: u16 = 12;

/// One body line, laid out.
#[derive(Debug, Clone, PartialEq)]
pub enum BodyLine {
    /// Drawn as is.
    Text(Line<'static>),
    /// A row of platform chips: each with its platform and x offset.
    Chips(Vec<(Platform, u16, String)>),
}

/// The overlay's rect in `area`.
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

/// `s` safe to draw: hidden characters and controls as `·` (paths come
/// from disk).
pub(crate) fn clean(s: &str) -> String {
    s.chars()
        .map(|c| {
            if hexe_core::http::display::is_hidden_char(c) || c.is_control() {
                '·'
            } else {
                c
            }
        })
        .collect()
}

/// `text` wrapped to `w` cells under a `label` column of [`LABEL`] cells
/// (the value never cut: a path is shown whole).
fn labelled(label: Span<'static>, text: &str, style: Style, w: u16) -> Vec<Line<'static>> {
    let room = w.saturating_sub(LABEL).max(8);
    word_wrap(&clean(text), room)
        .into_iter()
        .enumerate()
        .map(|(i, row)| {
            let head = if i == 0 {
                let pad = usize::from(LABEL.saturating_sub(width(&label.content)));
                Span::styled(format!("{}{}", label.content, " ".repeat(pad)), label.style)
            } else {
                Span::raw(" ".repeat(usize::from(LABEL)))
            };
            Line::from(vec![head, Span::styled(row, style)])
        })
        .collect()
}

/// The platform chips flowed into rows of `w` cells.
fn chips(w: u16) -> Vec<BodyLine> {
    let mut rows = Vec::new();
    let mut row: Vec<(Platform, u16, String)> = Vec::new();
    let mut x = 0u16;
    for p in Platform::ALL {
        // A button look (J3 UX review #2); the shown one is filled.
        let text = format!("[{}]", p.title());
        let cw = width(&text);
        if x > 0 && x.saturating_add(cw) > w {
            rows.push(BodyLine::Chips(std::mem::take(&mut row)));
            x = 0;
        }
        row.push((p, x, text));
        x = x.saturating_add(cw).saturating_add(1);
    }
    if !row.is_empty() {
        rows.push(BodyLine::Chips(row));
    }
    rows
}

/// The body of `walk`'s step laid out for `w` cells.
pub fn body(state: &AppState, walk: &Walkthrough, w: u16) -> Vec<BodyLine> {
    let facts = state.walk_facts();
    let mut blocks = onboarding::content(walk.step, walk.platform, &facts, walk.acknowledged);
    if walk.step == Step::TrustCa {
        // The platform tabs sit after the file and its caution.
        let at = blocks
            .iter()
            .position(|b| *b == Block::Blank)
            .map_or(blocks.len(), |i| i + 1);
        let mut tail = blocks.split_off(at);
        let mut out: Vec<BodyLine> = Vec::new();
        out.extend(lay_out(state, &blocks, w));
        out.extend(chips(w));
        out.push(BodyLine::Text(Line::raw("")));
        out.extend(lay_out(state, &std::mem::take(&mut tail), w));
        return out;
    }
    lay_out(state, &blocks, w)
}

/// `blocks` as lines of `w` cells.
fn lay_out(state: &AppState, blocks: &[Block], w: u16) -> Vec<BodyLine> {
    let theme = &state.theme;
    let text = Style::default().fg(theme.text);
    let mut out = Vec::new();
    for b in blocks {
        match b {
            Block::Text(t) => out.extend(
                word_wrap(t, w)
                    .into_iter()
                    .map(|r| BodyLine::Text(Line::styled(r, text))),
            ),
            Block::Note(t) => out.extend(
                word_wrap(&clean(t), w)
                    .into_iter()
                    .map(|r| BodyLine::Text(Line::styled(r, theme.muted()))),
            ),
            Block::Field(label, value) => out.extend(
                labelled(
                    Span::styled(*label, theme.muted()),
                    value,
                    theme.accented(),
                    w,
                )
                .into_iter()
                .map(BodyLine::Text),
            ),
            Block::Command(cmd) => {
                let prompt = if cmd.starts_with("Import-Certificate") {
                    "PS> "
                } else {
                    "$ "
                };
                for (i, row) in command_rows(cmd, prompt, w.saturating_sub(2))
                    .into_iter()
                    .enumerate()
                {
                    let cut = if i == 0 { prompt.len() } else { 2 };
                    let (head, rest) = row.split_at(cut.min(row.len()));
                    out.push(BodyLine::Text(Line::from(vec![
                        Span::styled(format!("  {head}"), theme.muted()),
                        Span::styled(rest.to_owned(), theme.key_label()),
                    ])));
                }
            }
            Block::Status(mark, label, value) => {
                let (glyph, color) = match mark {
                    Mark::Ok => ("✓", theme.ok),
                    Mark::Wait => ("…", theme.text_muted),
                    Mark::Bad => ("✗", theme.danger),
                };
                let head = Span::styled(
                    format!("{glyph} {label}"),
                    Style::default().fg(color).add_modifier(Modifier::BOLD),
                );
                let style = match mark {
                    Mark::Wait => theme.muted(),
                    _ => Style::default().fg(color),
                };
                out.extend(
                    labelled(head, value, style, w)
                        .into_iter()
                        .map(BodyLine::Text),
                );
            }
            Block::Blank => out.push(BodyLine::Text(Line::raw(""))),
        }
    }
    out
}

/// The step strip: `1 Authorized use  ›  2 Trust the CA  ›  …`, or the
/// numbers only and the current title when that does not fit.
fn strip(state: &AppState, walk: &Walkthrough, r: Rect, frame: &mut Frame, hits: &mut HitMap) {
    let theme = &state.theme;
    let full = |s: Step| format!("{} {}", s.index() + 1, s.title());
    let sep = "  ›  ";
    let total: u16 = Step::ALL
        .iter()
        .map(|s| width(&full(*s)))
        .sum::<u16>()
        .saturating_add(width(sep) * 3);
    let compact = total > r.width;
    let mut x = r.x;
    for (i, s) in Step::ALL.iter().enumerate() {
        if i > 0 {
            let gap = if compact { " · " } else { sep };
            frame.render_widget(
                Paragraph::new(Span::styled(gap, theme.muted())),
                Rect::new(x, r.y, width(gap).min(r.right().saturating_sub(x)), 1),
            );
            x = x.saturating_add(width(gap));
        }
        let label = if compact {
            format!("{}", s.index() + 1)
        } else {
            full(*s)
        };
        let reachable = *s == Step::Authorized || walk.acknowledged;
        let style = if *s == walk.step {
            theme.selected().add_modifier(Modifier::BOLD)
        } else if reachable {
            Style::default().fg(theme.accent)
        } else {
            Style::default().fg(theme.text_disabled)
        };
        let lw = width(&label).min(r.right().saturating_sub(x));
        if lw == 0 {
            break;
        }
        let cell = Rect::new(x, r.y, lw, 1);
        frame.render_widget(Paragraph::new(Span::styled(label, style)), cell);
        if reachable && *s != walk.step {
            hits.push(
                cell,
                HitTarget::Button(Box::new(Action::Walkthrough(WalkCmd::Go(*s)))),
            );
        }
        x = x.saturating_add(lw);
    }
    if compact {
        let title = format!("   {}", walk.step.title());
        let room = r.right().saturating_sub(x);
        frame.render_widget(
            Paragraph::new(Span::styled(ellipsize(&title, room), theme.accented())),
            Rect::new(x, r.y, room, 1),
        );
    }
}

/// The buttons of the current step: `(label, command, primary)`; the
/// first goes left, the rest right.
fn buttons(
    state: &AppState,
    walk: &Walkthrough,
) -> (Option<&'static str>, Vec<(String, WalkCmd, bool)>) {
    let back = (walk.step != Step::Authorized).then_some("[ ◂ Back ]");
    let mut right = Vec::new();
    let facts = state.walk_facts();
    // Playtest B4: HEXE's own browser, before the step's own controls.
    if walk.offers_browser(&facts) {
        right.push((
            "[ Open HEXE's browser ]".to_owned(),
            WalkCmd::Browser,
            false,
        ));
    }
    if let Some((_, what)) = onboarding::copy_text(walk.step, walk.platform, &facts) {
        right.push((format!("[ Copy {what} ]"), WalkCmd::Copy, false));
    }
    let primary = match walk.step {
        Step::Authorized if !walk.acknowledged => "[ I understand ]",
        Step::Check => "[ Done ]",
        _ => "[ Next ▸ ]",
    };
    let cmd = if walk.step == Step::Check {
        WalkCmd::Close
    } else {
        WalkCmd::Next
    };
    right.push((primary.to_owned(), cmd, true));
    (back, right)
}

/// Draws the walkthrough `walk` over `area`.
pub fn render(
    state: &AppState,
    walk: &Walkthrough,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
) {
    let theme = &state.theme;
    let rect = rect(area);
    frame.render_widget(Clear, rect);
    let title = format!(
        "First-run walkthrough · {} of {}",
        walk.step.index() + 1,
        Step::ALL.len()
    );
    // The `b` key is named where the line still leaves the border's
    // scroll cue its cells (the body names it at every width).
    let offers = walk.offers_browser(&state.walk_facts()) && rect.width >= 78;
    let keys = if walk.step == Step::Authorized && !walk.acknowledged {
        " Enter I understand · Esc: ask again next start "
    } else if walk.step == Step::TrustCa && offers {
        " b HEXE's browser · Tab platform · c copy · Enter next · Esc close "
    } else if walk.step == Step::TrustCa {
        " Tab platform · c copy · Enter next · Esc close "
    } else if walk.step == Step::Proxy && offers {
        " b HEXE's browser · c copy · Enter next · Esc close "
    } else if walk.step == Step::Check {
        " Enter done · Esc close "
    } else {
        " Enter next · Esc close "
    };
    let block = super::overlay::overlay_block(state, &title)
        .title_bottom(Line::styled(keys, theme.muted()).alignment(Alignment::Right));
    let inner = block.inner(rect);
    hits.push(rect, HitTarget::Overlay);
    if inner.height < 4 || inner.width < 8 {
        frame.render_widget(block, rect);
        return;
    }
    let content = Rect {
        x: inner.x + 1,
        width: inner.width.saturating_sub(2),
        ..inner
    };
    strip(
        state,
        walk,
        Rect {
            height: 1,
            ..content
        },
        frame,
        hits,
    );

    // Body: under the strip and a blank row, over a blank row and the
    // buttons.
    let body = Rect {
        y: content.y + 2,
        height: content.height.saturating_sub(4).max(1),
        ..content
    };
    hits.note(WALK_NOTE, 0, LayoutNote::Area(body));
    let lines = self::body(state, walk, body.width);
    let rows = usize::from(body.height);
    let offset = walk.scroll.min(lines.len().saturating_sub(rows));
    let block = if lines.len() > rows {
        let more = lines.len().saturating_sub(offset + rows);
        let mut cue = Vec::new();
        if offset > 0 {
            cue.push(format!("↑ {offset} above"));
        }
        if more > 0 {
            cue.push(format!("↓ {more} more"));
        }
        if cue.is_empty() {
            block
        } else {
            block.title_bottom(Line::styled(
                format!(" {} ", cue.join(" · ")),
                theme.muted(),
            ))
        }
    } else {
        block
    };
    frame.render_widget(block, rect);
    // A3: the body's scroll bar, on the right border beside it.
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
    for (i, line) in lines.iter().skip(offset).take(rows).enumerate() {
        let y = body.y.saturating_add(u16::try_from(i).unwrap_or(u16::MAX));
        match line {
            BodyLine::Text(l) => {
                frame.render_widget(
                    Paragraph::new(l.clone()),
                    Rect::new(body.x, y, body.width, 1),
                );
            }
            BodyLine::Chips(chips) => {
                for (p, x, text) in chips {
                    let cx = body.x.saturating_add(*x);
                    let cw = width(text).min(body.right().saturating_sub(cx));
                    if cw == 0 {
                        continue;
                    }
                    let style = theme.button(false, *p == walk.platform);
                    let r = Rect::new(cx, y, cw, 1);
                    frame.render_widget(Paragraph::new(Span::styled(text.clone(), style)), r);
                    if *p != walk.platform {
                        hits.push(
                            r,
                            HitTarget::Button(Box::new(Action::Walkthrough(WalkCmd::Platform(*p)))),
                        );
                    }
                }
            }
        }
    }

    // Buttons on the last row: Back left, the rest right.
    let y = content.bottom().saturating_sub(1);
    if y <= body.y {
        return;
    }
    let gap = 2u16;
    let (back, mut right) = buttons(state, walk);
    // Back is drawn first and its width is reserved; the right buttons never
    // start before it ends (QA-270: they used to clamp to `content.x` and
    // overdraw Back at 40x10).
    let back_end = if let Some(label) = back {
        let bw = width(label).min(content.width);
        let r = Rect::new(content.x, y, bw, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(label, theme.button(false, false))),
            r,
        );
        hits.push(
            r,
            HitTarget::Button(Box::new(Action::Walkthrough(WalkCmd::Back))),
        );
        content.x.saturating_add(bw).saturating_add(gap)
    } else {
        content.x
    };
    let row_width = |right: &[(String, WalkCmd, bool)]| -> u16 {
        right
            .iter()
            .map(|(l, _, _)| width(l))
            .sum::<u16>()
            .saturating_add(gap * u16::try_from(right.len().saturating_sub(1)).unwrap_or(0))
    };
    // Not enough room beside Back for every right button: drop the
    // secondary ones (Copy) first, keeping the primary legible (QA-270).
    let avail = content.right().saturating_sub(back_end);
    while row_width(&right) > avail && right.len() > 1 {
        let Some(pos) = right.iter().position(|(_, _, primary)| !*primary) else {
            break;
        };
        right.remove(pos);
    }
    let total = row_width(&right);
    let mut x = content.right().saturating_sub(total).max(back_end);
    for (label, cmd, primary) in right {
        let w = width(&label).min(content.right().saturating_sub(x));
        if w == 0 {
            break;
        }
        let r = Rect::new(x, y, w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(label, theme.button(false, primary))),
            r,
        );
        // The acknowledgement and Done confirm: they fire on release.
        let target = if primary {
            HitTarget::ReleaseButton(Box::new(Action::Walkthrough(cmd)))
        } else {
            HitTarget::Button(Box::new(Action::Walkthrough(cmd)))
        };
        hits.push(r, target);
        x = x.saturating_add(w).saturating_add(gap);
    }
}

pub mod colours;
pub mod terminal;

#[cfg(test)]
mod tests;
