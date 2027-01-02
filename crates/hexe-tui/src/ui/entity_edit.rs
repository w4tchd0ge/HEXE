//! Drawing the tag and note dialogs (EG5b, TAGS, [`EditDialog`], spec P5b
//! mocks): a centred modal 64 cells wide at most (the screen minus 4
//! below that), `surface` with the `border_focus` frame and the bold
//! accent title every overlay has, the screen behind dimmed. Every tag and
//! note character is drawn through the escape model (a tag or note may
//! come from a plugin or an imported project). Pure: every control is a
//! click target carrying an [`EditClick`].

use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use ratatui::Frame;

use crate::action::Action;
use crate::app::AppState;
use crate::entity_edit::{EditClick, EditDialog, EditKind, Focus};
use crate::hit::{HitMap, HitTarget};
use crate::tools::proxy::columns;
use crate::ui::escape::escaped_text;

/// Widest a dialog gets (spec P5b: 64 cells).
pub const MAX_WIDTH: u16 = 64;
/// Most tag rows shown before the list scrolls.
const TAG_ROWS: usize = 8;
/// Most text rows of the note before it scrolls.
const NOTE_ROWS: usize = 8;
/// Fewest text rows of the note.
const NOTE_MIN_ROWS: usize = 3;

/// The dialog's box in `area`, `h` rows tall. Its top row is where the
/// tallest box of its kind (`tallest` rows) would be centred, so it stays
/// put while tags are added or removed and a note grows (EG5b review
/// item 7: `[ Remove ]` does not move from under the pointer).
fn place(area: Rect, h: u16, tallest: u16) -> Rect {
    let w = if area.width > MAX_WIDTH + 4 {
        MAX_WIDTH
    } else {
        area.width.saturating_sub(4).max(area.width.min(20))
    };
    let top = area.height.saturating_sub(tallest.max(h)) / 2;
    let h = h.min(area.height.saturating_sub(top));
    Rect {
        x: area.x + area.width.saturating_sub(w) / 2,
        y: area.y + top,
        width: w,
        height: h,
    }
}

/// The tags dialog's height with `n` tags (rows, rule, Add, hint, buttons
/// and the border).
fn tags_height(n: usize) -> u16 {
    u16::try_from(n.clamp(1, TAG_ROWS) + 6).unwrap_or(u16::MAX)
}

/// Rows of the dialog on one tag: the field or the question, a blank, the
/// hint, the buttons and the border.
const NAME_HEIGHT: u16 = 6;

/// The note dialog's height with `n` text rows (text, blank, counter and
/// buttons, the border).
fn note_height(n: usize) -> u16 {
    u16::try_from(n.clamp(NOTE_MIN_ROWS, NOTE_ROWS) + 4).unwrap_or(u16::MAX)
}

/// `text`'s window of `cells` columns drawn escaped, scrolled so the caret
/// (`cursor`, a char index) shows, and the caret's column in it. Widths
/// are the escaped form's (QA: a bidi or zero-width character is drawn as
/// a wide `\u{…}` escape, so the raw width would misplace the caret).
fn escaped_view(text: &str, cursor: usize, cells: u16) -> (String, u16) {
    let glyphs: Vec<(String, usize)> = text
        .chars()
        .map(|c| {
            let shown = escaped_text(c.encode_utf8(&mut [0; 4]));
            let w = columns::cells(&shown);
            (shown, w)
        })
        .collect();
    let cursor = cursor.min(glyphs.len());
    let room = usize::from(cells.saturating_sub(1));
    let mut start = cursor;
    let mut before = 0usize;
    while start > 0 {
        let w = glyphs.get(start - 1).map_or(0, |g| g.1);
        if before + w > room {
            break;
        }
        before += w;
        start -= 1;
    }
    let mut shown = String::new();
    let mut used = 0usize;
    for (g, w) in glyphs.iter().skip(start) {
        if used + w > usize::from(cells) {
            break;
        }
        used += w;
        shown.push_str(g);
    }
    (
        shown,
        u16::try_from(before.min(usize::from(cells))).unwrap_or(cells),
    )
}

/// Draws `d` and records its click targets.
pub fn render(state: &AppState, d: &EditDialog, area: Rect, frame: &mut Frame, hits: &mut HitMap) {
    match d.kind {
        EditKind::Tags => tags(state, d, area, frame, hits),
        EditKind::Note => note(state, d, area, frame, hits),
        EditKind::Name => name(state, d, area, frame, hits),
    }
}

/// The frame and title; the inner area.
fn frame_of(
    state: &AppState,
    d: &EditDialog,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
) -> Rect {
    frame.render_widget(Clear, rect);
    let title = columns::fit(&escaped_text(&d.heading()), rect.width.saturating_sub(4));
    let block = super::overlay::overlay_block(state, &title);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    hits.push(rect, HitTarget::Overlay);
    hits.opens(crate::eyecandy::motion::Thing::Entry, rect);
    inner
}

/// One text row at `y` of `inner` (one cell of padding each side).
fn row(inner: Rect, y: u16) -> Rect {
    Rect::new(
        inner.x.saturating_add(1),
        y,
        inner.width.saturating_sub(2),
        1,
    )
}

fn tags(state: &AppState, d: &EditDialog, area: Rect, frame: &mut Frame, hits: &mut HitMap) {
    let theme = &state.theme;
    let n = d.tags.len().clamp(1, TAG_ROWS);
    // The suggestions' rows: as many whatever is typed, so nothing moves.
    let offers = u16::try_from(d.suggestion_rows()).unwrap_or(0);
    let most = match offers {
        0 => 0,
        _ => u16::try_from(hexe_core::tag::MAX_SUGGESTIONS).unwrap_or(0),
    };
    let rect = place(area, tags_height(n) + offers, tags_height(TAG_ROWS) + most);
    let inner = frame_of(state, d, rect, frame, hits);
    if inner.height < 5 || inner.width < 16 {
        return;
    }
    // On a short screen the suggestions give way before the list does.
    let list_rows = usize::from(inner.height.saturating_sub(4)).min(n).max(1);
    let offers = offers.min(
        inner
            .height
            .saturating_sub(4)
            .saturating_sub(u16::try_from(list_rows).unwrap_or(0)),
    );
    let r = |y: u16| row(inner, y);
    let y = inner.y;
    if !d.loaded {
        put(frame, r(y), "Loading…", theme.muted());
    } else if d.tags.is_empty() {
        put(frame, r(y), "No tags yet", theme.muted());
    } else {
        // Scrolled so the selected row shows.
        let top = d.sel.saturating_sub(list_rows.saturating_sub(1));
        for (i, (tag, valid)) in d.tag_rows().enumerate().skip(top).take(list_rows) {
            let rr = r(y + u16::try_from(i - top).unwrap_or(0));
            let selected = i == d.sel;
            let focused = selected && d.focus == Focus::List;
            let base = if focused {
                theme.selected()
            } else {
                Style::default().fg(theme.text)
            };
            let marker = if selected { "▸ " } else { "  " };
            let marker_style = if focused {
                base.fg(theme.accent).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme.text_muted)
            };
            let remove = "[ Remove ]";
            let rw = u16::try_from(columns::cells(remove)).unwrap_or(0);
            let room = rr
                .width
                .saturating_sub(2 + if selected { rw + 1 } else { 0 });
            // A tag that breaks the grammar (a plugin's) shows escaped and
            // muted: it can be removed, not edited.
            let style = if valid {
                base
            } else {
                base.fg(theme.text_muted)
            };
            let some = d
                .partial
                .get(tag)
                .map(|n| format!(" · {n} of {}", d.rows()))
                .unwrap_or_default();
            let some_w = u16::try_from(columns::cells(&some)).unwrap_or(0);
            let mut shown = columns::fit(&escaped_text(tag), room.saturating_sub(some_w));
            shown.push_str(&some);
            let pad =
                usize::from(rr.width.saturating_sub(2)).saturating_sub(columns::cells(&shown));
            frame.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::styled(marker, marker_style),
                    Span::styled(shown, style),
                    Span::styled(" ".repeat(pad), base),
                ])),
                rr,
            );
            let at = u16::try_from(i).unwrap_or(u16::MAX);
            hits.push(
                rr,
                HitTarget::Button(Box::new(Action::EntityEditClick(EditClick::Tag(at)))),
            );
            if selected {
                let b = Rect::new(rr.right().saturating_sub(rw), rr.y, rw.min(rr.width), 1);
                frame.render_widget(
                    Paragraph::new(Span::styled(remove, theme.button(true, focused))),
                    b,
                );
                hits.push(
                    b,
                    HitTarget::ReleaseButton(Box::new(Action::EntityEditClick(EditClick::Remove))),
                );
            }
        }
    }
    let mut y = inner.y + u16::try_from(list_rows).unwrap_or(0);
    let rr = r(y);
    put(
        frame,
        rr,
        &"─".repeat(usize::from(rr.width)),
        Style::default().fg(theme.border),
    );
    y += 1;
    field_row(state, d, "Add: ", r(y), frame, hits);
    y += 1;
    suggestions(
        state,
        d,
        Rect {
            height: offers,
            ..r(y)
        },
        frame,
        hits,
    );
    y += offers;
    hint_row(state, d, r(y), frame);
    let by = inner.y + inner.height - 1;
    buttons(
        state,
        &[("[ Done ]", EditClick::Done, d.focus == Focus::Primary, true)],
        row(inner, by),
        frame,
        hits,
    );
}

/// `label` and the field after it.
fn field_row(
    state: &AppState,
    d: &EditDialog,
    label: &str,
    rr: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
) {
    let theme = &state.theme;
    let lw = u16::try_from(columns::cells(label)).unwrap_or(0);
    let field = Rect {
        x: rr.x + lw,
        width: rr.width.saturating_sub(lw),
        ..rr
    };
    let label_style = if d.focus == Focus::Field {
        theme.accented()
    } else {
        Style::default().fg(theme.text)
    };
    put(frame, Rect { width: lw, ..rr }, label, label_style);
    let (shown, caret) = escaped_view(d.add.text(), d.add.cursor(), field.width.saturating_sub(1));
    put(frame, field, &shown, Style::default().fg(theme.text));
    hits.push(
        rr,
        HitTarget::Button(Box::new(Action::EntityEditClick(EditClick::Field))),
    );
    if d.focus == Focus::Field && d.waiting.is_none() && state.eyecandy.entry_reached(hits, field.y)
    {
        frame.set_cursor_position(Position::new(field.x.saturating_add(caret), field.y));
    }
}

/// The names used before, one a row in `area`, the picked one on the
/// selection band.
fn suggestions(state: &AppState, d: &EditDialog, area: Rect, frame: &mut Frame, hits: &mut HitMap) {
    let theme = &state.theme;
    let names = d.suggestions();
    for (i, (name, y)) in names.iter().zip(area.y..area.bottom()).enumerate() {
        let rr = Rect {
            y,
            height: 1,
            ..area
        };
        let picked = d.suggest.pick == Some(i);
        let (text, cue) = if picked {
            let base = theme.selected();
            (base, base.fg(theme.accent).add_modifier(Modifier::BOLD))
        } else {
            (theme.muted(), theme.muted())
        };
        let shown = columns::fit(&escaped_text(name), rr.width.saturating_sub(5));
        let pad = usize::from(rr.width.saturating_sub(5)).saturating_sub(columns::cells(&shown));
        let marker = if picked { "   ▸ " } else { "     " };
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(marker, cue),
                Span::styled(shown, text),
                Span::styled(" ".repeat(pad), text),
            ])),
            rr,
        );
        let at = u16::try_from(i).unwrap_or(u16::MAX);
        hits.push(
            rr,
            HitTarget::Button(Box::new(Action::EntityEditClick(EditClick::Suggest(at)))),
        );
    }
}

/// The hint, or why what is typed cannot be used.
fn hint_row(state: &AppState, d: &EditDialog, rr: Rect, frame: &mut Frame) {
    let theme = &state.theme;
    let (hint, warn) = if d.waiting.is_some() && d.loaded && !d.closing {
        ("Saving…".to_owned(), false)
    } else {
        d.tag_hint()
    };
    let style = if warn {
        Style::default().fg(theme.warn)
    } else {
        theme.muted()
    };
    put(frame, rr, &escaped_text(&hint), style);
}

/// The dialog on one tag: its new name, or the question before it goes.
fn name(state: &AppState, d: &EditDialog, area: Rect, frame: &mut Frame, hits: &mut HitMap) {
    let theme = &state.theme;
    let rect = place(area, NAME_HEIGHT, NAME_HEIGHT);
    let inner = frame_of(state, d, rect, frame, hits);
    if inner.height < 4 || inner.width < 16 {
        return;
    }
    let r = |k: u16| row(inner, inner.y + k);
    let labels = if d.confirm_clear {
        let text = Style::default().fg(theme.text);
        put(frame, r(0), "Take this tag off everything?", text);
        let what = "Every request and Map entity stays; only the tag goes.";
        put(frame, r(1), what, theme.muted());
        if d.waiting.is_some() || d.error.is_some() {
            hint_row(state, d, r(2), frame);
        }
        [
            (
                "[ Delete ]",
                EditClick::ConfirmClear,
                d.clear_focus_remove,
                true,
            ),
            ("[ Cancel ]", EditClick::Cancel, !d.clear_focus_remove, true),
        ]
    } else {
        field_row(state, d, "Name: ", r(0), frame, hits);
        hint_row(state, d, r(2), frame);
        [
            (
                "[ Rename ]",
                EditClick::Save,
                d.focus == Focus::Primary,
                true,
            ),
            (
                "[ Cancel ]",
                EditClick::Cancel,
                d.focus == Focus::Cancel,
                true,
            ),
        ]
    };
    buttons(state, &labels, r(inner.height - 1), frame, hits);
}

/// The note's text rows inside the dialog's `inner` area.
fn note_area(inner: Rect, text_rows: usize) -> Rect {
    Rect::new(
        inner.x.saturating_add(1),
        inner.y,
        inner.width.saturating_sub(2),
        u16::try_from(text_rows).unwrap_or(1),
    )
}

/// Where a click at (`column`, `row`) on a screen of `area` lands in the
/// note's text, for [`EditDialog::place_note`]: `(wrap width, text row,
/// cell column)`; `None` outside the text, while a question is up
/// or before the note loaded. The
/// same geometry [`note`] draws with (QA-EG5b-6: a click moves the caret).
pub fn note_click(
    state: &AppState,
    d: &EditDialog,
    area: Rect,
    column: u16,
    row: u16,
) -> Option<(u16, usize, u16)> {
    if d.kind != EditKind::Note || d.asks() || !d.loaded {
        return None;
    }
    let probe_w = place(area, 1, 1).width.saturating_sub(4).max(4);
    let rows = d.note.rows(probe_w);
    let rect = place(area, note_height(rows.len()), note_height(NOTE_ROWS));
    let title = columns::fit(&escaped_text(&d.heading()), rect.width.saturating_sub(4));
    let inner = super::overlay::overlay_block(state, &title).inner(rect);
    if inner.height < 3 || inner.width < 16 {
        return None;
    }
    let text_rows = usize::from(inner.height.saturating_sub(2)).max(1);
    let text = note_area(inner, text_rows);
    let inside = column >= text.x && column < text.right() && row >= text.y && row < text.bottom();
    if !inside {
        return None;
    }
    let (caret_row, _) = d.note.caret(&rows);
    let top = caret_row.saturating_sub(text_rows.saturating_sub(1));
    let at = top + usize::from(row - text.y);
    // Below the last row: the end of the last row.
    let at = at.min(rows.len().saturating_sub(1));
    Some((probe_w, at, column - text.x))
}

fn note(state: &AppState, d: &EditDialog, area: Rect, frame: &mut Frame, hits: &mut HitMap) {
    let theme = &state.theme;
    let probe_w = place(area, 1, 1).width.saturating_sub(4).max(4);
    let rows = d.note.rows(probe_w);
    let rect = place(area, note_height(rows.len()), note_height(NOTE_ROWS));
    let inner = frame_of(state, d, rect, frame, hits);
    if inner.height < 3 || inner.width < 16 {
        return;
    }
    let text_rows = usize::from(inner.height.saturating_sub(2)).max(1);
    let area_text = note_area(inner, text_rows);
    // QA-EG5b-6: a click in the text places the caret where it lands. The
    // text is the overlay's body here, so the click comes as a plain
    // `Click` the app maps through [`note_click`] (a button carries no
    // position).
    if d.asks() {
        let (question, what, yes, no) = if d.confirm_discard {
            (
                "Discard your changes?",
                "The note stays as it was.",
                "[ Discard ]",
                "[ Keep editing ]",
            )
        } else {
            (
                "Remove the note?",
                "Saving it empty removes it from this project.",
                "[ Remove ]",
                "[ Cancel ]",
            )
        };
        let text = Style::default().fg(theme.text);
        put(frame, row(inner, inner.y), question, text);
        put(frame, row(inner, inner.y + 1), what, theme.muted());
        // Review item 9: the yes looks like the no does when unfocused, not
        // disabled.
        let labels = [
            (yes, EditClick::ConfirmClear, d.clear_focus_remove, true),
            (no, EditClick::Cancel, !d.clear_focus_remove, true),
        ];
        let bar = row(inner, inner.y + inner.height - 1);
        buttons(state, &labels, bar, frame, hits);
        return;
    }
    if !d.loaded {
        put(frame, row(inner, inner.y), "Loading…", theme.muted());
    } else {
        let (caret_row, caret_col) = d.note.caret(&rows);
        let top = caret_row.saturating_sub(text_rows.saturating_sub(1));
        // Ctrl+A (E8): the selected text wears the selection tokens.
        let text_st = if d.note.all_selected() {
            theme.on_selection(Style::default().fg(theme.selection_fg))
        } else {
            Style::default().fg(theme.text)
        };
        for (k, r) in rows.iter().skip(top).take(text_rows).enumerate() {
            let y = area_text.y + u16::try_from(k).unwrap_or(0);
            let w = r.width.min(area_text.width);
            put(frame, Rect::new(area_text.x, y, w, 1), &r.shown, text_st);
        }
        let y = area_text.y + u16::try_from(caret_row - top).unwrap_or(0);
        if d.focus == Focus::Field && d.waiting.is_none() && state.eyecandy.entry_reached(hits, y) {
            frame.set_cursor_position(Position::new(area_text.x.saturating_add(caret_col), y));
        }
        // Review item 8: rows out of sight above or below say so, muted,
        // on the blank row under the text.
        let below = rows.len().saturating_sub(top + text_rows);
        if let Some(mark) = scroll_marker(top, below) {
            let y = area_text.bottom();
            if y < inner.y + inner.height - 1 {
                let r = row(inner, y);
                let w = u16::try_from(columns::cells(&mark)).unwrap_or(r.width);
                let at = Rect {
                    x: r.right().saturating_sub(w).max(r.x),
                    width: w.min(r.width),
                    ..r
                };
                put(frame, at, &mark, theme.muted());
            }
        }
    }
    let by = inner.y + inner.height - 1;
    let (counter, warn) = if d.waiting.is_some() && d.loaded && !d.closing {
        ("Saving…".to_owned(), false)
    } else {
        d.note_counter()
    };
    let style = if warn {
        Style::default().fg(theme.warn)
    } else {
        theme.muted()
    };
    let bar = row(inner, by);
    let save_ok = d.can_save();
    let labels = [
        (
            "[ Save ]",
            EditClick::Save,
            d.focus == Focus::Primary,
            save_ok,
        ),
        (
            "[ Cancel ]",
            EditClick::Cancel,
            d.focus == Focus::Cancel,
            true,
        ),
    ];
    let used = buttons(state, &labels, bar, frame, hits);
    put(
        frame,
        Rect {
            width: bar.width.saturating_sub(used + 1),
            ..bar
        },
        &escaped_text(&counter),
        style,
    );
}

/// The note's scroll marker: `↑ 2 lines above`, `↓ 5 more lines`, both
/// joined by ` · `, or `None` when every row shows.
pub fn scroll_marker(above: usize, below: usize) -> Option<String> {
    let lines = |n: usize| if n == 1 { "line" } else { "lines" };
    let mut parts = Vec::new();
    if above > 0 {
        parts.push(format!("↑ {above} {} above", lines(above)));
    }
    if below > 0 {
        parts.push(format!("↓ {below} more {}", lines(below)));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// Right-aligned buttons on `bar` (`(label, click, focused, enabled)`);
/// the cells they take.
fn buttons(
    state: &AppState,
    items: &[(&str, EditClick, bool, bool)],
    bar: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
) -> u16 {
    let theme = &state.theme;
    let gap = 2u16;
    let widths: Vec<u16> = items
        .iter()
        .map(|(t, ..)| u16::try_from(columns::cells(t)).unwrap_or(0))
        .collect();
    let total = widths.iter().sum::<u16>()
        + gap * u16::try_from(items.len().saturating_sub(1)).unwrap_or(0);
    let mut x = bar.right().saturating_sub(total).max(bar.x);
    for ((text, click, focused, enabled), w) in items.iter().zip(widths) {
        let r = Rect::new(x, bar.y, w.min(bar.right().saturating_sub(x)), 1);
        let style = if *enabled {
            theme.button(false, *focused)
        } else {
            Style::default().fg(theme.text_disabled)
        };
        frame.render_widget(Paragraph::new(Span::styled(*text, style)), r);
        hits.push(
            r,
            HitTarget::ReleaseButton(Box::new(Action::EntityEditClick(*click))),
        );
        x = x.saturating_add(w).saturating_add(gap);
    }
    total
}

/// One line of text cut to `r`.
fn put(frame: &mut Frame, r: Rect, text: &str, style: Style) {
    frame.render_widget(
        Paragraph::new(Span::styled(columns::fit(text, r.width), style)),
        r,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// QA: the caret column counts the escaped form's cells, so a bidi
    /// override or a zero-width char (drawn `\u{…}`) cannot misplace it.
    #[test]
    fn the_caret_counts_escaped_cells() {
        for text in ["a\u{202e}b", "a\u{200b}b", "\u{2067}\u{2069}", "plain"] {
            let n = text.chars().count();
            let (shown, caret) = escaped_view(text, n, 60);
            assert_eq!(shown, escaped_text(text), "{text:?}");
            assert_eq!(usize::from(caret), columns::cells(&shown), "{text:?}");
            // Before the last char: after the escaped form of the others.
            let head: String = text.chars().take(n - 1).collect();
            let (_, caret) = escaped_view(text, n - 1, 60);
            assert_eq!(usize::from(caret), columns::cells(&escaped_text(&head)));
        }
    }

    /// A long hostile text scrolls so the caret stays in the window, and
    /// never splits an escape.
    #[test]
    fn a_long_escaped_text_scrolls_to_the_caret_by_whole_glyphs() {
        let text = "\u{202e}".repeat(20);
        let (shown, caret) = escaped_view(&text, 20, 30);
        assert!(columns::cells(&shown) <= 30, "{shown}");
        assert!(usize::from(caret) <= 29);
        let one = escaped_text("\u{202e}");
        assert_eq!(shown.len() % one.len(), 0, "{shown}");
    }

    #[test]
    fn the_scroll_marker_says_what_is_out_of_sight() {
        assert_eq!(scroll_marker(0, 0), None);
        assert_eq!(scroll_marker(0, 5).as_deref(), Some("↓ 5 more lines"));
        assert_eq!(scroll_marker(1, 0).as_deref(), Some("↑ 1 line above"));
        assert_eq!(
            scroll_marker(2, 1).as_deref(),
            Some("↑ 2 lines above · ↓ 1 more line")
        );
    }

    /// Review item 7: the top row is the tallest box's, whatever the height.
    #[test]
    fn the_box_keeps_its_top_row() {
        let area = Rect::new(0, 0, 80, 23);
        let tallest = tags_height(TAG_ROWS);
        let tops: Vec<u16> = (1..=TAG_ROWS)
            .map(|n| place(area, tags_height(n), tallest).y)
            .collect();
        assert!(tops.windows(2).all(|w| w[0] == w[1]), "{tops:?}");
        // A screen too short for the tallest box starts at its top.
        let short = Rect::new(0, 0, 80, 8);
        assert_eq!(place(short, tags_height(2), tallest).y, 0);
        assert!(place(short, tags_height(2), tallest).height <= 8);
    }
}
