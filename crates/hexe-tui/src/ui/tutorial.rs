//! The tutorial's layer (Q6, `docs/ux/tour.md` §5.2, §9, §17): pure, from
//! state, drawn last.
//!
//! - **The anchor** is resolved in the frame being drawn (the hit map and
//!   the named regions the surfaces recorded), lit, and everything else is
//!   dimmed as under a modal backdrop (foreground to `border`, no bold,
//!   underline or reverse; backgrounds kept). In 16 colours the anchor is
//!   bold; without colour it is bold between `▶` and `◀`.
//! - **The callout** (`surface`, thick `border_focus` frame, `Tutorial ·
//!   <Chapter>` left and the count right in its top edge) sits right above
//!   the anchor, or below it, with the tail `▼`/`▲` set into its edge at the
//!   anchor; at 16 rows or fewer it is a three-row strip above the status
//!   line.
//! - **The status line** reads `Tutorial │ <label>` with the step's key
//!   hint (a hit target: the step's second lit thing) and `Esc leave`.
//! - **The cards**: the tutorial map (storyboard C) and the last card
//!   (storyboard D), drawn by [`render_card`] as overlays.
//!
//! Every button is a hit target carrying an [`Action::Tutorial`], so the
//! mouse does what the keys do.

use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use ratatui::Frame;

use super::{ellipsize, width, word_wrap};
use crate::action::Action;
use crate::app::tutorial_app::{ANCHOR_SLOT, CALLOUT_SLOT, FAILED_SLOT, TUTORIAL_NOTE};
use crate::app::{AppState, Overlay};
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::shell::glyphs::Glyphs;
use crate::theme::Depth;
use crate::tutorial::anchor::{self, Anchor, Region, Scene};
use crate::tutorial::model::Kind;
use crate::tutorial::{Card, CardButton, CardKind, TutorialCmd};

/// Widest callout.
const CALLOUT_MAX: u16 = 64;
/// Under this width the step's short words are used.
const SHORT_BELOW: u16 = 70;
/// At this height or less the callout is the three-row strip.
pub const STRIP_AT: u16 = 16;
/// Rows of the strip.
const STRIP_ROWS: u16 = 3;
/// Most rows of the box: its frame, two lines of words, the lines it may
/// add (what was shown, the plain words, what went wrong, the help key), a
/// blank row and the buttons.
const BOX_ROWS: u16 = 10;
/// Widest card.
const CARD_MAX: u16 = 70;

/// The width the callout's words wrap at on a screen `width` cells wide
/// (frame and padding off; the strip form is wider).
pub fn callout_inner(width: u16) -> u16 {
    width.saturating_sub(4).min(CALLOUT_MAX).saturating_sub(4)
}

/// Rows an open list leaves the callout above the status line while a step
/// is on (`ui::menu`), on a screen `height` rows high: its strip, or its
/// tallest box when the step lights a row of the list (`lit`). The tallest,
/// not what it takes now: a line it adds later then moves no row.
pub(super) fn callout_rows(height: u16, lit: bool) -> u16 {
    if lit && height > STRIP_AT {
        BOX_ROWS
    } else {
        STRIP_ROWS
    }
}

/// Draws the tutorial layer over the finished frame (see the module docs).
pub fn render(state: &AppState, frame: &mut Frame, hits: &mut HitMap) {
    let area = frame.area();
    if area.width < super::MIN_WIDTH || area.height < super::MIN_HEIGHT {
        return;
    }
    if !state.tutorial_live() {
        // The dead-key rung outside the tutorial: the help hint lights.
        if state.tutorial.help_lit() && state.overlay.is_none() {
            light_help_hint(state, frame.buffer_mut(), hits, area);
        }
        return;
    }
    let drawn = hexe_core::contain::contained(|| draw(state, frame, &mut *hits));
    if drawn.is_err() {
        hits.note(TUTORIAL_NOTE, FAILED_SLOT, LayoutNote::Area(area));
    }
}

/// What the renderer needs from the step, resolved from the live keymap.
#[derive(Clone)]
struct Copy {
    title: String,
    corner: String,
    words: Vec<String>,
    parts: Vec<(bool, String)>,
    extra: Vec<(Style, String)>,
    look: bool,
    wandered: bool,
}

fn copy(state: &AppState, inner: u16) -> Option<Copy> {
    let r = state.tutorial.runner.as_ref()?;
    let at = r.at?;
    let ch = r.data.chapters.get(at.chapter)?;
    let st = r.step.as_ref()?;
    let theme = &state.theme;
    let short = state.screen.is_some_and(|s| s.width < SHORT_BELOW)
        || state.screen.is_some_and(|s| s.height <= STRIP_AT);
    let step = r.current();
    let text = match step {
        Some(s) => match (&s.short, short) {
            (Some(sh), true) => sh.clone(),
            _ => s.words.clone(),
        },
        None => ch.learned.clone(),
    };
    let filled = if step.is_none() {
        state.tutorial_fill_learned(&text)
    } else {
        state.tutorial_fill(&text)
    };
    let mut words = word_wrap(&filled, inner);
    words.truncate(2);
    let parts = step
        .map(|s| {
            s.parts
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    (
                        st.parts_done.get(i).copied().unwrap_or(false),
                        state.tutorial_fill(&p.label),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let mut extra = Vec::new();
    if let Some(said) = &st.said {
        extra.push((theme.muted(), said.clone()));
    }
    if let Some(s) = step {
        if st.stuck {
            extra.push((
                Style::default().fg(theme.text),
                state.tutorial_fill(&s.plain),
            ));
        }
        if let Some((_, says)) = s.wrong.as_ref().filter(|_| st.wrong) {
            extra.push((Style::default().fg(theme.warn), state.tutorial_fill(says)));
        }
        if st.not_yet {
            let lost = s.nudge_lost.as_ref().filter(|_| st.wandered);
            let nudge = lost.unwrap_or(&s.nudge);
            extra.push((
                Style::default().fg(theme.warn),
                format!("Not yet · {}", state.tutorial_fill(nudge)),
            ));
        }
    }
    if state.tutorial.help_lit() {
        extra.push((
            Style::default().fg(theme.text),
            state.tutorial_fill("{app.help} lists the keys for this place"),
        ));
    }
    let corner = match r.count() {
        Some((1, _)) | None => format!("leads found {} of 3", r.leads.len()),
        Some((n, m)) => format!("{n} of {m}"),
    };
    Some(Copy {
        title: format!("Tutorial · {}", ch.title),
        corner,
        words,
        parts,
        extra,
        look: step.is_none_or(|s| s.kind == Kind::Look),
        wandered: st.wandered,
    })
}

/// The scene the anchors resolve in: the open menu's rows and the revealed
/// insertion points' labels.
fn scene(state: &AppState, screen: Rect) -> Scene {
    let mut s = Scene {
        screen,
        context_row: state.context_row_at(screen.height),
        ..Scene::default()
    };
    if let Some(Overlay::Menu(m)) = &state.overlay {
        for (li, level) in m.levels().iter().enumerate() {
            for (ri, e) in level.entries.iter().enumerate() {
                if let crate::menu::Entry::Item(it) = e {
                    s.menu_rows
                        .push((li, ri, it.action.clone(), it.label.to_lowercase()));
                }
            }
        }
    }
    // A row lit by its path: the list's rows by id, looked up only now
    // (the list names its rows by id, QA-1861).
    let by_path = state.tutorial_step().is_some_and(|st| {
        st.anchors
            .iter()
            .chain(st.also.iter())
            .any(|a| matches!(a, Anchor::Row(Some(_))))
    });
    if by_path {
        if let Some(facts) = state.active_tool().map(crate::tools::tutorial_facts_of) {
            let list = facts.list.and_then(|l| l.rows).unwrap_or_default();
            s.rows = list
                .into_iter()
                .filter_map(|r| r.id.map(|id| (id, r.path)))
                .chain(facts.selection.and_then(|x| x.id.map(|id| (id, x.label))))
                .collect();
        }
    }
    if let Some(v) = &state.insertion {
        s.points = v
            .points()
            .iter()
            .map(crate::app::tutorial_app::point_label)
            .collect();
    }
    s
}

fn draw(state: &AppState, frame: &mut Frame, hits: &mut HitMap) {
    #[cfg(test)]
    if state.tutorial.panic_render.get() {
        panic!("tutorial test panic (callout)");
    }
    let area = frame.area();
    let theme = &state.theme;
    let step = state.tutorial_step();
    // QA-2054: the box of an overlay the step asked for (a menu, the help,
    // the palette): the callout goes beside it when there is room, so the
    // rows the step talks about stay in sight.
    let avoid = state
        .overlay
        .as_ref()
        .filter(|o| !matches!(o, Overlay::Tutorial(_)))
        .and_then(|_| {
            hits.regions()
                .iter()
                .rev()
                .find(|(_, t)| *t == HitTarget::Overlay)
                .map(|(r, _)| *r)
        });
    // The status line first: the step's key hint is a lit thing.
    let status = super::status_bar::row(state, area);
    draw_status(state, step, status, frame.buffer_mut(), hits);
    let scene = scene(state, area);
    let resolve = |a: &Anchor| anchor::resolve(a, hits, &scene);
    let lit = step.and_then(|s| s.anchors.iter().find_map(resolve));
    let also = step.and_then(|s| s.also.as_ref()).and_then(resolve);
    // QA-2300: everything the callout must leave in sight — the lit thing,
    // the second lit thing, the step's other anchors (a fallback that
    // merely encloses the lit one adds nothing), the rows its words tell
    // the user to read (`keep`), the selected row, the open overlay.
    let mut keep: Vec<Rect> = Vec::new();
    keep.extend(lit);
    keep.extend(also);
    if let (Some(s), Some(l)) = (step, lit) {
        for r in s.anchors.iter().filter_map(resolve) {
            if !encloses(r, l) {
                keep.push(r);
            }
        }
        keep.extend(s.keep.iter().filter_map(resolve));
    }
    keep.extend(resolve(&Anchor::Region(Region::SelectedRow)));
    let status_row = area.bottom().saturating_sub(1);
    let mut keep: Vec<Rect> = keep
        .into_iter()
        .filter_map(|r| inked(frame.buffer_mut(), r.intersection(area)))
        // The tutorial's own status line is never covered anyway.
        .filter(|r| !(r.y == status_row && r.height == 1))
        .collect();
    // An open overlay is kept whole: its frame is part of what is read.
    keep.extend(avoid.map(|r| r.intersection(area)));
    for (i, r) in keep.iter().take(KEEP_MAX).enumerate() {
        hits.note(TUTORIAL_NOTE, KEEP_SLOT + i, LayoutNote::Area(*r));
    }
    let closing = step.is_none();
    if let Some(r) = lit {
        hits.note(TUTORIAL_NOTE, ANCHOR_SLOT, LayoutNote::Area(r));
    } else if closing {
        hits.note(
            TUTORIAL_NOTE,
            ANCHOR_SLOT,
            LayoutNote::Area(Rect::default()),
        );
    }
    let lit_rects: Vec<Rect> = [lit, also].into_iter().flatten().collect();
    // Audit D5: a picture's half blocks are dimmed in both halves.
    let saved =
        crate::render_view::image::save_half_blocks(hits.images(), area, frame.buffer_mut());
    dim(frame.buffer_mut(), area, status, &lit_rects, theme);
    crate::shell::top_panel::repaint_edges(hits, frame.buffer_mut(), theme);
    crate::render_view::image::dim_half_blocks(
        &saved,
        frame.buffer_mut(),
        theme.bg,
        theme.depth(),
        theme.variant() == crate::theme::Variant::Light,
        |at| at.y != status.y && !lit_rects.iter().any(|r| r.contains(at)),
    );
    for r in &lit_rects {
        mark_lit(frame.buffer_mut(), *r, area, theme);
    }
    let strip = area.height <= STRIP_AT;
    let inner_w = if strip {
        area.width.saturating_sub(2)
    } else {
        callout_inner(area.width)
    };
    let Some(c) = copy(state, inner_w.max(10)) else {
        return;
    };
    if strip {
        draw_strip(state, &c, area, frame, hits);
    } else {
        draw_callout(state, &c, lit, &keep, area, frame, hits);
    }
}

/// [`TUTORIAL_NOTE`] slots from here: what the callout keeps clear (tests).
pub const KEEP_SLOT: usize = 3;
/// Most keep-clear rects noted.
const KEEP_MAX: usize = 16;

/// True if `outer` holds all of `inner` (a fallback anchor around the lit
/// one).
fn encloses(outer: Rect, inner: Rect) -> bool {
    outer.x <= inner.x
        && outer.y <= inner.y
        && outer.right() >= inner.right()
        && outer.bottom() >= inner.bottom()
}

/// True if the cell's symbol is drawn ink: not blank, not a frame or rule
/// (box drawing).
fn is_ink(sym: &str) -> bool {
    sym.chars()
        .any(|c| !c.is_whitespace() && !('\u{2500}'..='\u{257F}').contains(&c))
}

/// The part of `r` that holds ink: the bounding box of its drawn cells
/// (`None` when nothing is drawn there). A list pane taller than its rows,
/// a pane frame, blank space: none of it needs to stay in sight.
pub(crate) fn inked(buf: &Buffer, r: Rect) -> Option<Rect> {
    let (mut x0, mut y0, mut x1, mut y1) = (u16::MAX, u16::MAX, 0u16, 0u16);
    for y in r.top()..r.bottom() {
        for x in r.left()..r.right() {
            if buf
                .cell(Position::new(x, y))
                .is_some_and(|c| is_ink(c.symbol()))
            {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
    }
    (x1 > x0 && y1 > y0).then(|| Rect::new(x0, y0, x1 - x0, y1 - y0))
}

/// `area` below the top bar's panel: [`place_clear`] keeps its top
/// row (then the context line) clear, as it kept row 0 before the bar.
pub(crate) fn under_bar(area: Rect) -> Rect {
    let bar = crate::shell::top_panel::rows(area.height).min(area.height);
    Rect {
        y: area.y + bar,
        height: area.height - bar,
        ..area
    }
}

/// Where a `w`×`h` box goes so that it covers none of `keep` (QA-2300):
/// right above or right below `lit` when that is free, else the free spot
/// nearest to it (beside it, further up or down); with nothing lit, low
/// and centred. Row 0 and the status line stay clear. `None` when no spot
/// is free; the second value is true when the box is below `lit` (its tail
/// in the top edge).
pub(crate) fn place_clear(
    area: Rect,
    lit: Option<Rect>,
    keep: &[Rect],
    w: u16,
    h: u16,
) -> Option<(Rect, bool)> {
    let top = area.y.saturating_add(1);
    let bottom = area.bottom().saturating_sub(1);
    if w == 0 || h == 0 || w > area.width || top.saturating_add(h) > bottom {
        return None;
    }
    let x_min = area.x.saturating_add(1).min(area.right().saturating_sub(w));
    let x_max = area.right().saturating_sub(w + 1).max(x_min);
    let clamp = |x: i32| -> u16 {
        u16::try_from(x.max(0))
            .unwrap_or(u16::MAX)
            .clamp(x_min, x_max)
    };
    let target = lit.unwrap_or(Rect::new(area.x + area.width / 2, bottom, 0, 0));
    let mid = i32::from(target.x) + i32::from(target.width) / 2;
    let (wi, mut xs) = (i32::from(w), Vec::new());
    xs.push(clamp(mid - wi / 2));
    xs.push(x_min);
    xs.push(x_max);
    for r in keep.iter().chain(lit.iter()) {
        xs.push(clamp(i32::from(r.right()) + 1));
        xs.push(clamp(i32::from(r.x) - wi - 1));
        xs.push(clamp(i32::from(r.x)));
    }
    xs.sort_unstable();
    xs.dedup();
    let mut best: Option<((u32, u32, u8), Rect)> = None;
    for y in top..=bottom.saturating_sub(h) {
        for &x in &xs {
            let r = Rect::new(x, y, w, h);
            if keep.iter().any(|k| k.intersects(r)) {
                continue;
            }
            let dy = if r.bottom() <= target.y {
                target.y - r.bottom()
            } else if r.y >= target.bottom() {
                r.y - target.bottom()
            } else {
                0
            };
            let centre = i32::from(r.x) + wi / 2;
            let dx = (centre - mid).unsigned_abs();
            // Above first on a tie (the tail points down at the anchor).
            let below = u8::from(r.y >= target.bottom());
            let score = (u32::from(dy) * 8 + dx, dx, below);
            if best.as_ref().is_none_or(|(b, _)| score < *b) {
                best = Some((score, r));
            }
        }
    }
    best.map(|(_, r)| (r, r.y >= target.bottom()))
}

/// A row for the one-line callout that covers none of `keep`: a blank row
/// first (`blank`, e.g. under a short list, rather than its column
/// header), then the one nearest to `lit` (with nothing lit, the lowest);
/// never the status line.
fn free_row(
    area: Rect,
    lit: Option<Rect>,
    keep: &[Rect],
    blank: impl Fn(u16) -> bool,
) -> Option<u16> {
    let bottom = area.bottom().saturating_sub(1);
    let near = lit.map_or(bottom, |l| l.y);
    (area.y..bottom)
        .filter(|y| {
            let row = Rect::new(area.x, *y, area.width, 1);
            !keep.iter().any(|k| k.intersects(row))
        })
        .min_by_key(|y| (!blank(*y), y.abs_diff(near), u16::MAX - *y))
}

/// `Tutorial │ <label>`, the step's key hint, `Esc leave` (storyboard B).
fn draw_status(
    state: &AppState,
    step: Option<&crate::tutorial::model::Step>,
    row: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
) {
    let theme = &state.theme;
    let bar = Style::default().bg(theme.surface).fg(theme.text);
    buf.set_style(row, bar);
    for x in row.left()..row.right() {
        if let Some(c) = buf.cell_mut(Position::new(x, row.y)) {
            // A clean row: the status bar's own bold must not leak in.
            c.reset();
            c.set_style(bar);
        }
    }
    // The tutorial's own line: the tool's hints beneath are not clickable.
    hits.push(row, HitTarget::Overlay);
    hits.name(row, Region::StatusLine);
    let head = " Tutorial ";
    // QA-2404: a live toast (`Created F-3 · …`) takes the label's place,
    // so what an action did is never hidden under the tutorial's line.
    let (label, label_style) = match state.toast.as_ref() {
        Some(t) => {
            let color = match t.level {
                crate::toast::ToastLevel::Info => theme.text,
                crate::toast::ToastLevel::Success => theme.ok,
                crate::toast::ToastLevel::Warn => theme.warn,
                crate::toast::ToastLevel::Error => theme.danger,
            };
            (
                format!("│ {}{}", t.level.glyph(), t.text),
                Style::default()
                    .fg(color)
                    .bg(theme.surface)
                    .add_modifier(Modifier::BOLD),
            )
        }
        None => (format!("│ {}", state.tutorial.label()), bar),
    };
    let (x, _) = buf.set_stringn(
        row.x,
        row.y,
        head,
        usize::from(row.width),
        Style::default()
            .fg(theme.accent)
            .bg(theme.surface)
            .add_modifier(Modifier::BOLD),
    );
    // QA-2301: read where focus is, else where the step came on (the
    // filter prompt shadows `/`; insertion points are an app-level mode
    // the tool's own chain does not hold).
    let chains = state.tutorial_chains();
    let chain = chains.first().cloned().unwrap_or_default();
    let labels = state.labeler();
    let compact = |a: &Action| {
        chains
            .iter()
            .find_map(|c| labels.full_preferring(a, c, None))
    };
    // The step's key hints (the actions its anchors name in the status
    // line), then `Esc leave`.
    let mut right: Vec<(String, Action)> = Vec::new();
    if let Some(s) = step {
        let mut actions: Vec<(Action, Option<crate::keymap::Context>)> = Vec::new();
        for a in s.anchors.iter().chain(s.also.iter()) {
            if let Anchor::Hint(m) = a {
                actions.extend(m.action().map(|a| (a, None)));
            }
        }
        // QA-2052: this line replaces the status line's hints, so the keys
        // the step's words name are its click targets too (a key and a
        // click are the same `Action`): `v peek`, `Space menu`, `F9 points`.
        actions.extend(step_keys(state, s));
        for (action, pinned) in actions {
            if right.iter().any(|(_, a)| *a == action) {
                continue;
            }
            // QA-2301: a key pinned to its place reads from there.
            let key = pinned
                .and_then(|c| labels.full_preferring(&action, &[c], None))
                .or_else(|| compact(&action))
                .unwrap_or_else(|| "palette".to_owned());
            let word = hint_word(&action);
            let text = if word.is_empty() {
                key
            } else {
                format!("{key} {word}")
            };
            right.push((text, action));
        }
    }
    let esc = labels
        .full_preferring(&Action::Cancel, &chain, None)
        .unwrap_or_else(|| "Esc".to_owned());
    right.push((format!("{esc} leave"), Action::Tutorial(TutorialCmd::Leave)));
    let total_of = |right: &[(String, Action)]| {
        right
            .iter()
            .map(|(t, _)| width(t))
            .sum::<u16>()
            .saturating_add(3 * right.len() as u16)
    };
    // The step's keys give way from the last; `Esc leave` and the head
    // with a little of the label always stay.
    let keep = row.width.saturating_sub(width(head) + 12);
    while right.len() > 1 && total_of(&right) > keep {
        right.remove(right.len() - 2);
    }
    let total = total_of(&right);
    let mut rx = row.right().saturating_sub(total);
    let room = rx.saturating_sub(x).saturating_sub(1);
    buf.set_stringn(
        x,
        row.y,
        ellipsize(&label, room),
        usize::from(room),
        label_style,
    );
    for (i, (text, action)) in right.into_iter().enumerate() {
        if i > 0 {
            buf.set_stringn(
                rx,
                row.y,
                " · ",
                3,
                Style::default().fg(theme.text_muted).bg(theme.surface),
            );
            rx = rx.saturating_add(3);
        } else {
            rx = rx.saturating_add(2);
        }
        let w = width(&text);
        let key_end = text.find(' ').unwrap_or(text.len());
        let (key, rest) = text.split_at(key_end);
        let (kx, _) = buf.set_stringn(
            rx,
            row.y,
            key,
            usize::from(w),
            Style::default()
                .fg(theme.key)
                .bg(theme.surface)
                .add_modifier(Modifier::BOLD),
        );
        buf.set_stringn(kx, row.y, rest, usize::from(w), bar);
        hits.push(
            Rect::new(rx, row.y, w.min(row.right().saturating_sub(rx)), 1),
            HitTarget::Button(Box::new(action)),
        );
        rx = rx.saturating_add(w);
    }
}

/// The word after a status-line key.
fn hint_word(a: &Action) -> &'static str {
    match a.id() {
        "app.help" => "help",
        "app.palette" => "palette",
        "shell.go_menu" => "go to",
        "shell.mode_menu" => "modes",
        "leader.open" => "menu",
        "nav.search" => "filter",
        "nav.cancel" => "back",
        "nav.confirm" => "open",
        "traffic.peek" => "peek",
        "recast.send_to" => "recast",
        "recast.switch_to" => "show",
        "recast.cast" => "cast",
        "recast.history_prev" => "older",
        "insertion.toggle" => "points",
        "insertion.next" => "next",
        "insertion.open" => "checks",
        "scanner.open" => "open",
        "scanner.show" => "scans",
        "scanner.rerun" => "rerun",
        "settings.toggle" => "change",
        "settings.edit" => "edit",
        "view.raw" => "raw",
        "view.brief" => "brief",
        _ => "",
    }
}

/// The keys the step's words name that the status line offers as click
/// targets (QA-2052): bindable actions, not the tutorial's own `[ Next ]`
/// (a button already), `Enter` (a double click) nor moving the selection; `{nav.cancel}` only while
/// an overlay is up (with none it is `Esc leave`'s key).
fn step_keys(
    state: &AppState,
    step: &crate::tutorial::model::Step,
) -> Vec<(Action, Option<crate::keymap::Context>)> {
    const SKIP: &[&str] = &[
        "tutorial.next",
        // `Enter` opens what a double click on the row opens.
        "nav.confirm",
        "nav.up",
        "nav.down",
        "nav.top",
        "nav.bottom",
    ];
    let mut out = Vec::new();
    let named = crate::tutorial::words::placeholders(&step.words)
        .into_iter()
        .chain(crate::tutorial::words::placeholders(&step.plain));
    for id in named {
        let (id, pinned) = match id.split_once('@') {
            Some((id, c)) => (id.to_owned(), crate::keymap::Context::from_name(c)),
            None => (id, None),
        };
        // A quick menu's letter (`{lens.map@go_menu}`) is that menu's row.
        if pinned.is_some_and(|c| c.is_quick_menu()) {
            continue;
        }
        let id = id.as_str();
        if SKIP.contains(&id) || (id == "nav.cancel" && state.overlay.is_none()) {
            continue;
        }
        if let Some(a) = Action::from_id(id) {
            if !out.iter().any(|(b, _)| *b == a) {
                out.push((a, pinned));
            }
        }
    }
    out
}

/// Dims everything but `lit` (and the tutorial's status line) with the
/// shared backdrop style ([`crate::theme::Theme::backdrop`]: `border` at
/// every colour depth, no SGR 2 without colour; A-535).
fn dim(buf: &mut Buffer, area: Rect, status: Rect, lit: &[Rect], theme: &crate::theme::Theme) {
    for y in area.top()..area.bottom() {
        if y == status.y {
            continue;
        }
        for x in area.left()..area.right() {
            let p = Position::new(x, y);
            if lit.iter().any(|r| r.contains(p)) {
                continue;
            }
            if let Some(c) = buf.cell_mut(p) {
                let st = theme.backdrop(c.style());
                c.set_style(st);
            }
        }
    }
}

/// The lit form: bold in 16 colours, bold between `▶` and `◀` without
/// colour (`tour.md` §17).
pub(crate) fn mark_lit(buf: &mut Buffer, r: Rect, area: Rect, theme: &crate::theme::Theme) {
    let depth = theme.depth();
    if matches!(depth, Depth::C16 | Depth::None) {
        for y in r.top()..r.bottom() {
            for x in r.left()..r.right() {
                if let Some(c) = buf.cell_mut(Position::new(x, y)) {
                    c.set_style(c.style().add_modifier(Modifier::BOLD));
                }
            }
        }
    }
    if depth != Depth::None {
        return;
    }
    let plain = theme.glyphs == Glyphs::Plain;
    let (open, close) = if plain { (">", "<") } else { ("▶", "◀") };
    // The middle row; of two the upper one (an entry of a two-row top bar).
    let down = if r.height == 2 { 0 } else { r.height / 2 };
    let y = r.y.saturating_add(down);
    // Just outside the anchor, or in its own edge cell at the screen edge.
    let left = if r.x > area.x { r.x - 1 } else { r.x };
    let right = if r.right() < area.right() {
        r.right()
    } else {
        r.right().saturating_sub(1)
    };
    for (x, g) in [(left, open), (right, close)] {
        if let Some(c) = buf.cell_mut(Position::new(x, y)) {
            c.set_symbol(g);
            c.set_style(Style::default().add_modifier(Modifier::BOLD));
        }
    }
}

/// The content rows of the callout: words, parts, extra lines.
fn body_lines(state: &AppState, c: &Copy, inner: u16) -> Vec<Line<'static>> {
    let theme = &state.theme;
    let plain = theme.glyphs == Glyphs::Plain || theme.depth() == Depth::None;
    let mut lines: Vec<Line<'static>> = c
        .words
        .iter()
        .map(|w| Line::styled(w.clone(), Style::default().fg(theme.text)))
        .collect();
    for (done, label) in &c.parts {
        let (mark, st) = match (done, plain) {
            (true, false) => (
                "✓ ",
                Style::default().fg(theme.ok).add_modifier(Modifier::BOLD),
            ),
            (false, false) => ("○ ", theme.muted()),
            (true, true) => ("[x] ", Style::default().add_modifier(Modifier::BOLD)),
            (false, true) => ("[ ] ", Style::default()),
        };
        lines.push(Line::from(vec![
            Span::styled(mark, st),
            Span::styled(
                ellipsize(label, inner.saturating_sub(width(mark))),
                Style::default().fg(theme.text),
            ),
        ]));
    }
    for (st, text) in &c.extra {
        lines.push(Line::styled(ellipsize(text, inner), *st));
    }
    lines
}

/// A row of callout buttons: label and command.
type Buttons = Vec<(&'static str, TutorialCmd)>;

/// The buttons: `[ Next ]` for a step that is only read (P-DE-1: it has
/// nothing to show), `[ Show me ]` for the others (and `[ Take me back ]`)
/// left, `[ Back ]  [ Skip ]` right.
fn buttons(c: &Copy) -> (Buttons, Buttons) {
    let mut left = vec![if c.look {
        ("[ Next ]", TutorialCmd::Next)
    } else {
        ("[ Show me ]", TutorialCmd::ShowMe)
    }];
    if c.wandered {
        left.push(("[ Take me back ]", TutorialCmd::TakeBack));
    }
    let right = vec![
        ("[ Back ]", TutorialCmd::Back),
        ("[ Skip ]", TutorialCmd::Skip),
    ];
    (left, right)
}

/// Draws one row of buttons in `row`, recording their hits.
fn draw_buttons(state: &AppState, c: &Copy, row: Rect, buf: &mut Buffer, hits: &mut HitMap) {
    let (left, right) = buttons(c);
    let style = state.theme.button(false, false);
    let mut x = row.x;
    for (label, cmd) in left {
        let w = width(label);
        if x.saturating_add(w) > row.right() {
            break;
        }
        buf.set_stringn(x, row.y, label, usize::from(w), style);
        hits.push(
            Rect::new(x, row.y, w, 1),
            HitTarget::Button(Box::new(Action::Tutorial(cmd))),
        );
        x = x.saturating_add(w).saturating_add(2);
    }
    let total: u16 = right
        .iter()
        .map(|(l, _)| width(l).saturating_add(2))
        .sum::<u16>()
        .saturating_sub(2);
    let mut rx = row.right().saturating_sub(total).max(x);
    for (label, cmd) in right {
        let w = width(label);
        if rx.saturating_add(w) > row.right() {
            break;
        }
        buf.set_stringn(rx, row.y, label, usize::from(w), style);
        hits.push(
            Rect::new(rx, row.y, w, 1),
            HitTarget::Button(Box::new(Action::Tutorial(cmd))),
        );
        rx = rx.saturating_add(w).saturating_add(2);
    }
}

/// The callout (QA-2300): a framed box in free space, never over what the
/// step lights or tells the user to read (`keep`); narrower re-wrapped
/// boxes when the full one finds no room, then the one-line form on a free
/// row, the strip only when no row is free.
fn draw_callout(
    state: &AppState,
    c: &Copy,
    lit: Option<Rect>,
    keep: &[Rect],
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
) {
    let full = area.width.saturating_sub(4).min(CALLOUT_MAX);
    let mut widths = vec![full];
    widths.extend(
        [52, 44, 36]
            .into_iter()
            .filter(|w| *w < full && *w >= BESIDE_MIN),
    );
    for w in widths {
        let narrow;
        let cc = if w == full {
            c
        } else {
            match copy(state, w.saturating_sub(4)) {
                Some(n) => {
                    narrow = n;
                    &narrow
                }
                None => continue,
            }
        };
        // Every button fits (none is dropped from a narrower box).
        let (lb, rb) = buttons(cc);
        let need: u16 = lb
            .iter()
            .chain(rb.iter())
            .map(|(l, _)| width(l).saturating_add(2))
            .sum::<u16>()
            .saturating_sub(2);
        if need > w.saturating_sub(4) {
            continue;
        }
        let body = body_lines(state, cc, w.saturating_sub(4));
        // Frame (2) + body + a blank row + buttons.
        let h = u16::try_from(body.len())
            .unwrap_or(8)
            .saturating_add(4)
            .min(BOX_ROWS);
        if let Some((rect, tail_top)) = place_clear(under_bar(area), lit, keep, w, h) {
            let tail = lit.filter(|a| touches(*a, rect));
            draw_box(state, cc, rect, tail, tail_top, frame, hits);
            return;
        }
    }
    let buf = frame.buffer_mut();
    let blank = |y: u16| inked(buf, Rect::new(area.x, y, area.width, 1)).is_none();
    match free_row(area, lit, keep, blank) {
        Some(y) => draw_line(state, c, Rect::new(area.x, y, area.width, 1), frame, hits),
        None => draw_strip(state, c, area, frame, hits),
    }
}

/// True if `rect` sits right above or right below `a`, sharing columns
/// (the tail then points at it).
fn touches(a: Rect, rect: Rect) -> bool {
    let cols = rect.x < a.right() && a.x < rect.right();
    cols && (rect.bottom() == a.y || rect.y == a.bottom())
}

/// The one line a compact callout shows: what went wrong (QA-2303, `Not
/// that one, …`) says the most, then the `Not yet ·` nudge, then the
/// step's words.
fn compact_line(c: &Copy, theme: &crate::theme::Theme) -> (Style, String) {
    let warn = Some(theme.warn);
    c.extra
        .iter()
        .find(|(st, t)| st.fg == warn && !t.starts_with("Not yet"))
        .or_else(|| c.extra.iter().rev().find(|(_, t)| t.starts_with("Not yet")))
        .map(|(st, t)| (*st, t.clone()))
        .unwrap_or_else(|| (Style::default().fg(theme.text), c.words.join(" ")))
}

/// Narrowest box worth drawing beside an overlay (frame included).
const BESIDE_MIN: u16 = 30;

/// The one-line callout (QA-2054): the title and the step's words, then its
/// buttons, on `row`. The words matter more: the title goes first when both
/// do not fit (the status line already names the tutorial).
fn draw_line(state: &AppState, c: &Copy, row: Rect, frame: &mut Frame, hits: &mut HitMap) {
    let theme = &state.theme;
    let (left, right) = buttons(c);
    let buttons_w: u16 = left
        .iter()
        .chain(right.iter())
        .map(|(l, _)| width(l).saturating_add(2))
        .sum();
    let words_w = width(&c.words.join(" "));
    let mut title = format!(" {} ", c.title);
    if width(&title) + words_w + buttons_w + 1 > row.width {
        title = " ".to_owned();
    }
    let title_w = width(&title);
    let room = row
        .width
        .saturating_sub(title_w)
        .saturating_sub(buttons_w)
        .saturating_sub(1);
    let line = compact_line(c, theme);
    let text = ellipsize(&line.1, room);
    // Only as wide as it needs (QA-2300): the rest of the row stays what it
    // was (the backdrop of an open overlay stays clickable).
    let used = title_w.saturating_add(width(&text)).saturating_add(1);
    let row = Rect {
        width: used
            .saturating_add(buttons_w)
            .saturating_add(1)
            .min(row.width),
        ..row
    };
    frame.render_widget(Clear, row);
    let buf = frame.buffer_mut();
    buf.set_style(row, Style::default().bg(theme.surface).fg(theme.text));
    buf.set_stringn(
        row.x,
        row.y,
        &title,
        usize::from(row.width),
        theme.accented().bg(theme.surface),
    );
    buf.set_stringn(
        row.x.saturating_add(title_w),
        row.y,
        &text,
        usize::from(room),
        line.0.bg(theme.surface),
    );
    hits.push(row, HitTarget::Overlay);
    hits.name(row, Region::Callout);
    hits.note(TUTORIAL_NOTE, CALLOUT_SLOT, LayoutNote::Area(row));
    let buttons_row = Rect::new(
        row.x.saturating_add(used),
        row.y,
        row.width.saturating_sub(used).saturating_sub(1),
        1,
    );
    draw_buttons(state, c, buttons_row, buf, hits);
}

/// The framed callout in `rect`, with its tail toward `tail` (an anchor it
/// does not cover) in its top edge when `tail_top`, else its bottom edge.
fn draw_box(
    state: &AppState,
    c: &Copy,
    rect: Rect,
    tail: Option<Rect>,
    tail_top: bool,
    frame: &mut Frame,
    hits: &mut HitMap,
) {
    let theme = &state.theme;
    let inner = rect.width.saturating_sub(4);
    let body = body_lines(state, c, inner);
    frame.render_widget(Clear, rect);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Thick)
        .border_style(Style::default().fg(theme.border_focus))
        .title(Span::styled(format!(" {} ", c.title), theme.accented()))
        .title_top(corner_line(&c.corner, theme))
        .style(Style::default().bg(theme.surface).fg(theme.text));
    let inner_rect = block.inner(rect);
    frame.render_widget(block, rect);
    hits.push(rect, HitTarget::Overlay);
    hits.name(rect, Region::Callout);
    hits.note(TUTORIAL_NOTE, CALLOUT_SLOT, LayoutNote::Area(rect));
    let text_rect = Rect {
        x: inner_rect.x.saturating_add(1),
        width: inner_rect.width.saturating_sub(2),
        height: inner_rect.height.saturating_sub(2),
        ..inner_rect
    };
    frame.render_widget(Paragraph::new(body), text_rect);
    let row = Rect::new(
        text_rect.x,
        inner_rect.bottom().saturating_sub(1),
        text_rect.width,
        1,
    );
    draw_buttons(state, c, row, frame.buffer_mut(), hits);
    // The tail, set into the edge facing the anchor.
    if let Some(a) = tail {
        let tx = (a.x + a.width / 2).clamp(rect.x + 2, rect.right().saturating_sub(3));
        let ty = if tail_top {
            rect.y
        } else {
            rect.bottom().saturating_sub(1)
        };
        // Never into the title or the count: the nearest plain edge cell.
        let buf = frame.buffer_mut();
        let edge = |x: u16| {
            buf.cell(Position::new(x, ty))
                .is_some_and(|c| matches!(c.symbol(), "━" | "─" | "-" | "="))
        };
        let Some(tx) = (0..rect.width)
            .flat_map(|d| [tx.checked_sub(d), tx.checked_add(d)])
            .flatten()
            .filter(|x| *x >= rect.x + 2 && *x + 2 < rect.right())
            .find(|x| edge(*x))
        else {
            return;
        };
        let plain = theme.glyphs == Glyphs::Plain;
        let (glyph, ty) = if tail_top {
            (if plain { "^" } else { "▲" }, rect.y)
        } else {
            (
                if plain { "v" } else { "▼" },
                rect.bottom().saturating_sub(1),
            )
        };
        if let Some(cell) = frame.buffer_mut().cell_mut(Position::new(tx, ty)) {
            cell.set_symbol(glyph);
            cell.set_style(
                Style::default()
                    .fg(if theme.depth() == Depth::C16 {
                        theme.accent
                    } else {
                        theme.border_focus
                    })
                    .bg(theme.surface),
            );
        }
    }
}

/// The three-row strip above the status line (16 rows or fewer).
fn draw_strip(state: &AppState, c: &Copy, area: Rect, frame: &mut Frame, hits: &mut HitMap) {
    let theme = &state.theme;
    let y = area.bottom().saturating_sub(STRIP_ROWS + 1);
    let rect = Rect::new(area.x, y, area.width, STRIP_ROWS);
    frame.render_widget(Clear, rect);
    let buf = frame.buffer_mut();
    buf.set_style(rect, Style::default().bg(theme.surface).fg(theme.text));
    // Row 1: the rule with the title and the count.
    let rule = Style::default().fg(theme.border_focus).bg(theme.surface);
    for x in rect.left()..rect.right() {
        if let Some(cell) = buf.cell_mut(Position::new(x, rect.y)) {
            cell.set_symbol("━");
            cell.set_style(rule);
        }
    }
    buf.set_string(
        rect.x + 1,
        rect.y,
        format!(" {} ", c.title),
        theme.accented(),
    );
    let corner = format!(" {} ", c.corner);
    buf.set_string(
        rect.right().saturating_sub(width(&corner) + 1),
        rect.y,
        &corner,
        theme.muted(),
    );
    // Row 2: the `Not yet ·` line for a moment, else the words.
    let line = compact_line(c, theme);
    buf.set_stringn(
        rect.x + 1,
        rect.y + 1,
        ellipsize(&line.1, rect.width.saturating_sub(2)),
        usize::from(rect.width.saturating_sub(2)),
        line.0,
    );
    hits.push(rect, HitTarget::Overlay);
    hits.name(rect, Region::Callout);
    hits.note(TUTORIAL_NOTE, CALLOUT_SLOT, LayoutNote::Area(rect));
    let row = Rect::new(rect.x + 1, rect.y + 2, rect.width.saturating_sub(2), 1);
    draw_buttons(state, c, row, buf, hits);
}

/// Outside the tutorial, three dead keys in a row light the help hint (the
/// rung that becomes a live tip in Q8).
fn light_help_hint(state: &AppState, buf: &mut Buffer, hits: &HitMap, area: Rect) {
    let scene = Scene {
        screen: area,
        context_row: state.context_row_at(area.height),
        ..Scene::default()
    };
    let help = Anchor::Hint(crate::tutorial::model::ActionMatcher {
        id: "app.help".into(),
        family: false,
    });
    if let Some(r) = anchor::resolve(&help, hits, &scene) {
        mark_lit(buf, r, area, &state.theme);
        for x in r.left()..r.right() {
            if let Some(c) = buf.cell_mut(Position::new(x, r.y)) {
                c.set_style(
                    c.style()
                        .fg(state.theme.accent)
                        .add_modifier(Modifier::BOLD),
                );
            }
        }
    }
}

// ---- the cards ---------------------------------------------------------------

/// The leads' names, for the last card.
const LEAD_NAMES: [&str; 3] = [
    "an error page",
    "a cart that takes negative amounts",
    "a search that echoes input",
];

/// The tutorial map (storyboard C) or the last card (storyboard D),
/// contained like the callout: a panic drawing it notes [`FAILED_SLOT`] and
/// the app ends the tutorial with a toast (the card closes), never the
/// session.
pub fn render_card(
    state: &AppState,
    card: &Card,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
) {
    let drawn = hexe_core::contain::contained(|| draw_card(state, card, area, frame, &mut *hits));
    if drawn.is_err() {
        hits.note(TUTORIAL_NOTE, FAILED_SLOT, LayoutNote::Area(area));
    }
}

fn draw_card(state: &AppState, card: &Card, area: Rect, frame: &mut Frame, hits: &mut HitMap) {
    #[cfg(test)]
    if state.tutorial.panic_render.get() {
        panic!("tutorial test panic (card)");
    }
    // Q8's cards: the first-start question and the practice list.
    if matches!(card.kind, CardKind::Question | CardKind::Practice) {
        super::live::draw_card(state, card, area, frame, hits);
        return;
    }
    let Some(r) = state.tutorial.runner.as_ref() else {
        return;
    };
    let theme = &state.theme;
    let w = area.width.saturating_sub(4).min(CARD_MAX);
    let inner = w.saturating_sub(2);
    let plain = theme.glyphs == Glyphs::Plain;
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut rows: Vec<(usize, usize)> = Vec::new(); // (line index, chapter)
                                                    // Playtest B4: the last card's browser offers, drawn as buttons on a
                                                    // line of the body (line index, buttons).
    let mut offer_row: Option<(usize, Vec<CardButton>)> = None;
    let (title, corner, button_row): (&str, String, Vec<CardButton>) = match card.kind {
        CardKind::Map => {
            lines.push(Line::default());
            for (i, ch) in r.data.chapters.iter().enumerate() {
                let done = r.done.contains(&i);
                let mark = if i == card.row {
                    if plain {
                        ">"
                    } else {
                        "▸"
                    }
                } else if done {
                    if plain {
                        "x"
                    } else {
                        "✓"
                    }
                } else {
                    " "
                };
                let text = format!(
                    "{mark} {} {:<18} {} min   {}",
                    i + 1,
                    ch.title,
                    ch.minutes,
                    ch.summary
                );
                let st = if i == card.row {
                    theme.selected()
                } else {
                    Style::default().fg(theme.text)
                };
                rows.push((lines.len(), i));
                let mark_st = if done && i != card.row {
                    Style::default().fg(theme.ok)
                } else {
                    st
                };
                let (m, rest) = text.split_at(mark.len());
                lines.push(Line::from(vec![
                    Span::styled(m.to_owned(), mark_st),
                    Span::styled(ellipsize(rest, inner.saturating_sub(1)), st),
                ]));
            }
            lines.push(Line::default());
            lines.push(Line::default());
            (
                "Tutorial",
                format!("leads found {} of 3", r.leads.len()),
                vec![
                    CardButton::Continue,
                    CardButton::StartOver,
                    CardButton::Close,
                ],
            )
        }
        CardKind::Last => {
            let found: Vec<&str> = r
                .leads
                .iter()
                .filter_map(|l| LEAD_NAMES.get(usize::from(*l).saturating_sub(1)).copied())
                .collect();
            let sentence = match found.as_slice() {
                [] => "No leads found yet: they are still there to find.".to_owned(),
                [a] => format!("{}.", capital(a)),
                [a, b] => format!("{} and {b}.", capital(a)),
                [a, rest @ .., z] => format!("{}, {}, and {z}.", capital(a), rest.join(", ")),
            };
            // The findings the tutorial's steps wrote down (none: not said).
            let sentence = match r.findings_made {
                0 => sentence,
                1 => format!("{sentence} You wrote down 1 as a finding."),
                n => format!("{sentence} You wrote down {n} as findings."),
            };
            for l in word_wrap(&sentence, inner.saturating_sub(1)) {
                lines.push(Line::styled(
                    format!(" {l}"),
                    Style::default().fg(theme.text),
                ));
            }
            lines.push(Line::default());
            // QA-2305: each key as it was taught — in Traffic's list first
            // (`Space` is the Space menu there, not `Alt+;`), then here,
            // then where the action is bound (Recast's cast).
            use crate::keymap::Context as Cx;
            let taught = [vec![Cx::List, Cx::History, Cx::Proxy], state.tool_chain()];
            let labels = state.labeler();
            let keys: Vec<(String, String)> = r
                .data
                .last_keys
                .iter()
                .map(|(id, does)| {
                    let k = Action::from_id(id)
                        .and_then(|a| {
                            taught
                                .iter()
                                .find_map(|c| labels.full_preferring(&a, c, None))
                                .or_else(|| {
                                    // A key of another place (Recast's cast).
                                    state.keymap.contexts().find_map(|c| {
                                        state
                                            .keymap
                                            .declared(c, &a)
                                            .iter()
                                            .find(|k| labels.deliverable(k))
                                            .map(|k| {
                                                crate::keymap::label::full(k, state.key_labels)
                                            })
                                    })
                                })
                        })
                        .unwrap_or_else(|| "palette".to_owned());
                    (k, state.tutorial_fill(does))
                })
                .collect();
            let half = keys.len().div_ceil(2);
            // Each entry keeps its 35 cells: a key wider than the 6-cell
            // column (`palette` for an unbound action, `Ctrl+Space`) takes
            // its room from the words, which are cut with `…`.
            const ENTRY: usize = 35;
            let cut = |s: &str, w: usize| ellipsize(s, u16::try_from(w).unwrap_or(u16::MAX));
            for i in 0..half {
                let mut spans = Vec::new();
                for (k, does) in [keys.get(i), keys.get(i + half)].into_iter().flatten() {
                    let k = cut(k, 16);
                    let kw = usize::from(crate::ui::width(&k)).max(6);
                    let dw = ENTRY - 3 - kw;
                    spans.push(Span::styled(
                        format!("  {k:<kw$} "),
                        Style::default().fg(theme.key).add_modifier(Modifier::BOLD),
                    ));
                    spans.push(Span::styled(
                        format!("{:<dw$}", cut(does, dw)),
                        Style::default().fg(theme.text),
                    ));
                }
                lines.push(Line::from(spans));
            }
            lines.push(Line::default());
            lines.push(Line::styled(
                format!(" {}", r.data.left_for_you),
                Style::default().fg(theme.text),
            ));
            lines.push(Line::default());
            // Playtest B4: HEXE's own browser is offered first, setting up
            // the user's own second; with no browser to start that is
            // said and the setup leads.
            let offered = state.browser_offer.offered();
            let (buttons, offers) = crate::tutorial::last_buttons(offered);
            // The buttons speak for themselves; a line is spent only on
            // why the first one is missing.
            if let crate::onboarding::BrowserOffer::Unavailable(why) = &state.browser_offer {
                let lead = format!("HEXE's own browser cannot start here: {why}.");
                for l in word_wrap(&lead, inner.saturating_sub(1)) {
                    lines.push(Line::styled(
                        format!(" {l}"),
                        Style::default().fg(theme.text),
                    ));
                }
            }
            offer_row = Some((lines.len(), buttons.iter().take(offers).copied().collect()));
            lines.push(Line::default());
            lines.push(Line::default());
            (
                "Tutorial complete",
                format!("{} of 3 leads", r.leads.len()),
                buttons.into_iter().skip(offers).collect(),
            )
        }
        CardKind::Question | CardKind::Practice => return,
    };
    // Frame (2) + lines + the buttons + a blank row.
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
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Thick)
        .border_style(Style::default().fg(theme.border_focus))
        .title(Span::styled(format!(" {title} "), theme.accented()))
        .title_top(corner_line(&corner, theme))
        .style(Style::default().bg(theme.surface).fg(theme.text));
    let body = block.inner(rect);
    frame.render_widget(block, rect);
    hits.push(rect, HitTarget::Overlay);
    let shown = usize::from(body.height.saturating_sub(2));
    frame.render_widget(
        Paragraph::new(lines.into_iter().take(shown).collect::<Vec<_>>()),
        body,
    );
    for (li, chapter) in rows {
        let ly = body.y.saturating_add(u16::try_from(li).unwrap_or(u16::MAX));
        if ly < body.bottom().saturating_sub(2) {
            hits.push(
                Rect::new(body.x, ly, body.width, 1),
                HitTarget::Button(Box::new(Action::Tutorial(TutorialCmd::Chapter(chapter)))),
            );
        }
    }
    // The buttons, the first the default; on the last card the selected
    // one (`Tab` moves it, playtest B4).
    let selected = (card.kind == CardKind::Last)
        .then(|| crate::tutorial::last_selected(card.row, state.browser_offer.offered()));
    let by = body.bottom().saturating_sub(2);
    let mut button_rows = vec![(by, button_row)];
    if let Some((li, buttons)) = offer_row {
        let y = body.y.saturating_add(u16::try_from(li).unwrap_or(u16::MAX));
        if li < shown && y < by {
            button_rows.insert(0, (y, buttons));
        }
    }
    for (y, buttons) in button_rows {
        let mut x = body.x.saturating_add(2);
        for (i, b) in buttons.into_iter().enumerate() {
            let label = format!("[ {} ]", b.label());
            let lw = width(&label);
            if x.saturating_add(lw) > body.right() {
                break;
            }
            let on = selected.map_or(i == 0 && y == by, |s| s == b);
            frame
                .buffer_mut()
                .set_stringn(x, y, &label, usize::from(lw), theme.button(false, on));
            hits.push(
                Rect::new(x, y, lw, 1),
                HitTarget::Button(Box::new(Action::Tutorial(TutorialCmd::Card(b)))),
            );
            x = x.saturating_add(lw).saturating_add(2);
        }
    }
    // The card's status line: `Tutorial │ <label>    Enter … · Esc close`.
    let status = super::status_bar::row(state, area);
    let buf = frame.buffer_mut();
    let bar = Style::default().bg(theme.surface).fg(theme.text);
    buf.set_style(status, bar);
    for xx in status.left()..status.right() {
        if let Some(c) = buf.cell_mut(Position::new(xx, status.y)) {
            c.reset();
            c.set_style(bar);
        }
    }
    let chain = vec![crate::keymap::Context::Tutorial];
    let labels = state.labeler();
    let enter = labels
        .full_preferring(&Action::Tutorial(TutorialCmd::Next), &chain, None)
        .or_else(|| labels.full_preferring(&Action::Confirm, &chain, None))
        .unwrap_or_else(|| "Enter".to_owned());
    let esc = labels
        .full_preferring(&Action::Cancel, &chain, None)
        .unwrap_or_else(|| "Esc".to_owned());
    let what = match card.kind {
        CardKind::Map => "continue",
        CardKind::Last => selected.map_or("keep exploring", CardButton::verb),
        CardKind::Question | CardKind::Practice => "close",
    };
    let right = format!("{enter} {what} · {esc} close ");
    // Q8: the last card names the practice list, a click opens it.
    if card.kind == CardKind::Last {
        let key =
            crate::tutorial::words::key("tutorial.practice", &chain, &labels).unwrap_or_default();
        let key = key
            .strip_prefix("palette › ")
            .map_or(key.clone(), |_| "palette".to_owned());
        let text = format!("Practice tasks · {key}");
        let x = status.x.saturating_add(width(" Tutorial │ "));
        // Playtest B4: `Tab` is named where the practice hint keeps its
        // room beside it.
        let tabbed = format!("{enter} {what} · Tab next · {esc} close ");
        let fits = status
            .right()
            .saturating_sub(width(&tabbed))
            .saturating_sub(x)
            .saturating_sub(1)
            >= width(&text);
        let right = if fits { tabbed } else { right };
        let room = status
            .right()
            .saturating_sub(width(&right))
            .saturating_sub(x)
            .saturating_sub(1);
        let head = Style::default()
            .fg(theme.accent)
            .bg(theme.surface)
            .add_modifier(Modifier::BOLD);
        buf.set_stringn(
            status.x,
            status.y,
            " Tutorial ",
            usize::from(status.width),
            head,
        );
        buf.set_stringn(x.saturating_sub(2), status.y, "│ ", 2, bar);
        let shown = ellipsize(&text, room);
        buf.set_stringn(x, status.y, &shown, usize::from(room), bar);
        hits.push(
            Rect::new(x, status.y, width(&shown).min(room), 1),
            HitTarget::Button(Box::new(Action::Tutorial(TutorialCmd::Practice))),
        );
        let rx = status.right().saturating_sub(width(&right));
        buf.set_stringn(rx, status.y, &right, usize::from(width(&right)), bar);
        return;
    }
    let head = " Tutorial ";
    let (hx, _) = buf.set_stringn(
        status.x,
        status.y,
        head,
        usize::from(status.width),
        Style::default()
            .fg(theme.accent)
            .bg(theme.surface)
            .add_modifier(Modifier::BOLD),
    );
    let rx = status.right().saturating_sub(width(&right));
    let label = format!("│ {}", state.tutorial.label());
    buf.set_stringn(
        hx,
        status.y,
        ellipsize(&label, rx.saturating_sub(hx).saturating_sub(1)),
        usize::from(rx.saturating_sub(hx)),
        bar,
    );
    buf.set_stringn(rx, status.y, &right, usize::from(width(&right)), bar);
}

/// The frame's right caption: the count or the leads, then one rule cell
/// before the corner (storyboards B, C, D).
fn corner_line(text: &str, theme: &crate::theme::Theme) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!(" {text} "), theme.muted()),
        Span::styled("━", Style::default().fg(theme.border_focus)),
    ])
    .alignment(ratatui::layout::Alignment::Right)
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_callout_takes_free_space_and_never_covers_what_it_keeps() {
        let area = Rect::new(0, 0, 80, 24);
        // Room above: right above, tail at the bottom edge.
        let lit = Rect::new(0, 14, 80, 4);
        let (r, below) = place_clear(area, Some(lit), &[lit], 64, 6).unwrap_or_default();
        assert_eq!((r.y, r.bottom(), below), (8, 14, false));
        // Room below only: right below, tail in the top edge.
        let lit = Rect::new(0, 1, 80, 3);
        let (r, below) = place_clear(area, Some(lit), &[lit], 64, 6).unwrap_or_default();
        assert_eq!((r.y, below), (4, true));
        // QA-2300 (capture 015): the lit filter in row 0 and the one row it
        // leaves on screen just below: the box goes below that row.
        let filter = Rect::new(20, 0, 10, 1);
        let row = Rect::new(18, 2, 60, 1);
        let (r, _) = place_clear(area, Some(filter), &[filter, row], 64, 6).unwrap_or_default();
        assert!(!r.intersects(row) && !r.intersects(filter), "{r:?}");
        assert_eq!(r.y, 3, "right below the row it keeps: {r:?}");
        // Beside a tall kept box when neither above nor below is free.
        let help = Rect::new(0, 1, 44, 22);
        let (r, _) = place_clear(area, Some(help), &[help], 34, 6).unwrap_or_default();
        assert!(r.x >= 44 && r.right() <= 80, "{r:?}");
        // No room at all: none (the one-line form takes over).
        let wall = Rect::new(0, 1, 80, 22);
        assert_eq!(place_clear(area, Some(wall), &[wall], 30, 6), None);
        assert_eq!(free_row(area, Some(wall), &[wall], |_| false), Some(0));
        assert_eq!(
            free_row(area, None, &[Rect::new(0, 0, 80, 23)], |_| true),
            None
        );
        // A blank row before a nearer drawn one (a list's column header).
        let list = Rect::new(0, 2, 80, 20);
        assert_eq!(free_row(area, Some(list), &[list], |y| y == 22), Some(22));
    }

    #[test]
    fn only_drawn_cells_need_to_stay_in_sight() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 20, 10));
        // A pane frame and three rows of text inside a tall pane.
        for y in 0..10 {
            buf.set_string(0, y, "│", Style::default());
        }
        buf.set_string(2, 1, "GET /a", Style::default());
        buf.set_string(2, 3, "GET /bb", Style::default());
        assert_eq!(
            inked(&buf, Rect::new(0, 0, 20, 10)),
            Some(Rect::new(2, 1, 7, 3))
        );
        assert_eq!(
            inked(&buf, Rect::new(0, 5, 20, 5)),
            None,
            "a frame is no ink"
        );
    }
}
