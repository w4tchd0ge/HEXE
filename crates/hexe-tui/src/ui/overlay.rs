//! Modal overlays: the command palette, dialogs, context menus
//! ([`super::menu`]), the project picker (V0) and the keybinding help
//! ([`super::help`]).
//!
//! Every overlay first dims the screen and covers it with a
//! [`HitTarget::Backdrop`], so clicks never reach the panes underneath,
//! then registers its own body ([`HitTarget::Overlay`]) and controls on top.

use ratatui::buffer::Buffer;
use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use ratatui::Frame;

use super::{ellipsize, width, word_wrap};
use crate::app::{AppState, Overlay};
use crate::dialog::{Button, Dialog, ReviewView};
use crate::hit::{HitMap, HitTarget};
use crate::palette::Palette;
use crate::project_picker::{Mode as ProjectMode, ProjectPicker, RowKind};
use crate::toast::ToastLevel;
use crate::tools::FOCUS_MARKER;

/// Widest the palette gets.
const PALETTE_MAX_WIDTH: u16 = 88;
/// Most result rows shown at once.
const PALETTE_MAX_ROWS: u16 = 16;
/// Chords shown per palette row.
const PALETTE_CHORDS: usize = 2;
/// Screen row of the palette's top border: body row 2 (shell spec
/// section 7, R13), or up to [`PALETTE_SLIDE`] rows lower where a border
/// of the palette would otherwise run into a pane border.
const PALETTE_TOP: u16 = 3;
/// How far the palette may move down to keep off pane borders.
const PALETTE_SLIDE: u16 = 4;
/// Glyphs of a horizontal pane border (and its corners and joints).
const HORIZONTAL_BORDER: &str = "─━┌┐└┘┏┓┗┛├┤┬┴┼┣┫┳┻╋";

/// A `w`×`h` box for a palette-like overlay (the palette, the project
/// picker): at body row 2, or the first row up to [`PALETTE_SLIDE`] lower
/// where neither of its borders meets a pane border.
fn anchored(frame: &mut Frame, area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width);
    // QA-81: the palette and picker live inside the body (rows 1..height-1),
    // so the tab bar (top row) and status bar (bottom row) stay visible even
    // at the 60x16 minimum. `place` is left alone — dialogs and menus may
    // use the whole screen.
    let h = h.min(area.height.saturating_sub(2)).max(1);
    let max_y = area.height.saturating_sub(1).saturating_sub(h).max(1);
    let at = |y: u16| Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + y.clamp(1, max_y),
        width: w,
        height: h,
    };
    let found = (PALETTE_TOP..=PALETTE_TOP + PALETTE_SLIDE)
        .map(at)
        .find(|r| {
            let buf = frame.buffer_mut();
            let bottom = r.y.saturating_add(r.height).saturating_sub(1);
            !meets_border(buf, *r, r.y) && !meets_border(buf, *r, bottom)
        });
    let mut r = found.unwrap_or_else(|| at(PALETTE_TOP));
    // QA-81: when no slide avoided the pane borders (a 60x16 screen has no
    // room to slide, or a tool's background rule sits on every slide row),
    // shrink the box off them a row at a time so neither of its borders reads
    // as one line with a pane border — repeating until both are clear or the
    // box is at its minimum. The tab bar and the status bar stay visible
    // because `place` keeps the box inside the body.
    while r.height > 3 && meets_border(frame.buffer_mut(), r, r.y) {
        r.y += 1;
        r.height -= 1;
    }
    loop {
        let bottom = r.y.saturating_add(r.height).saturating_sub(1);
        if r.height > 3 && meets_border(frame.buffer_mut(), r, bottom) {
            r.height -= 1;
        } else {
            break;
        }
    }
    r
}

/// True if row `y` holds a horizontal pane border in either margin beside
/// `r`: an overlay border drawn there would read as one line with it
/// (`└──┗━━┛──┘`). QA-80: the whole margin is scanned, not just the two
/// columns flanking the overlay — a pane embeds status text (`Ln 1, Col 5`,
/// `ascii`) in its bottom border exactly where those two columns fall, so
/// sampling only them missed the border.
pub(super) fn meets_border(buf: &Buffer, r: Rect, y: u16) -> bool {
    let at = |x: u16| {
        buf.cell((x, y))
            .is_some_and(|c| HORIZONTAL_BORDER.contains(c.symbol()) && !c.symbol().is_empty())
    };
    let right_start = r.x.saturating_add(r.width);
    let buf_w = buf.area().width;
    (0..r.x).any(at) || (right_start..buf_w).any(at)
}
/// Widest a dialog gets.
const DIALOG_MAX_WIDTH: u16 = 58;
/// Widest a dialog sized to its content gets ([`Dialog::fit_content`]).
const DIALOG_FIT_MAX_WIDTH: u16 = 100;

/// `d`'s width in `area`: [`DIALOG_MAX_WIDTH`], or for a dialog sized to
/// its content (QA-403) as wide as its title, lines and key line need,
/// up to [`DIALOG_FIT_MAX_WIDTH`].
fn dialog_width(d: &Dialog, area: Rect) -> u16 {
    let room = area.width.saturating_sub(2);
    if !d.fit_content {
        return room.min(DIALOG_MAX_WIDTH);
    }
    let cells = width;
    let need = d
        .message
        .iter()
        .map(|m| cells(m.trim_end()).saturating_add(2 + 2 * DIALOG_PAD))
        .chain([
            cells(&d.title).saturating_add(6),
            cells(&d.keys).saturating_add(2 + 2 * DIALOG_PAD),
        ])
        .max()
        .unwrap_or(0);
    room.min(need.clamp(DIALOG_MAX_WIDTH, DIALOG_FIT_MAX_WIDTH))
}

/// Side padding of paragraph body copy, in cells.
const DIALOG_PAD: u16 = 2;

/// Draws `overlay` over the whole `area`.
pub fn render(
    state: &AppState,
    overlay: &Overlay,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
) {
    // A context menu leaves the screen readable (what it acts on stays
    // visible); the other overlays dim what is underneath. All of them hold
    // focus and swallow clicks meant for the panes. The Apprentice window
    // dims nothing either: the user is still reading the panes (AP2, §3.1);
    // an overlay opened from it stacks above it and dims nothing further.
    // The enlarged text field stands over the prompt or form it is from.
    if let Overlay::Field(ed) = overlay {
        if let Some(under) = &ed.beneath {
            render(state, under, area, frame, hits);
        }
    }
    let beneath = state.apprentice.beneath.as_ref();
    // The box itself is placed below the top bar's panel (when the frame
    // has one: the startup prompt draws none).
    let boxed = match crate::shell::top_panel::of(hits) {
        Some(_) => crate::shell::top_panel::overlay_area(area),
        None => area,
    };
    if let Some(win) = beneath {
        crate::apprentice::render(state, win, boxed, frame, hits);
    }
    // A quick menu (Q1) leaves the status line live: it names the menu and
    // its keys there, and `Esc close` is clickable.
    let quick = matches!(
        overlay,
        Overlay::Quick(_) | Overlay::GoToId(_) | Overlay::Messages(_)
    );
    let under = if quick {
        Rect {
            height: area.height.saturating_sub(1),
            ..area
        }
    } else {
        area
    };
    // "Your colours" does not dim either: the screen behind is its preview.
    if !matches!(
        overlay,
        Overlay::Menu(_)
            | Overlay::Apprentice(_)
            | Overlay::Colours(_)
            | Overlay::Findings(_)
            | Overlay::Messages(_)
    ) && beneath.is_none()
    {
        // Audit D5: a picture's half blocks are dimmed in both halves
        // (the backdrop's foreground-only dim striped them).
        let theme = &state.theme;
        let saved =
            crate::render_view::image::save_half_blocks(hits.images(), under, frame.buffer_mut());
        frame
            .buffer_mut()
            .set_style(under, Style::default().fg(theme.border));
        crate::render_view::image::dim_half_blocks(
            &saved,
            frame.buffer_mut(),
            theme.bg,
            theme.depth(),
            theme.variant() == crate::theme::Variant::Light,
            |_| true,
        );
        crate::shell::top_panel::repaint_edges(hits, frame.buffer_mut(), theme);
    }
    match overlay {
        // The window leaves the status line to its hints (they are its keys
        // and click targets, §10); everything else outside it is backdrop.
        // The wheel outside it scrolls the pane there (§10).
        Overlay::Apprentice(_) => {
            hits.push(
                Rect {
                    height: area.height.saturating_sub(1),
                    ..area
                },
                HitTarget::Backdrop,
            );
            hits.wheel_through_backdrop();
        }
        _ => hits.push(under, HitTarget::Backdrop),
    }
    match overlay {
        Overlay::Palette(p) => render_palette(state, p, boxed, frame, hits),
        Overlay::Dialog(d) => render_dialog(state, d, boxed, frame, hits),
        Overlay::Menu(m) => super::menu::render(state, m, boxed, frame, hits),
        Overlay::Projects(p) => render_projects(state, p, boxed, frame, hits),
        Overlay::Help(h) => super::help::render(state, h, boxed, frame, hits),
        Overlay::Walkthrough(w) => super::onboarding::render(state, w, boxed, frame, hits),
        Overlay::Terminal(t) => super::onboarding::terminal::render(state, t, boxed, frame, hits),
        Overlay::Colours(c) => super::onboarding::colours::render(state, c, boxed, frame, hits),
        Overlay::Setup(c) => super::setup::render(state, c, boxed, frame, hits),
        Overlay::Apprentice(win) => crate::apprentice::render(state, win, boxed, frame, hits),
        Overlay::Quick(q) => super::quick_menu::render(state, q, boxed, frame, hits),
        Overlay::GoToId(p) => super::quick_menu::render_go_to_id(state, p, boxed, frame, hits),
        Overlay::Tutorial(c) => super::tutorial::render_card(state, c, boxed, frame, hits),
        Overlay::CastForm(form) => super::cast_form::render(state, form, boxed, frame, hits),
        Overlay::EntityEdit(d) => super::entity_edit::render(state, d, boxed, frame, hits),
        Overlay::ScanParams(f) => super::scan_params::render(state, f, boxed, frame, hits),
        Overlay::PortInUse(p) => super::port_prompt::render(state, p, boxed, frame, hits),
        Overlay::Findings(m) => super::findings_menu::render(state, m, boxed, frame, hits),
        Overlay::Messages(p) => super::messages::render(state, p, boxed, frame, hits),
        Overlay::Consent(d) => super::consent::render(state, d, boxed, frame, hits),
        Overlay::Field(ed) => super::field_editor::render(state, ed, boxed, frame, hits),
    }
}

/// A `w`×`h` rect centred horizontally in `area` at row `y`, clamped.
fn place(area: Rect, w: u16, h: u16, y: u16) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height);
    let y = y.min(area.height.saturating_sub(h));
    Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + y,
        width: w,
        height: h,
    }
}

/// The thick, titled frame every overlay uses.
pub(super) fn overlay_block<'a>(state: &AppState, title: &'a str) -> Block<'a> {
    let theme = &state.theme;
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Thick)
        .border_style(Style::default().fg(theme.border_focus))
        .title(Span::styled(format!(" {title} "), theme.accented()))
        .style(Style::default().bg(theme.surface).fg(theme.text))
}

fn render_palette(state: &AppState, p: &Palette, area: Rect, frame: &mut Frame, hits: &mut HitMap) {
    let theme = &state.theme;
    let entries = p.entries();
    let rows = u16::try_from(entries.len())
        .unwrap_or(u16::MAX)
        .clamp(1, PALETTE_MAX_ROWS);
    // Border (2) + query line + rows, from body row 2 down to the first
    // place where neither border meets a pane border.
    let (w, h) = (
        area.width.saturating_sub(4).min(PALETTE_MAX_WIDTH),
        rows.saturating_add(3),
    );
    let rect = anchored(frame, area, w, h);
    frame.render_widget(Clear, rect);
    let block = overlay_block(state, "Command palette").title_bottom(
        Line::styled(" Enter run · Esc close ", theme.muted()).alignment(Alignment::Right),
    );
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    hits.push(rect, HitTarget::Overlay);
    hits.name(rect, crate::tutorial::anchor::Region::Palette);
    if inner.height == 0 || inner.width == 0 {
        return;
    }

    // Query line with the terminal cursor at its end.
    // The shared one-line input (E8): caret, selection, scrolled window.
    crate::line_input::render_row(
        &p.query,
        Span::styled("› ", theme.accented()),
        "Type to filter actions",
        inner,
        Style::default().fg(theme.text),
        true,
        theme,
        frame,
    );

    let list = Rect {
        y: inner.y.saturating_add(1),
        height: inner.height.saturating_sub(1),
        ..inner
    };
    if entries.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled("No matching actions", theme.muted())),
            list,
        );
        return;
    }
    let visible = usize::from(list.height);
    let selected = p.selected.min(entries.len() - 1);
    let offset = (selected + 1).saturating_sub(visible);
    let labels = state.labeler();
    let chain = state.tool_chain();
    let drawn = state.quick_menu_ids();
    for (row, (i, entry)) in entries
        .iter()
        .enumerate()
        .skip(offset)
        .take(visible)
        .enumerate()
    {
        let y = list
            .y
            .saturating_add(u16::try_from(row).unwrap_or(u16::MAX));
        let row_rect = Rect::new(list.x, y, list.width, 1);
        let is_sel = i == selected;
        // UX-03-03 #1: a disabled row is `text_disabled` and names why.
        let why = p.disabled_reason(&entry.action);
        // PC3: a plugin command's hint, suggestion and state.
        let cmd = p.command(&entry.action);
        let cmd_why = cmd.and_then(|c| c.disabled);
        let base = match (is_sel, why.or(cmd_why)) {
            (true, _) => theme.selected(),
            (false, Some(_)) => Style::default().fg(theme.text_disabled),
            (false, None) => Style::default().fg(theme.text),
        };

        // Right: bindings for the chain under the palette (a merged row
        // has both actions' chords); with none there, the first binding
        // elsewhere, dimmed: `Ctrl+Space in Recast` (R13).
        let mut chords = labels.chords(&entry.action, &chain);
        if let Some(also) = &entry.also {
            for c in labels.chords(also, &chain) {
                if !chords.contains(&c) {
                    chords.push(c);
                }
            }
            chords = labels.order(&chords);
        }
        let mut keys: Vec<Span> = Vec::new();
        if let Some(why) = why {
            chords.clear();
            keys.push(Span::styled(
                format!("· {why}"),
                Style::default().fg(theme.text_disabled),
            ));
        } else if let Some(c) = cmd.filter(|_| chords.is_empty()) {
            // Never a plugin string: the chord was parsed and labelled
            // by hexe, and is not bound (pressing it does nothing).
            if let Some(s) = &c.suggests {
                keys.push(Span::styled(
                    s.clone(),
                    Style::default().fg(theme.text_muted),
                ));
            }
        } else if chords.is_empty() {
            let away = state.elsewhere_shown(&entry.action, &chain, &drawn);
            let first = away.first().and_then(|(ctx, cs)| {
                labels.order(cs).first().map(|c| {
                    // BX3: a key of HEXE's browser works there only.
                    if ctx.is_remote() {
                        format!("{} (in the browser)", labels.full(c))
                    } else {
                        format!("{} in {}", labels.full(c), ctx.title())
                    }
                })
            });
            if let Some(text) = first {
                keys.push(Span::styled(text, Style::default().fg(theme.text_disabled)));
            }
        }
        let chord_spans = |n: usize| {
            let mut keys = keys.clone();
            for chord in chords.iter().take(n) {
                if !keys.is_empty() {
                    keys.push(Span::raw("  "));
                }
                if labels.deliverable(chord) {
                    keys.push(Span::styled(labels.full(chord), theme.key_label()));
                } else {
                    keys.push(Span::styled(
                        format!("{} ({})", labels.full(chord), labels.marker(chord)),
                        Style::default().fg(theme.text_disabled),
                    ));
                }
            }
            keys.push(Span::raw(" "));
            let w = u16::try_from(Line::from(keys.clone()).width()).unwrap_or(u16::MAX);
            (keys, w)
        };
        let fixed = width(FOCUS_MARKER).saturating_add(1);
        let (mut keys, mut keys_w) = chord_spans(PALETTE_CHORDS);
        // A merged row shows a third chord only while its label still fits.
        if entry.also.is_some() {
            let (more, more_w) = chord_spans(PALETTE_CHORDS + 1);
            if width(&entry.label)
                .saturating_add(more_w)
                .saturating_add(fixed)
                <= list.width
            {
                (keys, keys_w) = (more, more_w);
            }
        }

        // Left: `Category: Title`, matched chars highlighted.
        let label_room = list.width.saturating_sub(keys_w).saturating_sub(fixed);
        // PC3: a command's label gives way from its title, never its id
        // first; its hint (or why it cannot run) follows while at least
        // 12 cells are left for it.
        let label = match cmd {
            Some(_) if width(&entry.label) > label_room => command_label(&entry.label, label_room),
            _ => ellipsize(&entry.label, label_room),
        };
        let extra = cmd.and_then(|c| match c.disabled {
            Some(reason) => Some(reason.to_owned()),
            None => (!c.hint.is_empty()).then(|| c.hint.clone()),
        });
        let extra = extra.and_then(|text| {
            let room = label_room.saturating_sub(width(&label)).saturating_sub(3);
            let min = if cmd_why.is_some() {
                1
            } else {
                PALETTE_HINT_MIN
            };
            (room >= min).then(|| format!(" · {}", ellipsize(&text, room)))
        });
        // Selection marker: the same `▸` as pane focus, so the selected
        // row survives 16-colour and no-colour terminals.
        let mut left: Vec<Span> = vec![if is_sel {
            Span::styled(FOCUS_MARKER, theme.accented())
        } else {
            Span::raw(" ".repeat(usize::from(width(FOCUS_MARKER))))
        }];
        for (ci, c) in label.chars().enumerate() {
            let style = if entry.matched.contains(&ci) {
                theme.accented()
            } else {
                Style::default()
            };
            left.push(Span::styled(c.to_string(), style));
        }
        if let Some(extra) = extra {
            let muted = if is_sel {
                Style::default()
            } else {
                Style::default().fg(theme.text_muted)
            };
            left.push(Span::styled(extra, muted));
        }
        frame.render_widget(Paragraph::new(Line::from(left)).style(base), row_rect);
        if keys_w < list.width {
            let kr = Rect::new(list.x + list.width - keys_w, y, keys_w, 1);
            frame.render_widget(Paragraph::new(Line::from(keys)).style(base), kr);
        }
        hits.push(row_rect, HitTarget::PaletteRow(i));
    }
    // A3: the results' scroll bar, on the frame.
    crate::ui::kit::scrollbar::overlay(
        rect,
        list,
        0,
        entries.len(),
        offset,
        frame.buffer_mut(),
        hits,
        theme,
    );
}

/// Fewest cells a plugin command's hint is drawn in (`plugin-views.md`
/// §12.2): with less room it is left out.
const PALETTE_HINT_MIN: u16 = 12;

/// A plugin command's palette label (`Extensions: ◇ <plugin>: <title>`) in
/// `room` cells: the title is cut first, then the id (to 8, then 4).
fn command_label(label: &str, room: u16) -> String {
    // The id is `[a-z0-9_.-]`, so the second `: ` ends the head; the
    // title may hold more.
    let Some(at) = label.match_indices(": ").nth(1).map(|(at, _)| at) else {
        return ellipsize(label, room);
    };
    let (head, title) = (&label[..at], &label[at + 2..]);
    let head_w = width(head).saturating_add(2);
    if head_w.saturating_add(4) <= room {
        return format!("{head}: {}", ellipsize(title, room.saturating_sub(head_w)));
    }
    // The id gives way: `Extensions: ◇ ` stays, the id is cut.
    let Some((lead, id)) = head.rsplit_once(' ') else {
        return ellipsize(label, room);
    };
    for id_cells in [8u16, 4] {
        let id = ellipsize(id, id_cells);
        let head_w = width(lead) + 1 + width(&id) + 2;
        if head_w.saturating_add(4) <= room {
            return format!(
                "{lead} {id}: {}",
                ellipsize(title, room.saturating_sub(head_w))
            );
        }
    }
    ellipsize(label, room)
}

/// What a review dialog says when it cannot be shown in full.
pub const TOO_SMALL_TO_REVIEW: &str = "Terminal too small to review this command";

/// The key line of a scrolling [`Dialog::read_all`] dialog while rows were
/// not shown yet.
const MORE_TO_READ: &str = "↓ PgDn: read to the end to say yes · Esc says no";

/// Whether `d` is drawn in full in `area`: every paragraph (the command,
/// the scope line) uncut, the command block uncut, the key line and the
/// buttons on rows of their own and wide enough, and the terminal at least
/// the minimum size. Mirrors [`render_dialog`]'s layout; a
/// [`Dialog::review`] dialog may only be confirmed when this holds
/// (QA-154).
pub fn dialog_fits(d: &Dialog, area: Rect) -> bool {
    if area.width < super::MIN_WIDTH || area.height < super::MIN_HEIGHT {
        return false;
    }
    let area = anchored_area(d, area);
    let dialog_w = dialog_width(d, area);
    let inner_w = dialog_w.saturating_sub(2);
    let text_w = dialog_w.saturating_sub(2 + 2 * DIALOG_PAD).max(1);
    let check_rows = box_rows(d, inner_w);
    let body_rows = if d.paragraphs {
        let rows: usize = d
            .message
            .iter()
            .enumerate()
            .map(|(i, m)| {
                if d.exact.contains(&i) {
                    crate::ui::escape::wrapped_rows(m, text_w)
                } else {
                    word_wrap(m, text_w).len()
                }
            })
            .sum();
        let room = usize::from(area.height.saturating_sub(6)).saturating_sub(check_rows);
        if rows > room {
            return false;
        }
        rows
    } else {
        if d.message.iter().any(|m| width(m) > inner_w) {
            return false;
        }
        d.message.len()
    };
    let code = d.code.as_deref();
    // Optional lines (a note) never decide whether it fits.
    let after: usize = code
        .map(|c| c.after.get(c.optional..).unwrap_or_default())
        .unwrap_or_default()
        .iter()
        .map(|m| word_wrap(m, text_w).len())
        .sum();
    let command = code.map_or(0, |c| code_rows(c, text_w).0.len());
    let n = body_rows + command + after + check_rows + 1;
    let h = u16::try_from(n).unwrap_or(u16::MAX).saturating_add(5);
    h <= area.height && buttons_width_with(d, 3) <= inner_w && width(&d.keys) <= inner_w
}

/// The area an anchored dialog ([`Dialog::anchor_top`]) lays out in: the
/// screen less its top sixteenth (at least one row), so its top is the
/// same row whatever its height, and what does not fit below it gives
/// way (optional notes first) exactly as on a shorter screen.
fn anchored_area(d: &Dialog, area: Rect) -> Rect {
    if !d.anchor_top {
        return area;
    }
    let skip = (area.height / 16).max(1).min(area.height);
    Rect {
        y: area.y + skip,
        height: area.height - skip,
        ..area
    }
}

/// Rows the toggle rows (L11) and the checkbox take: a blank row, each
/// toggle's rows, a blank row between consecutive toggles (L11b UX §15.33
/// #4: "what leaves" and "how captured" do not blur), the checkbox's rows
/// (shell.md §8.1).
fn box_rows(d: &Dialog, inner_w: u16) -> usize {
    let rows = toggle_lines(d, inner_w);
    let toggles: usize = rows.iter().map(|(_, l)| l.len()).sum();
    let separators = rows.len().saturating_sub(1);
    let check = check_lines(d, inner_w).len();
    toggles + separators + check + usize::from(toggles + check > 0)
}

/// Cells the button row takes with `gap` cells between buttons.
fn buttons_width_with(d: &Dialog, gap: u16) -> u16 {
    let buttons = d.buttons();
    let gaps = u16::try_from(buttons.len().saturating_sub(1))
        .unwrap_or(u16::MAX)
        .saturating_mul(gap);
    buttons
        .iter()
        .map(|(_, l)| width(&format!("[ {l} ]")))
        .fold(gaps, u16::saturating_add)
}

/// The gap between buttons in `inner_w` cells: 3, or 2 when 3 would leave
/// the row touching the frame (TX-T9 review U6).
fn button_gap(d: &Dialog, inner_w: u16) -> u16 {
    if buttons_width_with(d, 3).saturating_add(2) <= inner_w {
        3
    } else {
        2
    }
}

/// A [`Dialog::review`] dialog the terminal is too small for: what to do
/// and a Cancel button, nothing that confirms (QA-154).
fn render_too_small_dialog(
    state: &AppState,
    d: &Dialog,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
) {
    let theme = &state.theme;
    let dialog_w = dialog_width(d, area);
    let text_w = dialog_w.saturating_sub(4).max(1);
    let mut body: Vec<Line> = vec![Line::raw("")];
    body.extend(
        word_wrap(TOO_SMALL_TO_REVIEW, text_w)
            .into_iter()
            .map(|l| Line::styled(l, Style::default().fg(theme.warn))),
    );
    body.extend(
        word_wrap("Enlarge the window to see it · Esc cancels", text_w)
            .into_iter()
            .map(|l| Line::styled(l, theme.muted())),
    );
    body.push(Line::raw(""));
    let h = u16::try_from(body.len())
        .unwrap_or(u16::MAX)
        .saturating_add(3);
    let rect = place(area, dialog_w, h, area.height.saturating_sub(h) / 2);
    frame.render_widget(Clear, rect);
    let title = ellipsize(&d.title, rect.width.saturating_sub(4));
    let block = overlay_block(state, &title);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    hits.push(rect, HitTarget::Overlay);
    if inner.height == 0 || inner.width == 0 {
        return;
    }
    // The last row is the button's alone; text that does not fit above
    // it is cut (the key line goes first), never drawn under it.
    let text_area = Rect {
        height: inner.height.saturating_sub(1),
        ..inner
    };
    frame.render_widget(Paragraph::new(body).alignment(Alignment::Center), text_area);
    let text = format!("[ {} ]", d.cancel);
    let w = width(&text).min(inner.width);
    let r = Rect::new(
        inner.x + inner.width.saturating_sub(w) / 2,
        inner.y + inner.height - 1,
        w,
        1,
    );
    frame.render_widget(
        Paragraph::new(Span::styled(text, theme.button(false, true))),
        r,
    );
    hits.push(
        r,
        HitTarget::ReleaseButton(Box::new(Button::Cancel.action())),
    );
}

/// A review dialog's clickable body row ([`review_body`]): first row, x
/// from `inner.x`, width, row count, and the target its release fires.
type ReviewHit = (u16, u16, u16, u16, HitTarget);

/// How review dialog `d` fits `area` ([`ReviewView`]): shown in full,
/// scrolled, or — below a usable viewport — refused (QA-154, fails closed).
/// The scroll layout fills the height and keeps the key line and the button
/// row on screen, so the body gets `area.height - 4` rows (QA-500/QA-531).
pub fn review_view(d: &Dialog, area: Rect, theme: &crate::theme::Theme) -> ReviewView {
    if dialog_fits(d, area) {
        return ReviewView::Full;
    }
    if area.width < super::MIN_WIDTH || area.height < super::MIN_HEIGHT {
        return ReviewView::TooSmall;
    }
    let inner_w = dialog_width(d, area).saturating_sub(2);
    let (body, _) = review_body(d, inner_w, theme);
    let total = u16::try_from(body.len()).unwrap_or(u16::MAX);
    // A full-height dialog's inner is `area.height - 2`; the viewport then
    // reserves the key line and the button row.
    let viewport = area.height.saturating_sub(4);
    if viewport == 0 {
        return ReviewView::TooSmall;
    }
    ReviewView::Scroll {
        max: total.saturating_sub(viewport),
        page: viewport.saturating_sub(1).max(1),
    }
}

/// Every body row of a review dialog — the message paragraphs, the command
/// block and its notes, the toggle rows and the checkbox — laid out uncut
/// for `inner_w` cells, with the click target of each toggle/checkbox row.
/// The key line and the buttons are drawn separately so they stay on screen
/// while the body scrolls. Review dialogs are always `paragraphs`, so the
/// body is padded.
fn review_body(
    d: &Dialog,
    inner_w: u16,
    theme: &crate::theme::Theme,
) -> (Vec<Line<'static>>, Vec<ReviewHit>) {
    let text_w = inner_w.saturating_sub(2 * DIALOG_PAD).max(1);
    let text = Style::default().fg(theme.text);
    let pad = " ".repeat(usize::from(DIALOG_PAD));
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut hits: Vec<ReviewHit> = Vec::new();

    // Message paragraphs: exact rows through the escape model, others
    // word-wrapped, a warn row in the warn colour.
    for (i, m) in d.message.iter().enumerate() {
        if d.exact.contains(&i) {
            for l in crate::ui::escape::wrap_escaped(m, text, theme, text_w) {
                let mut spans = vec![Span::styled(pad.clone(), text)];
                spans.extend(l.spans);
                lines.push(Line::from(spans).alignment(Alignment::Left));
            }
        } else {
            let style = if d.warn.is_some_and(|w| usize::from(w) == i) {
                Style::default().fg(theme.warn)
            } else {
                text
            };
            for s in word_wrap(m, text_w) {
                lines.push(
                    Line::from(vec![
                        Span::styled(pad.clone(), text),
                        Span::styled(s, style),
                    ])
                    .alignment(Alignment::Left),
                );
            }
        }
    }

    // The command block and the paragraphs after it (notes kept, in their
    // written order — nothing is dropped when it scrolls).
    if let Some(code) = d.code.as_deref() {
        let mut cs = theme
            .syntax
            .get(crate::theme::Syn::HttpHeaderValue)
            .patch(Style::default().bg(theme.surface));
        if cs.fg.is_none() {
            cs = cs.fg(theme.text);
        }
        let first = lines.len();
        let (rows, group) = code_rows(code, text_w);
        for row in rows {
            lines.push(
                Line::from(vec![Span::raw(pad.clone()), Span::styled(row, cs)])
                    .alignment(Alignment::Left),
            );
        }
        // The group's token is a click target (it shows or hides the flags).
        if let Some((row, col, w)) = group {
            hits.push((
                u16::try_from(first + row).unwrap_or(u16::MAX),
                DIALOG_PAD.saturating_add(col),
                w,
                1,
                HitTarget::ReleaseButton(Box::new(crate::action::Action::DialogExpandGroup)),
            ));
        }
        for m in code.after.iter().flat_map(|a| word_wrap(a, text_w)) {
            lines.push(Line::styled(format!("{pad}{m}"), text).alignment(Alignment::Left));
        }
    }

    // Toggle rows (`[ ] Use session … · S`) after a blank row, each a click
    // target (QA-500: the session toggle stays reachable).
    let toggles = toggle_lines(d, inner_w);
    if !toggles.is_empty() {
        lines.push(Line::raw(""));
        for (t, (n, rows)) in toggles.iter().enumerate() {
            if t > 0 {
                lines.push(Line::raw(""));
            }
            let first = u16::try_from(lines.len()).unwrap_or(u16::MAX);
            let w = rows
                .iter()
                .map(|r| width(r))
                .max()
                .unwrap_or(0)
                .min(inner_w);
            for (i, label) in rows.iter().enumerate() {
                if i == 0 {
                    let (box_part, rest) = label.split_at(label.find(' ').unwrap_or(label.len()));
                    lines.push(
                        Line::from(vec![
                            Span::raw(pad.clone()),
                            Span::styled(box_part.to_owned(), Style::default().fg(theme.key)),
                            Span::styled(rest.to_owned(), text),
                        ])
                        .alignment(Alignment::Left),
                    );
                } else {
                    lines.push(
                        Line::styled(format!("{pad}{label}"), text).alignment(Alignment::Left),
                    );
                }
            }
            let rows_h = u16::try_from(rows.len()).unwrap_or(1).max(1);
            hits.push((
                first,
                DIALOG_PAD,
                w,
                rows_h,
                HitTarget::ReleaseButton(Box::new(d.button_action(Button::Extra(*n)))),
            ));
        }
    }

    // The checkbox after a blank row (unless the toggles added one).
    let check = check_lines(d, inner_w);
    if let Some(label) = check.first() {
        let disabled = d.check.as_ref().is_some_and(|c| c.disabled.is_some());
        let (key_style, text_style) = if disabled {
            (theme.muted(), theme.muted())
        } else {
            (Style::default().fg(theme.key), text)
        };
        if toggles.is_empty() {
            lines.push(Line::raw(""));
        }
        let row = u16::try_from(lines.len()).unwrap_or(u16::MAX);
        let w = width(label).min(inner_w);
        let (box_part, rest) = label.split_at(label.find(' ').unwrap_or(label.len()));
        lines.push(
            Line::from(vec![
                Span::raw(pad.clone()),
                Span::styled(box_part.to_owned(), key_style),
                Span::styled(rest.to_owned(), text_style),
            ])
            .alignment(Alignment::Left),
        );
        let more = check.get(1..).unwrap_or_default();
        for l in more {
            lines.push(Line::styled(format!("{pad}{l}"), text_style).alignment(Alignment::Left));
        }
        if !disabled {
            let rows_h = u16::try_from(1 + more.len()).unwrap_or(1);
            hits.push((
                row,
                DIALOG_PAD,
                w,
                rows_h,
                HitTarget::ReleaseButton(Box::new(crate::dialog::check_toggle())),
            ));
        }
    }

    (lines, hits)
}

/// The body row of a review dialog's group token (`docs/ux/browser.md`:
/// `x flags` scrolls it into view), as [`review_body`] lays it out in
/// `area`.
pub fn group_body_row(d: &Dialog, area: Rect, theme: &crate::theme::Theme) -> Option<u16> {
    let inner_w = dialog_width(d, area).saturating_sub(2);
    let (_, hits) = review_body(d, inner_w, theme);
    hits.into_iter().find_map(|(row, _, _, _, t)| {
        matches!(&t, HitTarget::ReleaseButton(a) if **a == crate::action::Action::DialogExpandGroup).then_some(row)
    })
}

/// A review dialog too tall for the terminal: its body scrolls inside a
/// viewport while the key line and the buttons stay on screen, so a long
/// command can be read in full and still confirmed (QA-500/QA-531).
fn render_review_scroll(
    state: &AppState,
    d: &Dialog,
    area: Rect,
    max: u16,
    frame: &mut Frame,
    hits: &mut HitMap,
) {
    let theme = &state.theme;
    let dialog_w = dialog_width(d, area);
    let inner_w = dialog_w.saturating_sub(2);
    let (body, body_hits) = review_body(d, inner_w, theme);
    // Fill the height, anchored at the top.
    let rect = place(area, dialog_w, area.height, 0);
    frame.render_widget(Clear, rect);
    let block = overlay_block(state, &d.title);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    hits.push(rect, HitTarget::Overlay);
    if inner.height == 0 || inner.width == 0 {
        return;
    }
    // Rows: the scrolling body, the key line, then the button row.
    let viewport = inner.height.saturating_sub(2);
    let off = d.scroll.min(max);
    if viewport > 0 {
        let view = Rect {
            height: viewport,
            ..inner
        };
        frame.render_widget(Paragraph::new(body).scroll((off, 0)), view);
        // A3: the body's scroll bar, on the frame.
        crate::ui::kit::scrollbar::overlay(
            rect,
            view,
            0,
            usize::from(max.saturating_add(viewport)),
            usize::from(off),
            frame.buffer_mut(),
            hits,
            theme,
        );
        // Toggle / checkbox click targets, moved by the scroll and clipped
        // to the viewport.
        for (row, x, w, rows_h, target) in body_hits {
            let screen = i32::from(row) - i32::from(off);
            let top = screen.max(0);
            let bottom = (screen + i32::from(rows_h)).min(i32::from(viewport));
            if bottom > top {
                let y = inner.y + u16::try_from(top).unwrap_or(0);
                let h = u16::try_from(bottom - top).unwrap_or(1);
                hits.push(Rect::new(inner.x + x, y, w.min(inner.width), h), target);
            }
        }
    }
    // The key line (names Esc / S / Space) above the buttons.
    let keys_y = inner.y + inner.height.saturating_sub(2);
    let unread = d.unread(max, viewport.saturating_sub(1).max(1));
    let keys = if unread {
        Line::styled(
            ellipsize(MORE_TO_READ, inner.width),
            Style::default().fg(theme.warn),
        )
    } else {
        Line::styled(ellipsize(&d.keys, inner.width), theme.muted())
    };
    frame.render_widget(
        Paragraph::new(keys).alignment(Alignment::Center),
        Rect::new(inner.x, keys_y, inner.width, 1),
    );
    draw_buttons(state, d, inner, frame, hits);
}

/// A dialog's checkbox as rows in `inner_w` cells: `[x] label`, and when
/// the label is too long, the rest word-wrapped on rows under it, indented
/// past the box. Empty without a checkbox.
fn check_lines(d: &Dialog, inner_w: u16) -> Vec<String> {
    let Some(check) = &d.check else {
        return Vec::new();
    };
    let mark = if check.checked && check.disabled.is_none() {
        "[x]"
    } else {
        "[ ]"
    };
    let label = match &check.disabled {
        Some(why) => format!("{} ({why})", check.label),
        None => check.label.clone(),
    };
    boxed_lines(d, inner_w, mark, &label)
}

/// The toggle rows (L11) as rows in `inner_w` cells, each with its extra's
/// index: `[x] label · S`, wrapped under the box like the checkbox.
fn toggle_lines(d: &Dialog, inner_w: u16) -> Vec<(u8, Vec<String>)> {
    d.extras
        .iter()
        .enumerate()
        .filter_map(|(i, e)| {
            let on = e.toggle?;
            let n = u8::try_from(i).ok()?;
            let mark = if on { "[x]" } else { "[ ]" };
            let label = format!("{} · {}", e.label, e.key.to_ascii_uppercase());
            Some((n, boxed_lines(d, inner_w, mark, &label)))
        })
        .collect()
}

/// `mark label` in `inner_w` cells: one row when it fits, else the label
/// word-wrapped on rows under the first, indented past the box.
fn boxed_lines(d: &Dialog, inner_w: u16, mark: &str, label: &str) -> Vec<String> {
    let pad = if d.paragraphs { DIALOG_PAD } else { 0 };
    let room = inner_w.saturating_sub(2 * pad);
    let one = format!("{mark} {label}");
    if width(&one) <= room {
        return vec![one];
    }
    let wrapped = word_wrap(label, room.saturating_sub(4).max(1));
    wrapped
        .iter()
        .enumerate()
        .map(|(i, l)| {
            if i == 0 {
                format!("{mark} {l}")
            } else {
                format!("    {l}")
            }
        })
        .collect()
}

fn render_dialog(state: &AppState, d: &Dialog, area: Rect, frame: &mut Frame, hits: &mut HitMap) {
    // QA-TX9-T7: the recipe preview leaves the status line (its keys) in
    // view.
    let area = if d.purpose == crate::dialog::Purpose::TransmuteRecipe {
        Rect {
            height: area.height.saturating_sub(1),
            ..area
        }
    } else {
        area
    };
    if d.review {
        match review_view(d, area, &state.theme) {
            ReviewView::Full => {}
            ReviewView::Scroll { max, .. } => {
                render_review_scroll(state, d, area, max, frame, hits);
                return;
            }
            ReviewView::TooSmall => {
                render_too_small_dialog(state, d, area, frame, hits);
                return;
            }
        }
    }
    let area = anchored_area(d, area);
    let theme = &state.theme;
    let dialog_w = dialog_width(d, area);
    // Paragraphs wrap to the inner width less the side padding, so the
    // dialog grows a row instead of cutting a sentence.
    let text_w = dialog_w.saturating_sub(2 + 2 * DIALOG_PAD).max(1);
    let text = Style::default().fg(theme.text);
    // Paragraph rows; `true` marks rows of an exact paragraph (a command),
    // which give way first when the screen is too short, so the verdict
    // and the key line below them always show.
    let mut rows: Vec<(Line<'static>, bool)> = Vec::new();
    if d.paragraphs {
        for (i, m) in d.message.iter().enumerate() {
            if d.exact.contains(&i) {
                rows.extend(
                    crate::ui::escape::wrap_escaped(m, text, theme, text_w)
                        .into_iter()
                        .map(|l| (l, true)),
                );
            } else {
                let style = if d.warn.is_some_and(|w| usize::from(w) == i) {
                    Style::default().fg(theme.warn)
                } else {
                    text
                };
                rows.extend(
                    word_wrap(m, text_w)
                        .into_iter()
                        .map(|s| (Line::from(Span::styled(s, style)), false)),
                );
            }
        }
        // Border (2) + blank + body + checkbox + keys + blank + buttons.
        // The checkbox takes a blank row and its own (shell.md §8.1).
        let room = usize::from(area.height.saturating_sub(6))
            .saturating_sub(box_rows(d, dialog_w.saturating_sub(2)));
        let mut excess = rows.len().saturating_sub(room);
        if excess > 0 {
            // Cut exact rows from their ends, then say how many are hidden.
            let mut i = rows.len();
            while excess > 0 && i > 0 {
                i -= 1;
                if rows.get(i).is_some_and(|r| r.1)
                    && rows.get(i.wrapping_sub(1)).is_some_and(|r| r.1)
                {
                    rows.remove(i);
                    excess -= 1;
                }
            }
            if let Some(first) = rows.iter().position(|r| r.1) {
                let end = rows
                    .get(first..)
                    .unwrap_or_default()
                    .iter()
                    .position(|r| !r.1)
                    .map_or(rows.len(), |n| first + n);
                if let Some(last) = rows.get_mut(end.saturating_sub(1)) {
                    *last = (
                        Line::from(Span::styled("… (cut to fit the screen)", theme.muted())),
                        true,
                    );
                }
            }
        }
    }
    let body: Vec<String> = if d.paragraphs {
        Vec::new()
    } else if d.wrap {
        let whole = dialog_w.saturating_sub(2);
        d.message
            .iter()
            .flat_map(|m| {
                if width(m) <= whole {
                    vec![m.clone()]
                } else {
                    word_wrap(m, text_w)
                }
            })
            .collect()
    } else {
        d.message.clone()
    };
    let body_rows = if d.paragraphs { rows.len() } else { body.len() };
    let code = d.code.as_deref();
    let wrapped = |lines: &[String]| -> Vec<String> {
        lines.iter().flat_map(|m| word_wrap(m, text_w)).collect()
    };
    let optional = code.map_or(0, |c| c.optional.min(c.after.len()));
    let all_after = code.map(|c| c.after.as_slice()).unwrap_or_default();
    let mut after: Vec<String> = wrapped(all_after.get(optional..).unwrap_or_default());
    let notes: Vec<String> = wrapped(all_after.get(..optional).unwrap_or_default());
    let (mut command, group_at): (Vec<String>, Option<AtomAt>) =
        code.map(|c| code_rows(c, text_w)).unwrap_or_default();
    // Consequences, the command block, what follows it, a blank row and
    // the checkbox if any, then the key line (shell.md §8.1).
    let check = check_lines(d, dialog_w.saturating_sub(2));
    let toggles = toggle_lines(d, dialog_w.saturating_sub(2));
    let check_rows = box_rows(d, dialog_w.saturating_sub(2));
    // Optional notes first under the command, while they fit.
    {
        let n = body_rows + command.len() + after.len() + notes.len() + check_rows + 1;
        if u16::try_from(n).unwrap_or(u16::MAX).saturating_add(5) <= area.height {
            let rest = std::mem::take(&mut after);
            after = notes;
            after.extend(rest);
        }
    }
    let height_for = |command: usize| {
        let n = body_rows + command + after.len() + check_rows + 1;
        // Border (2) + blank + message + blank + buttons.
        u16::try_from(n).unwrap_or(u16::MAX).saturating_add(5)
    };
    let mut h = height_for(command.len());
    let cut = h > area.height && command.len() > 1;
    if cut {
        // Command rows give way to the buttons, the checkbox and the key
        // line, and say so: never a silently cut command.
        let over = usize::from(h - area.height);
        let keep = command.len().saturating_sub(over + 1).max(1);
        let more = command.len() - keep;
        command.truncate(keep);
        command.push(format!("… {more} more rows · widen the terminal"));
        h = height_for(command.len());
    }
    let cmd_rows = command.len();
    // L11 UX review 4: an anchored dialog keeps its top across re-shows.
    let top = if d.anchor_top {
        0
    } else {
        area.height.saturating_sub(h) / 2
    };
    let rect = place(area, dialog_w, h, top);
    frame.render_widget(Clear, rect);
    let block = overlay_block(state, &d.title);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    hits.push(rect, HitTarget::Overlay);
    if inner.height == 0 || inner.width == 0 {
        return;
    }
    let mut lines: Vec<Line> = vec![Line::raw("")];
    if d.paragraphs {
        let pad = " ".repeat(usize::from(DIALOG_PAD));
        lines.extend(rows.into_iter().map(|(l, _)| {
            let mut spans = vec![Span::styled(pad.clone(), text)];
            spans.extend(l.spans);
            Line::from(spans).alignment(Alignment::Left)
        }));
    } else {
        lines.extend(
            body.iter()
                .map(|m| Line::styled(ellipsize(m, inner.width), text)),
        );
    }
    // The group's token: a click shows or hides its flags (not when its
    // row was cut away).
    if let Some((row, col, w)) = group_at.filter(|(r, _, _)| !cut || r + 1 < cmd_rows) {
        let y = inner.y + u16::try_from(lines.len() + row).unwrap_or(u16::MAX);
        if y < inner.y + inner.height {
            hits.push(
                Rect::new(inner.x + DIALOG_PAD + col, y, w, 1),
                HitTarget::ReleaseButton(Box::new(crate::action::Action::DialogExpandGroup)),
            );
        }
    }
    if cmd_rows > 0 {
        let pad = " ".repeat(usize::from(DIALOG_PAD));
        let code = theme
            .syntax
            .get(crate::theme::Syn::HttpHeaderValue)
            .patch(Style::default().bg(theme.surface));
        let code = if code.fg.is_none() {
            code.fg(theme.text)
        } else {
            code
        };
        for (i, row) in command.iter().enumerate() {
            let style = if cut && i + 1 == cmd_rows {
                theme.muted()
            } else {
                code
            };
            lines.push(
                Line::from(vec![
                    Span::raw(pad.clone()),
                    Span::styled(row.clone(), style),
                ])
                .alignment(Alignment::Left),
            );
        }
    }
    if d.paragraphs {
        let pad = " ".repeat(usize::from(DIALOG_PAD));
        lines.extend(
            after
                .iter()
                .map(|m| Line::styled(format!("{pad}{m}"), text).alignment(Alignment::Left)),
        );
    }
    // L11: toggle rows (`[ ] Use session from history · S`) above the
    // checkbox, after one blank row; a click fires the toggle's letter.
    if !toggles.is_empty() {
        let pad = if d.paragraphs { DIALOG_PAD } else { 0 };
        lines.push(Line::raw(""));
        for (t, (n, rows)) in toggles.iter().enumerate() {
            // L11b UX §15.33 #4: a blank row between consecutive toggles so
            // "what leaves" (session) and "how it is captured" (live) read
            // as two separate choices.
            if t > 0 {
                lines.push(Line::raw(""));
            }
            let first_row = u16::try_from(lines.len()).unwrap_or(u16::MAX);
            let w = rows
                .iter()
                .map(|r| width(r))
                .max()
                .unwrap_or(0)
                .min(inner.width);
            let x = if d.paragraphs {
                inner.x + pad
            } else {
                inner.x + (inner.width - w) / 2
            };
            for (i, label) in rows.iter().enumerate() {
                let line = if i == 0 {
                    let (box_part, rest) = label.split_at(label.find(' ').unwrap_or(label.len()));
                    Line::from(vec![
                        Span::raw(" ".repeat(usize::from(pad))),
                        Span::styled(box_part.to_owned(), Style::default().fg(theme.key)),
                        Span::styled(rest.to_owned(), text),
                    ])
                } else {
                    Line::styled(format!("{}{label}", " ".repeat(usize::from(pad))), text)
                };
                lines.push(if d.paragraphs {
                    line.alignment(Alignment::Left)
                } else {
                    line
                });
            }
            // The whole label is the target (its wrapped rows too).
            if first_row < inner.height.saturating_sub(1) {
                let h = u16::try_from(rows.len())
                    .unwrap_or(1)
                    .min(inner.height.saturating_sub(1).saturating_sub(first_row))
                    .max(1);
                hits.push(
                    Rect::new(x, inner.y + first_row, w, h),
                    HitTarget::ReleaseButton(Box::new(d.button_action(Button::Extra(*n)))),
                );
            }
        }
    }
    if let Some(label) = check.first() {
        // Aligned like the body: padded left under paragraphs, else centred.
        let pad = if d.paragraphs { DIALOG_PAD } else { 0 };
        let label = label.clone();
        // L11 UX review 4: a box not on offer is greyed and inert.
        let disabled = d.check.as_ref().is_some_and(|c| c.disabled.is_some());
        let (key, text) = if disabled {
            (theme.muted(), theme.muted())
        } else {
            (Style::default().fg(theme.key), text)
        };
        let (box_part, rest) = label.split_at(label.find(' ').unwrap_or(label.len()));
        let spans = |lead: String| {
            Line::from(vec![
                Span::raw(lead),
                Span::styled(box_part.to_owned(), key),
                Span::styled(rest.to_owned(), text),
            ])
        };
        // A blank row, then the box: after the body and the command
        // (and after the toggle rows, which have it already).
        if toggles.is_empty() {
            lines.push(Line::raw(""));
        }
        let row = u16::try_from(lines.len()).unwrap_or(u16::MAX);
        let w = width(&label).min(inner.width);
        let x = if d.paragraphs {
            lines.push(spans(" ".repeat(usize::from(pad))).alignment(Alignment::Left));
            inner.x + pad
        } else {
            lines.push(spans(String::new()));
            inner.x + (inner.width - w) / 2
        };
        // A label too long for one row goes on under the box (L7 UX
        // review 2: the whole sentence, never cut).
        let more = check.get(1..).unwrap_or_default();
        for l in more {
            let line = Line::styled(format!("{}{l}", " ".repeat(usize::from(pad))), text);
            lines.push(if d.paragraphs {
                line.alignment(Alignment::Left)
            } else {
                line
            });
        }
        let rows = u16::try_from(1 + more.len()).unwrap_or(1);
        if !disabled && row < inner.height.saturating_sub(1) {
            let h = rows
                .min(inner.height.saturating_sub(1).saturating_sub(row))
                .max(1);
            let r = Rect::new(x, inner.y + row, w, h);
            hits.push(
                r,
                HitTarget::ReleaseButton(Box::new(crate::dialog::check_toggle())),
            );
        }
    }
    lines.push(Line::styled(ellipsize(&d.keys, inner.width), theme.muted()));
    frame.render_widget(Paragraph::new(lines).alignment(Alignment::Center), inner);

    draw_buttons(state, d, inner, frame, hits);
}

/// The dialog's buttons on the last row of `inner`, centred: every
/// `[ label ]`, 3 cells apart (2 when tight), each a release target.
fn draw_buttons(state: &AppState, d: &Dialog, inner: Rect, frame: &mut Frame, hits: &mut HitMap) {
    let theme = &state.theme;
    let y = inner.y + inner.height.saturating_sub(1);
    let buttons = d.buttons();
    let texts: Vec<String> = buttons.iter().map(|(_, l)| format!("[ {l} ]")).collect();
    let gap = button_gap(d, inner.width);
    let total = buttons_width_with(d, gap);
    let mut x = inner.x + inner.width.saturating_sub(total) / 2;
    for ((button, _), text) in buttons.iter().zip(texts) {
        let w = width(&text).min((inner.x + inner.width).saturating_sub(x));
        if w == 0 {
            break;
        }
        let selected = d.selected == *button;
        let destructive = *button == Button::Confirm && d.destructive;
        let style = theme.button(destructive, selected);
        let r = Rect::new(x, y, w, 1);
        // An extra button's letter is drawn the way the quick menus draw
        // theirs (accent, bold, underlined), so the key shows on screen
        // (SCOPE-MAN UX review: `T` in `[ Turn enforcement off ]`).
        let key = match button {
            Button::Extra(n) => d.extras.get(usize::from(*n)).map(|e| e.key),
            _ => None,
        };
        let line = match key {
            Some(k) => {
                let mark = button_letter_style(theme, style, selected);
                let label = text
                    .strip_prefix("[ ")
                    .and_then(|t| t.strip_suffix(" ]"))
                    .unwrap_or(&text);
                let mut spans = vec![Span::styled("[ ", style)];
                spans.extend(crate::ui::quick_menu::lettered(label, Some(k), style, mark));
                spans.push(Span::styled(" ]", style));
                Line::from(spans)
            }
            None => Line::from(Span::styled(text, style)),
        };
        frame.render_widget(Paragraph::new(line), r);
        hits.push(
            r,
            HitTarget::ReleaseButton(Box::new(d.button_action(*button))),
        );
        x = x.saturating_add(w).saturating_add(gap);
    }
}

/// The style of a dialog button's shortcut letter over the button's own
/// `style` (playtest G1): bold and underlined, so it reads in 16 colours
/// and with `color = "none"`. A selected button keeps its fill and its
/// text colour (the quick menus' `accent` letter was `accent` on the
/// `accent` fill there: invisible); an unselected one draws the letter in
/// `text`, apart from the button's `accent` label.
pub(crate) fn button_letter_style(
    theme: &crate::theme::Theme,
    style: Style,
    selected: bool,
) -> Style {
    let mark = Modifier::BOLD | Modifier::UNDERLINED;
    if selected {
        style.add_modifier(mark)
    } else {
        style.fg(theme.text).add_modifier(mark)
    }
}

/// A command as dialog rows in `cells` cells: `$ ` then the command,
/// continuation rows hanging 2 cells under it. Every character is kept
/// (spaces are never collapsed); rows break after a space, a token longer
/// than a row after its `/`s and `=`s (QA-1776: `--user-data-dir=` then
/// the path), and only a piece longer than a row inside
/// (UX §15.17 #11: `--shares` never reads as `--` and `shares`). Controls, bidi and zero-width
/// formatting are shown as `\u{..}` escapes so what is drawn is what
/// runs.
pub(crate) fn command_rows(command: &str, prompt: &str, cells: u16) -> Vec<String> {
    command_rows_with(&[Seg::Text(command)], prompt, cells).0
}

/// A piece of a command line for [`command_rows_with`]: text wrapped as
/// usual, or one token kept whole (a group of flags' `[Hexglass 0.1 · 3
/// flags ▸]`).
enum Seg<'a> {
    Text(&'a str),
    Atom(String),
}

/// Where a [`Seg::Atom`] landed: row, first cell after the row's prefix,
/// width in cells.
pub(crate) type AtomAt = (usize, u16, u16);

/// A dialog's code block as rows in `cells` cells, with where its group's
/// token landed (`docs/ux/browser.md`, "Hexglass flags as one group").
pub(crate) fn code_rows(
    code: &crate::dialog::CommandBlock,
    cells: u16,
) -> (Vec<String>, Option<AtomAt>) {
    let Some(g) = &code.group else {
        return command_rows_with(&[Seg::Text(&code.text)], code.prompt, cells);
    };
    let at = g.at.min(code.text.len());
    let (before, after) = match (code.text.get(..at), code.text.get(at..)) {
        (Some(b), Some(a)) => (b, a),
        _ => (code.text.as_str(), ""),
    };
    let flags = format!(" {}", g.flags.join(" "));
    let mut segs = vec![Seg::Text(before), Seg::Text(" "), Seg::Atom(g.token())];
    if g.expanded {
        segs.push(Seg::Text(&flags));
    }
    segs.push(Seg::Text(after));
    command_rows_with(&segs, code.prompt, cells)
}

fn command_rows_with(segs: &[Seg], prompt: &str, cells: u16) -> (Vec<String>, Option<AtomAt>) {
    let room = usize::from(cells.saturating_sub(2).max(1));
    let mut rows: Vec<String> = Vec::new();
    let mut row = String::new();
    let mut used = 0usize;
    let mut atom_at: Option<AtomAt> = None;
    let cw = |c: char| usize::from(width(c.encode_utf8(&mut [0; 4])));
    // Tokens: runs of non-spaces and single spaces of the text pieces, the
    // atom whole; `true` marks the atom.
    let mut tokens: Vec<(Vec<char>, bool)> = Vec::new();
    for seg in segs {
        match seg {
            Seg::Atom(t) => tokens.push((t.chars().collect(), true)),
            Seg::Text(t) => {
                let glyphs: Vec<char> = t
                    .chars()
                    .flat_map(|c| {
                        if hexe_core::http::display::is_hidden_char(c) {
                            format!("\\u{{{:x}}}", u32::from(c))
                                .chars()
                                .collect::<Vec<_>>()
                        } else {
                            vec![c]
                        }
                    })
                    .collect();
                let mut i = 0;
                while i < glyphs.len() {
                    // A token: a run of non-spaces, or a single space.
                    let end = if glyphs.get(i) == Some(&' ') {
                        i + 1
                    } else {
                        glyphs
                            .iter()
                            .skip(i)
                            .position(|c| *c == ' ')
                            .map_or(glyphs.len(), |p| i + p)
                    };
                    tokens.push((glyphs.get(i..end).unwrap_or_default().to_vec(), false));
                    i = end;
                }
            }
        }
    }
    for (token, atom) in &tokens {
        let token = token.as_slice();
        let w: usize = token.iter().map(|c| cw(*c)).sum();
        if *atom {
            // Whole on a fresh row when it does not fit this one.
            if used + w > room && used > 0 {
                rows.push(std::mem::take(&mut row));
                used = 0;
            }
            atom_at = Some((
                rows.len(),
                u16::try_from(used + 2).unwrap_or(u16::MAX),
                u16::try_from(w.min(room)).unwrap_or(u16::MAX),
            ));
            for &c in token {
                let cwid = cw(c);
                if used + cwid > room && used > 0 {
                    rows.push(std::mem::take(&mut row));
                    used = 0;
                }
                row.push(c);
                used += cwid;
            }
            continue;
        }
        // Whole on a fresh row when it fits one; a longer token (a path,
        // `--flag=/a/path`) breaks after its `/`s and `=`s, a piece only
        // inside when it alone is longer than a row (L3/L5 review M3: never
        // `common.t` / `xt`).
        let pieces: Vec<&[char]> = if w <= room {
            vec![token]
        } else {
            // A path right after `=` keeps its leading `/` (`=` then
            // `/home/…`, never `=/` then `home/…`).
            let mut out: Vec<&[char]> = Vec::new();
            let mut at = 0;
            // Where a lone `/` right after an `=` piece started: it joins
            // the piece after it.
            let mut held: Option<usize> = None;
            for p in token.split_inclusive(|c| matches!(c, '/' | '=')) {
                let after_eq = out.last().is_some_and(|l| l.last() == Some(&'='));
                let start = held.take().unwrap_or(at);
                at += p.len();
                if p == ['/'] && after_eq && at < token.len() {
                    held = Some(start);
                    continue;
                }
                out.push(token.get(start..at).unwrap_or(p));
            }
            out
        };
        for piece in pieces {
            let w: usize = piece.iter().map(|c| cw(*c)).sum();
            if used + w > room && used > 0 && w <= room {
                rows.push(std::mem::take(&mut row));
                used = 0;
            }
            for &c in piece {
                let w = cw(c);
                if used + w > room && used > 0 {
                    rows.push(std::mem::take(&mut row));
                    used = 0;
                }
                row.push(c);
                used += w;
            }
        }
    }
    rows.push(row);
    // QA-2965: a continuation row whose content starts with a space (the
    // separator before a group's expanded flags) takes that space as its
    // prefix's second cell, so its content aligns with the other rows at
    // the same indent instead of sitting one cell right. Every character
    // is kept; the group token's column moves with the prefix.
    let rows = rows
        .into_iter()
        .enumerate()
        .map(|(i, r)| {
            if i == 0 {
                format!("{prompt}{r}")
            } else {
                let lead = r.chars().take_while(|c| *c == ' ').count().min(2);
                if lead > 0 {
                    if let Some((row, col, _)) = atom_at.as_mut() {
                        if *row == i {
                            *col = col.saturating_sub(u16::try_from(lead).unwrap_or(u16::MAX));
                        }
                    }
                    format!("{}{r}", " ".repeat(2 - lead))
                } else {
                    format!("  {r}")
                }
            }
        })
        .collect();
    (rows, atom_at)
}

/// `s` safe to draw in at most `cells` cells: controls, bidi and
/// zero-width formatting become `·` (project names and paths come from
/// files on disk), then it is cut with `…`.
fn safe(s: &str, cells: u16) -> String {
    let clean: String = s
        .chars()
        .take(usize::from(cells).saturating_add(1))
        .map(|c| {
            if hexe_core::http::display::is_hidden_char(c) {
                '·'
            } else {
                c
            }
        })
        .collect();
    ellipsize(&clean, cells)
}

/// [`safe`], cut from the left (`…/x/acme`): for paths, whose tail tells
/// them apart.
fn safe_left(s: &str, cells: u16) -> String {
    let clean: String = s
        .chars()
        .map(|c| {
            if hexe_core::http::display::is_hidden_char(c) {
                '·'
            } else {
                c
            }
        })
        .collect();
    super::ellipsize_left(&clean, cells)
}

/// The project picker (V0): a palette-like box with a text line, the open
/// project in the bottom border and one row per project.
fn render_projects(
    state: &AppState,
    p: &ProjectPicker,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
) {
    let (w, h) = projects_size(state, p, area);
    // Anchored like the palette, off pane borders (`projects.md` §10 #13).
    let rect = anchored(frame, area, w, h);
    draw_projects(state, p, rect, true, frame, hits);
}

/// The width and height the picker's box wants on a screen of `area`.
pub(super) fn projects_size(state: &AppState, p: &ProjectPicker, area: Rect) -> (u16, u16) {
    let n = u16::try_from(p.rows(&state.project).len())
        .unwrap_or(u16::MAX)
        .clamp(1, PALETTE_MAX_ROWS);
    (
        area.width.saturating_sub(4).min(PALETTE_MAX_WIDTH),
        n.saturating_add(3),
    )
}

/// Draws the picker's box in `rect`; `caret` puts the terminal cursor in
/// its text line.
pub(super) fn draw_projects(
    state: &AppState,
    p: &ProjectPicker,
    rect: Rect,
    caret: bool,
    frame: &mut Frame,
    hits: &mut HitMap,
) {
    let theme = &state.theme;
    let rows = p.rows(&state.project);
    frame.render_widget(Clear, rect);
    let current = if p.mode == ProjectMode::Startup {
        " hexe ".to_owned()
    } else if state.project.name.is_empty() {
        " no project · history in memory ".to_owned()
    } else if state.project.temporary {
        format!(" now: {} (unsaved) ", safe(&state.project.name, 24))
    } else {
        format!(" now: {} ", safe(&state.project.name, 32))
    };
    let keys = match p.mode {
        ProjectMode::Startup => " Enter open · Esc quit ",
        _ => " Enter pick · Esc close ",
    };
    let mut block = overlay_block(state, p.mode.title())
        .title_bottom(Line::styled(current.clone(), theme.muted()).alignment(Alignment::Left));
    // The key text only with a 2-cell gap to the project name (the status
    // bar repeats it); never over it.
    if width(&current)
        .saturating_add(width(keys))
        .saturating_add(2)
        <= rect.width.saturating_sub(2)
    {
        block = block.title_bottom(Line::styled(keys, theme.muted()).alignment(Alignment::Right));
    }
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    hits.push(rect, HitTarget::Overlay);
    if inner.height == 0 || inner.width == 0 {
        return;
    }
    // The shared one-line input (E8): caret, selection, scrolled window.
    crate::line_input::render_row(
        &p.query,
        Span::styled("› ", theme.accented()),
        p.placeholder(),
        inner,
        Style::default().fg(theme.text),
        caret,
        theme,
        frame,
    );
    let list = Rect {
        y: inner.y.saturating_add(1),
        height: inner.height.saturating_sub(1),
        ..inner
    };
    let visible = usize::from(list.height);
    let selected = p.selected.min(rows.len().saturating_sub(1));
    let offset = (selected + 1).saturating_sub(visible);
    for (row, (i, r)) in rows
        .iter()
        .enumerate()
        .skip(offset)
        .take(visible)
        .enumerate()
    {
        let y = list
            .y
            .saturating_add(u16::try_from(row).unwrap_or(u16::MAX));
        let row_rect = Rect::new(list.x, y, list.width, 1);
        let is_sel = i == selected;
        let enabled = r.target.is_some();
        let base = if is_sel && enabled {
            theme.selected()
        } else {
            Style::default().fg(theme.text)
        };
        let marker = if is_sel {
            Span::styled(FOCUS_MARKER, theme.accented())
        } else {
            Span::raw(" ".repeat(usize::from(width(FOCUS_MARKER))))
        };
        let room = list.width.saturating_sub(width(FOCUS_MARKER));
        // A refusal is worded for the whole row (UX V0-3) and drawn in its
        // colour, not as a disabled row (UX V0-2).
        let (label, label_style) = match &r.kind {
            RowKind::Refusal(why) | RowKind::RefusalCreateBelow(why) => {
                // A 1-cell gutter on the right, as the marker column keeps
                // on the left (V0 review #19).
                let room = room.saturating_sub(1);
                let (text, level) = if matches!(r.kind, RowKind::RefusalCreateBelow(_)) {
                    why.copy_create_below(room)
                } else {
                    why.copy(room)
                };
                let color = match level {
                    ToastLevel::Warn => theme.warn,
                    _ => theme.danger,
                };
                (safe(&text, room), Style::default().fg(color))
            }
            _ if enabled => (safe(&r.label, room), Style::default()),
            _ => (
                safe(&r.label, room),
                Style::default().fg(theme.text_disabled),
            ),
        };
        let detail_room = room.saturating_sub(width(&label)).saturating_sub(2);
        let mut spans = vec![marker, Span::styled(label, label_style)];
        if !r.detail.is_empty() && detail_room > 3 {
            let detail = match r.kind {
                // Paths keep their distinguishing tail (QA-69).
                RowKind::PathDetail => safe_left(&r.detail, detail_room),
                _ => safe(&r.detail, detail_room),
            };
            spans.push(Span::raw("  "));
            spans.push(Span::styled(detail, theme.muted()));
        }
        frame.render_widget(Paragraph::new(Line::from(spans)).style(base), row_rect);
        hits.push(row_rect, HitTarget::PaletteRow(i));
    }
    // A3: the list's scroll bar, on the frame.
    crate::ui::kit::scrollbar::overlay(
        rect,
        list,
        0,
        rows.len(),
        offset,
        frame.buffer_mut(),
        hits,
        theme,
    );
}
