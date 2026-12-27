//! Pure rendering + hit-testing for the Apprentice window and sheet
//! (`docs/ux/apprentice.md` §3, §5, §6, §11).

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use ratatui::Frame;

use super::cards::{self, Btn, Card, Row, Seg, Step, Tone};
use super::{ApprenticeCmd, Extras, Window};
use crate::action::Action;
use crate::app::AppState;
use crate::hit::{HitMap, HitTarget};
use crate::theme::Theme;
use crate::ui::{ellipsize, width, word_wrap};

/// The window's width (border included).
pub const WINDOW_WIDTH: u16 = 68;
/// The window's tallest height (border included).
pub const WINDOW_MAX_HEIGHT: u16 = 20;
/// Cells between the window and the screen's right edge.
pub const RIGHT_GUTTER: u16 = 1;
/// Narrower terminals get the sheet.
pub const WINDOW_MIN_COLS: u16 = 100;
/// A window shorter than this becomes the sheet.
pub const WINDOW_MIN_HEIGHT: u16 = 10;
/// The sheet's least height.
pub const SHEET_MIN_HEIGHT: u16 = 6;
/// Cells between buttons.
const BUTTON_GAP: u16 = 3;
/// Detail rows are indented this much under the card's kind word.
const INDENT: u16 = 2;
/// Tool lines shown above the cards.
const TOOL_LINES: usize = 3;
/// Activity tags that are not tool calls.
const NOT_TOOLS: &[&str] = &[
    "listening",
    "connected",
    "disconnected",
    "stopped",
    "confirm",
];

/// Where the Apprentice draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// The framed overlay in the bottom-right corner.
    Window(Rect),
    /// The sheet above the status line, full width.
    Sheet(Rect),
}

impl Placement {
    /// The whole rect.
    pub fn rect(self) -> Rect {
        match self {
            Self::Window(r) | Self::Sheet(r) => r,
        }
    }
}

/// Where the window (or the sheet) goes on a screen of `area`; `None` below
/// the shared minimum (the too-small state is shown instead).
pub fn placement(area: Rect) -> Option<Placement> {
    if area.width < crate::ui::MIN_WIDTH || area.height < crate::ui::MIN_HEIGHT {
        return None;
    }
    // Bottom edge on the row above the status line.
    let bottom = area.y + area.height - 1;
    let tall = WINDOW_MAX_HEIGHT.min(area.height.saturating_sub(4));
    if area.width >= WINDOW_MIN_COLS && tall >= WINDOW_MIN_HEIGHT {
        // A 1-cell gutter at the right (mock A: columns 91–158 at 160).
        return Some(Placement::Window(Rect::new(
            area.x + area.width - WINDOW_WIDTH - RIGHT_GUTTER,
            bottom - tall,
            WINDOW_WIDTH,
            tall,
        )));
    }
    let h = (area.height / 2)
        .max(SHEET_MIN_HEIGHT)
        .min(area.height.saturating_sub(2));
    Some(Placement::Sheet(Rect::new(
        area.x,
        bottom - h,
        area.width,
        h,
    )))
}

/// The text area inside the window (1 cell of padding inside the frame on
/// both sides) or the sheet (padded 1 cell at the left, none at the right).
fn text_rect(place: Placement) -> Rect {
    match place {
        Placement::Window(r) => Rect::new(
            r.x + 2,
            r.y + 1,
            r.width.saturating_sub(4),
            r.height.saturating_sub(2),
        ),
        Placement::Sheet(r) => Rect::new(
            r.x + 1,
            r.y + 1,
            r.width.saturating_sub(1),
            r.height.saturating_sub(1),
        ),
    }
}

/// Where the prompt line is drawn: its rows (the `>` included) and the text
/// field after `> `. The window gives it 2 rows (its spare row), the sheet
/// one (§3.1, §3.2). The same geometry places the caret on a click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PromptGeometry {
    /// The prompt rows, `>` included.
    pub line: Rect,
    /// The text field after `> `.
    pub field: Rect,
}

/// The prompt's geometry on a screen of `area` (`None`: too small to draw).
pub fn prompt_geometry(area: Rect) -> Option<PromptGeometry> {
    let place = placement(area)?;
    let text = text_rect(place);
    if text.height < 2 || text.width < 10 {
        return None;
    }
    let spare = u16::from(matches!(place, Placement::Window(_)));
    let y = text.y + text.height - 1 - spare;
    let rows = 1 + spare;
    Some(PromptGeometry {
        line: Rect::new(text.x, y, text.width, rows),
        field: Rect::new(text.x + 2, y, text.width.saturating_sub(2), rows),
    })
}

/// The row just below the `about` line on a screen of `area` (its menu
/// opens there).
pub fn about_anchor(area: Rect) -> Option<u16> {
    let text = text_rect(placement(area)?);
    Some(text.y + 1)
}

/// The first prompt row shown in `visible` rows so the caret is in view.
pub fn prompt_first_row(caret_row: usize, visible: u16) -> usize {
    (caret_row + 1).saturating_sub(usize::from(visible.max(1)))
}

/// Draws the window (or sheet) for `win` over `area` (the whole screen),
/// recording hit regions. Pure over the state.
pub fn render(state: &AppState, win: &Window, area: Rect, frame: &mut Frame, hits: &mut HitMap) {
    let Some(place) = placement(area) else {
        return;
    };
    // AT9: a Tier-3 window shows the autonomous-run views in place of the AP6
    // exchange + cards; the frame and placement are reused by that module.
    if let Some(panel) = &win.tier3 {
        // The run panel has its own, wider placement (it grows with the
        // terminal so a waiting request can be read).
        let place = super::tier3::placement(area).unwrap_or(place);
        super::tier3::render(state, panel, place, frame, hits);
        return;
    }
    let theme = &state.theme;
    let rect = place.rect();
    frame.render_widget(Clear, rect);
    let ground = Style::default().bg(theme.surface).fg(theme.text);
    frame.render_widget(Block::default().style(ground), rect);
    // The body swallows clicks meant for the panes behind it.
    hits.push(rect, HitTarget::Overlay);

    if let Placement::Window(r) = place {
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Thick)
            .border_style(Style::default().fg(theme.border_focus))
            .style(ground);
        frame.render_widget(block, r);
    }
    let text = text_rect(place);
    edge(state, place, rect.y, frame, hits);
    if text.height < 2 || text.width < 10 {
        return;
    }

    let snapshot = &state.apprentice_snapshot;
    let extras = &state.apprentice;
    let (cards, more) = cards::shown(snapshot, extras);
    let on_prompt = super::prompt_focused(snapshot, win);
    // Exactly one focus cue (§3.3): the caret, or `▸` on the focused card.
    let focus = focused(&cards, win.focus).filter(|_| !on_prompt);

    let Some(geo) = prompt_geometry(area) else {
        return;
    };
    let about_y = text.y;
    let prompt_y = geo.line.y;
    // While an answer runs, the row above the prompt holds the spinner.
    let running = super::answering(snapshot);
    let ex_bottom = prompt_y.saturating_sub(u16::from(running));
    let ex = Rect::new(
        text.x,
        about_y + 1,
        text.width,
        ex_bottom.saturating_sub(about_y + 1),
    );

    about_line(
        state,
        win,
        &cards,
        Rect::new(text.x, about_y, text.width, 1),
        frame,
        hits,
    );
    prompt_line(state, win, &geo, frame);
    if running && prompt_y > about_y + 1 {
        spinner_row(
            state,
            Rect::new(text.x, prompt_y - 1, text.width, 1),
            frame,
            hits,
        );
    }

    let sheet = matches!(place, Placement::Sheet(_));
    // A3: the sheet's text runs to the screen's edge, so while it
    // overflows it is laid out one cell short and the bar takes that cell
    // (the window's bar lies on its frame).
    let (lines, ex_w) = exchange_lines(state, &cards, focus, more, win, sheet, ex.width, ex.height);
    let follow = on_prompt && !win.held;
    // UA1 (APPRENTICE-01): rows cut off are named, never cut silently:
    // `↑ N above · PgUp` on the area's first row, `↓ N more · PgDn` on
    // its last (CONV-14).
    let (visible, rows, up, down) = cued_view(&lines, focus, win.scroll, ex.height, follow);
    let first_y = ex.y + u16::from(up);
    for (i, line) in lines
        .iter()
        .skip(visible)
        .take(usize::from(rows))
        .enumerate()
    {
        let y = first_y + u16::try_from(i).unwrap_or(u16::MAX);
        draw_line(line, Rect::new(ex.x, y, ex_w, 1), frame, hits);
    }
    // A3: the exchange's scroll bar, beside the rows between the cues.
    let bar_x = match place {
        Placement::Window(r) => r.right().saturating_sub(1),
        Placement::Sheet(_) => ex.x + ex_w,
    };
    if ex_w < ex.width || matches!(place, Placement::Window(_)) {
        crate::ui::kit::scrollbar::render(
            Rect::new(bar_x, first_y, 1, rows),
            crate::hit::ScrollBar {
                owner: crate::hit::ScrollOwner::Overlay { part: 0 },
                axis: crate::hit::ScrollAxis::Vertical,
                total: lines.len() as u64,
                view: u64::from(rows),
                offset: visible as u64,
                goto: None,
                jump: false,
            },
            frame.buffer_mut(),
            hits,
            &state.theme,
        );
    }
    let labels = state.labeler();
    if up && visible > 0 {
        let key = labels.primary_compact(&Action::PageUp, &state.chain());
        let row = Rect::new(ex.x, ex.y, ex.width, 1);
        scroll_cue(state, &format!("↑ {visible} above"), key, row, frame);
    }
    let below = lines.len().saturating_sub(visible + usize::from(rows));
    if down && below > 0 {
        let key = labels.primary_compact(&Action::PageDown, &state.chain());
        let row = Rect::new(ex.x, first_y + rows, ex.width, 1);
        scroll_cue(state, &format!("↓ {below} more"), key, row, frame);
    }
    // The cards were drawn (QA-2015): the app reads this to learn that the
    // focused card was on screen with its cue.
    if ex.height > 0 && focus.is_some() {
        hits.note(
            crate::ui::SCREEN_NOTE,
            CARDS_SLOT,
            crate::hit::LayoutNote::Area(ex),
        );
    }
}

/// The screen-note slot the window records its drawn card area under.
pub const CARDS_SLOT: usize = 17;

/// A muted scroll cue row (`↓ 3 more · PgDn`) over the exchange area.
fn scroll_cue(state: &AppState, text: &str, key: Option<String>, row: Rect, frame: &mut Frame) {
    let theme = &state.theme;
    let mut spans = vec![Span::styled(text.to_owned(), theme.muted())];
    if let Some(k) = key {
        spans.push(Span::styled(" · ", theme.muted()));
        spans.push(Span::styled(
            k,
            Style::default().fg(theme.key).add_modifier(Modifier::BOLD),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), row);
}

/// The card that has focus: the requested one while it is shown, else the
/// newest one that needs the user, else the newest.
pub fn focused(cards: &[Card], requested: Option<u64>) -> Option<u64> {
    requested
        .filter(|id| cards.iter().any(|c| c.id == *id))
        .or_else(|| cards.iter().rev().find(|c| c.needs_me).map(|c| c.id))
        .or_else(|| cards.last().map(|c| c.id))
}

// ---------------------------------------------------------------------------
// Title edge, about line, prompt line
// ---------------------------------------------------------------------------

/// The tier chip's text and style, given the cells it may use.
fn chip(state: &AppState, room: u16) -> (String, Style) {
    let theme = &state.theme;
    let snap = &state.apprentice_snapshot;
    if !snap.running {
        return ("off".to_owned(), theme.muted());
    }
    let tier2 = snap.tier.allows_send();
    let mut style = Style::default()
        .fg(if tier2 { theme.warn } else { theme.info })
        .add_modifier(Modifier::BOLD);
    if tier2 && theme.reverse_states() {
        style = style.add_modifier(Modifier::REVERSED);
    }
    let short = if tier2 { "Tier 2" } else { "Tier 1" };
    let bare = if tier2 { "T2" } else { "T1" };
    let text = [snap.tier.label(), short, bare]
        .into_iter()
        .find(|t| width(t) <= room)
        .unwrap_or(bare);
    (text.to_owned(), style)
}

/// Where prompts go when the built-in model's endpoint is not loopback and
/// HEXE will talk to it: `remote · host:port`, `· unencrypted` for plain
/// http (§3.3; `None`: local, or the driver is off or refused).
pub fn remote_label(state: &AppState) -> Option<String> {
    use crate::engine::apprentice::DriverState as D;
    let d = &state.apprentice_snapshot.driver;
    if !d.remote || matches!(d.state, D::Unconfigured | D::Refused(_)) {
        return None;
    }
    let ep = cards::safe(d.endpoint_label.as_deref().unwrap_or("?"), 256);
    Some(if d.plaintext {
        format!("remote · {ep} · unencrypted")
    } else {
        format!("remote · {ep}")
    })
}

/// What a surface shows in place of the word `local` (AT9 honesty rule: no
/// surface says `local` while the **configured** model endpoint is remote):
/// [`remote_label`] while HEXE talks to that endpoint, else `remote ·
/// host:port · not in use` when one is configured but off, refused or not
/// yet started (an autonomous run would upload there). `None`: the endpoint
/// is loopback or not set, so `local` is true.
pub fn place_label(state: &AppState) -> Option<String> {
    remote_label(state).or_else(|| {
        let d = &state.apprentice_snapshot.driver;
        d.remote.then(|| {
            let ep = cards::safe(d.endpoint_label.as_deref().unwrap_or("?"), 256);
            // Plain http is said wherever the endpoint is named (the run
            // panel's banner says it too), in use or not.
            let wire = if d.plaintext { " · unencrypted" } else { "" };
            // An autonomous run uploads there right now: never `not in use`.
            let run = &state.tier3_snapshot;
            let in_use = (run.running || run.starting)
                && run
                    .upload_disclosure
                    .as_ref()
                    .or(run.planned_disclosure.as_ref())
                    .is_some_and(|d| d.leaves_box());
            if in_use {
                format!("remote · {ep}{wire}")
            } else if d.plaintext {
                // The wire word leads: where the label is cut in the middle
                // to fit, the cut falls in the host, never in `unencrypted`
                // (which must not be left reading `…encrypted`).
                format!("remote · unencrypted · {ep} · not in use")
            } else {
                format!("remote · {ep} · not in use")
            }
        })
    })
}

/// The window's halt button (UX-02-03 #5).
const HALT_BUTTON: &str = "[ Halt ]";

/// The top edge: ` Apprentice `, the `━` fill, the tier chip, ` · local `.
fn edge(state: &AppState, place: Placement, y: u16, frame: &mut Frame, hits: &mut HitMap) {
    let theme = &state.theme;
    let rect = place.rect();
    let rule = Style::default().fg(theme.border_focus).bg(theme.surface);
    let (lead, tail) = match place {
        Placement::Window(_) => ("┏", "━┓"),
        Placement::Sheet(_) => ("━", "━"),
    };
    // ` Apprentice · task #2 `: the thread the prompt goes to (UX 2), only
    // while it fits beside the whole chip and the whole `local` / remote
    // label (those never give way to it).
    let right_full = width(" Tier 1 · ")
        + place_label(state).map_or(width("local"), |l| width(&l))
        + width(tail)
        + 3;
    let title = edge_thread(state)
        .map(|t| format!(" Apprentice · {t} "))
        .filter(|t| width(lead) + width(t) + right_full <= rect.width)
        .unwrap_or_else(|| " Apprentice ".to_owned());
    let title = title.as_str();
    // `local`, or where prompts go when the model endpoint is not loopback:
    // `remote · host:port` (`· unencrypted`) in `warn` bold, never dropped
    // (§3.1; the endpoint is cut in the middle before the label is).
    let (local, local_style) = match place_label(state) {
        Some(label) => {
            let room = rect
                .width
                .saturating_sub(width(lead) + width(title) + width(" T1 · ") + width(tail) + 2);
            (
                ellipsize_middle(&label, room),
                Style::default()
                    .fg(theme.warn)
                    .add_modifier(Modifier::BOLD)
                    .bg(theme.surface),
            )
        }
        None => ("local".to_owned(), theme.muted().bg(theme.surface)),
    };
    // ` <chip> · local ` plus the tail and lead and title.
    let fixed = width(lead)
        + width(title)
        + width(" ")
        + width(" · ")
        + width(&local)
        + width(" ")
        + width(tail)
        + 1;
    let (chip_text, chip_style) = chip(state, rect.width.saturating_sub(fixed));
    let right_w = 1 + width(&chip_text) + width(" · ") + width(&local) + 1 + width(tail);
    let fill = rect
        .width
        .saturating_sub(width(lead) + width(title) + right_w);
    // UX-02-03 #5 (ux-loop iter 2): halting is a button inside the window
    // (`[ Halt ]` on its edge while the server runs), never only a status
    // hint beside the anchors a misclick could hit.
    let halt = state.apprentice_snapshot.running && fill >= width(HALT_BUTTON) + 2;
    let (pre, post) = if halt {
        (1, fill - 1 - width(HALT_BUTTON))
    } else {
        (fill, 0)
    };
    let mut spans = vec![
        Span::styled(lead, rule),
        Span::styled(title, theme.accented().bg(theme.surface)),
        Span::styled("━".repeat(usize::from(pre)), rule),
    ];
    if halt {
        let x = rect.x + width(lead) + width(title) + pre;
        spans.push(Span::styled(
            HALT_BUTTON,
            Style::default()
                .fg(theme.danger)
                .add_modifier(Modifier::BOLD)
                .bg(theme.surface),
        ));
        spans.push(Span::styled("━".repeat(usize::from(post)), rule));
        hits.push(
            Rect::new(x, y, width(HALT_BUTTON), 1),
            HitTarget::Button(Box::new(Action::Apprentice(ApprenticeCmd::Halt))),
        );
    }
    spans.extend([
        Span::styled(" ", rule),
        Span::styled(chip_text.clone(), chip_style.bg(theme.surface)),
        Span::styled(" · ", theme.muted().bg(theme.surface)),
        Span::styled(local.clone(), local_style),
        Span::styled(" ", rule),
        Span::styled(tail, rule),
    ]);
    frame.render_widget(
        Paragraph::new(Line::from(spans)),
        Rect::new(rect.x, y, rect.width, 1),
    );
    // The chip and `local` open the lens at `cage` (AP3).
    let chip_x = rect.x + width(lead) + width(title) + fill + 1;
    let chip_w = width(&chip_text) + width(" · ") + width(&local);
    hits.push(
        Rect::new(chip_x, y, chip_w, 1),
        HitTarget::Button(Box::new(Action::Apprentice(ApprenticeCmd::View(
            super::LensTab::Cage,
        )))),
    );
}

/// `about  …`: the frozen reference of the shown exchange, or what is
/// attached (`no selection attached`, until AP6 attaches the selection).
fn about_line(
    state: &AppState,
    win: &Window,
    cards: &[Card],
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
) {
    let theme = &state.theme;
    let snap = &state.apprentice_snapshot;
    // The built-in model (AP6): the reference of the *next* question while
    // one is typed (or no exchange exists), else the shown exchange's,
    // frozen when it was sent (§3.1). What is shown is what is sent.
    if super::prompt_enabled(snap) {
        let extras = &state.apprentice;
        let current = cards::current_exchange(snap);
        let segs = match current.filter(|_| win.prompt.text().is_empty()) {
            // Not asked from this window (the palette, a reload): the
            // references it sent, `request:23` read as `#23`.
            Some(ex) => extras.frozen.get(&ex.id).map_or_else(
                || {
                    let mut out = Vec::new();
                    for (i, r) in ex.about.iter().enumerate() {
                        if i > 0 {
                            out.push(cards::Seg::new(" · ", cards::Tone::Muted));
                        }
                        match r.strip_prefix("request:") {
                            Some(id) => out.push(cards::Seg::new(
                                format!("#{}", cards::safe(id, 24)),
                                cards::Tone::Muted,
                            )),
                            None => {
                                out.push(cards::Seg::new(cards::safe(r, 128), cards::Tone::Text))
                            }
                        }
                    }
                    out
                },
                super::About::segs,
            ),
            None => extras.about.attached(extras.attach).segs(),
        };
        let disabled = Style::default().fg(theme.text_disabled);
        let mut spans = vec![Span::styled("about  ", disabled)];
        let mut room = area.width.saturating_sub(7);
        // What is sent is what is shown (QA-1821): a long request path
        // gives way before the node or the selection is pushed off.
        let segs = fit_segs(segs, room);
        if segs.is_empty() {
            let text = if extras.attach == super::Attach::Nothing && !extras.about.is_empty() {
                "nothing attached"
            } else {
                "no selection attached"
            };
            spans.push(Span::styled(ellipsize(text, room), disabled));
        }
        for s in &segs {
            if room == 0 {
                break;
            }
            let cut = ellipsize(&s.text, room);
            room = room.saturating_sub(width(&cut));
            spans.push(Span::styled(cut, tone(theme, s.tone, false)));
        }
        frame.render_widget(Paragraph::new(Line::from(spans)), area);
        // A click opens the Attach… menu.
        hits.push(
            area,
            HitTarget::Button(Box::new(Action::Apprentice(ApprenticeCmd::AboutMenu))),
        );
        return;
    }
    let about = cards.last().and_then(|c| {
        state
            .apprentice_snapshot
            .handoffs
            .iter()
            .find(|h| h.id == c.id)
            .and_then(|h| h.asked.as_ref())
            .and_then(|a| a.about.clone())
    });
    let disabled = Style::default().fg(theme.text_disabled);
    let mut spans = vec![Span::styled("about  ", disabled)];
    let room = area.width.saturating_sub(7);
    match about {
        Some(a) => spans.push(Span::styled(
            ellipsize(
                &cards::safe(&a, hexe_core::apprentice::handoff::MAX_ABOUT),
                room,
            ),
            Style::default().fg(theme.text),
        )),
        // Where prompts come from is said once, on the prompt row (§6).
        None => spans.push(Span::styled(
            ellipsize("no selection attached", room),
            disabled,
        )),
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// Fits the `about` runs into `room` cells by cutting the widest runs
/// first, the selection's last, so every attached item keeps a visible
/// part (QA-1821).
fn fit_segs(mut segs: Vec<cards::Seg>, room: u16) -> Vec<cards::Seg> {
    let total = |s: &[cards::Seg]| s.iter().map(|x| usize::from(width(&x.text))).sum::<usize>();
    for _ in 0..segs.len() {
        let over = total(&segs).saturating_sub(usize::from(room));
        if over == 0 {
            break;
        }
        let widest = segs
            .iter()
            .enumerate()
            .filter(|(_, s)| width(&s.text) > 4)
            .max_by_key(|(_, s)| (!s.text.starts_with("selection "), width(&s.text)))
            .map(|(i, _)| i);
        let Some(i) = widest else { break };
        if let Some(s) = segs.get_mut(i) {
            let w = usize::from(width(&s.text));
            let to = u16::try_from(w.saturating_sub(over).max(4)).unwrap_or(4);
            s.text = ellipsize(&s.text, to);
        }
    }
    segs
}

/// How the user starts the Apprentice from the keyboard (§5): the live
/// chord of `apprentice.start` when it has a deliverable one, else the
/// palette route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartRoute {
    /// `apprentice.start`'s chord (`F7`).
    Key(String),
    /// The palette row: `^P › Start the Apprentice` (the palette's live
    /// chord, or the word `palette` when it has none).
    Palette(String),
}

impl StartRoute {
    /// The route, named once.
    pub fn text(&self) -> &str {
        match self {
            Self::Key(s) | Self::Palette(s) => s,
        }
    }

    /// The prompt row's off sentence: `{key} starts it`, or the palette
    /// route alone (it already says what it does).
    pub fn sentence(&self) -> String {
        match self {
            Self::Key(k) => format!("{k} starts it"),
            Self::Palette(p) => p.clone(),
        }
    }
}

/// The live way to start the Apprentice: never a key that does nothing and
/// never a hard-coded chord (§5).
pub fn start_route(state: &AppState) -> StartRoute {
    let labels = state.labeler();
    let chain = state.chain();
    let start = Action::Apprentice(ApprenticeCmd::Start);
    match labels.primary_compact(&start, &chain) {
        Some(k) => StartRoute::Key(k),
        None => {
            let p = labels
                .primary_compact(&Action::CommandPalette, &chain)
                .unwrap_or_else(|| "palette".to_owned());
            StartRoute::Palette(format!("{p} › Start the Apprentice"))
        }
    }
}

/// The prompt line (§6): the text field while the built-in model is
/// enabled, else its disabled or off sentence.
fn prompt_line(state: &AppState, win: &Window, geo: &PromptGeometry, frame: &mut Frame) {
    let theme = &state.theme;
    let snap = &state.apprentice_snapshot;
    if super::prompt_enabled(snap) {
        prompt_field(state, win, geo, frame);
        return;
    }
    let area = Rect::new(geo.line.x, geo.line.y, geo.line.width, 1);
    let refused = match &snap.driver.state {
        crate::engine::apprentice::DriverState::Refused(why) if snap.running => {
            Some(cards::safe(why, 512))
        }
        _ => None,
    };
    let text = if let Some(why) = refused {
        why
    } else if !snap.running {
        format!("Apprentice is off · {}", start_route(state).sentence())
    } else if snap.clients == 0 {
        let addr = snap
            .addr
            .map_or_else(|| "127.0.0.1".to_owned(), |a| a.to_string());
        format!("waiting for an MCP client · listening on {addr}")
    } else {
        format!(
            "prompts come from your MCP client · {} connected",
            snap.clients
        )
    };
    let caret = Style::default().fg(theme.text_disabled);
    // Word-wrapped over the prompt's rows (the window has two, the sheet
    // one), the last row cut with `…`: a refusal's "where to change it"
    // tail reads whole in the window; the body repeats it whole (§5).
    let cells = area.width.saturating_sub(2).max(1);
    let mut rows = word_wrap(&text, cells);
    let room = usize::from(geo.line.height.max(1));
    if rows.len() > room {
        let rest = rows.split_off(room - 1).join(" ");
        rows.push(ellipsize(&rest, cells));
    }
    for (i, row) in rows.iter().enumerate() {
        let lead = if i == 0 { "> " } else { "  " };
        let y = geo.line.y + u16::try_from(i).unwrap_or(u16::MAX);
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(lead, caret),
                Span::styled(ellipsize(row, cells), theme.muted()),
            ])),
            Rect::new(area.x, y, area.width, 1),
        );
    }
}

/// The placeholder of an empty, enabled prompt (the thread is named after
/// it: `ask the Apprentice · main…`).
pub const PLACEHOLDER: &str = "ask the Apprentice…";

/// The shown thread when it is a task: its number and escaped title.
fn shown_task(state: &AppState) -> Option<(u32, String)> {
    let snap = &state.apprentice_snapshot;
    let n = snap.shown_thread.task_number()?;
    let title = snap
        .threads
        .iter()
        .find(|t| t.id == snap.shown_thread)
        .map(|t| cards::safe(&t.title, 64))
        .unwrap_or_default();
    Some((n, title))
}

/// The shown thread's short name for the window's top edge (`main`,
/// `task #2`), while the built-in model answers prompts (UX 2).
fn edge_thread(state: &AppState) -> Option<String> {
    let snap = &state.apprentice_snapshot;
    if !snap.running || !super::prompt_enabled(snap) {
        return None;
    }
    Some(match shown_task(state) {
        Some((n, _)) => format!("task #{n}"),
        None => "main".to_owned(),
    })
}

/// The empty prompt's placeholder while an answer runs: `answering… · Esc
/// stops`, the live chord of the stop key (`Cancel` stops while an answer
/// runs, §3.3), or `answering…` alone when it has none.
fn answering_placeholder(state: &AppState) -> String {
    use crate::engine::apprentice::DriverState as D;
    let d = &state.apprentice_snapshot.driver;
    if matches!(d.state, D::Queued { .. }) {
        // §10: `waiting · task #2 is answering`.
        let who = d
            .slot_holder
            .as_ref()
            .and_then(|id| {
                state
                    .apprentice_snapshot
                    .threads
                    .iter()
                    .find(|t| t.id == *id)
            })
            .map(|t| match t.id.task_number() {
                Some(n) => format!("task #{n}"),
                None => "main".to_owned(),
            });
        return match who {
            Some(w) => format!("waiting · {w} is answering"),
            None => "waiting for the model…".to_owned(),
        };
    }
    match state
        .labeler()
        .primary_compact(&Action::Cancel, &state.chain())
    {
        Some(k) => format!("answering… · {k} stops"),
        None => "answering…".to_owned(),
    }
}

/// The prompt's length is shown from this many bytes on (the visible limit).
const SHOW_LENGTH_FROM: usize = super::prompt::MAX_PROMPT * 3 / 4;

/// The enabled prompt: `>` in `accent`, the text (soft-wrapped, the rows
/// around the caret), the caret as a reverse cell while it has focus, the
/// byte count near the cap.
fn prompt_field(state: &AppState, win: &Window, geo: &PromptGeometry, frame: &mut Frame) {
    let theme = &state.theme;
    let snap = &state.apprentice_snapshot;
    let focused = super::prompt_focused(snap, win);
    // Ctrl+A (E8): the selected text wears the selection tokens.
    let text_st = if win.prompt.all_selected() {
        theme.on_selection(Style::default().fg(theme.selection_fg))
    } else {
        Style::default().fg(theme.text)
    };
    let caret_st = Style::default()
        .fg(theme.text)
        .add_modifier(Modifier::REVERSED);
    frame.render_widget(
        Paragraph::new(Span::styled(">", Style::default().fg(theme.accent))),
        Rect::new(geo.line.x, geo.line.y, 1, 1),
    );
    let field = geo.field;
    if win.prompt.text().is_empty() {
        let mut spans = Vec::new();
        let ph = Style::default().fg(theme.text_disabled);
        // While an answer runs the placeholder says how to stop it (§6).
        // The prompt names the thread it goes to (UX 2), also when the
        // switcher is hidden: `ask the Apprentice · main…`, `ask task #2 ·
        // cart API…`.
        let placeholder = if super::answering(snap) {
            match shown_task(state) {
                Some((n, _)) => format!("task #{n} · {}", answering_placeholder(state)),
                None => answering_placeholder(state),
            }
        } else {
            match shown_task(state) {
                Some((n, title)) => format!("ask task #{n} · {title}…"),
                None => format!("{} · main…", PLACEHOLDER.trim_end_matches('…')),
            }
        };
        let placeholder = ellipsize(&placeholder, field.width.saturating_sub(1).max(1));
        if focused {
            // The caret sits on the placeholder's first cell.
            let mut chars = placeholder.chars();
            let first = chars.next().map(String::from).unwrap_or_default();
            spans.push(Span::styled(first, ph.add_modifier(Modifier::REVERSED)));
            spans.push(Span::styled(chars.collect::<String>(), ph));
        } else {
            spans.push(Span::styled(placeholder, ph));
        }
        frame.render_widget(
            Paragraph::new(Line::from(spans)),
            Rect::new(field.x, field.y, field.width, 1),
        );
        return;
    }
    let rows = win.prompt.rows(field.width);
    let (caret_row, caret_col) = win.prompt.caret(&rows);
    let first = prompt_first_row(caret_row, field.height);
    if first > 0 {
        // The start is scrolled off: a leading `…` in the gap after `>`
        // says so (the caret row stays in view; §6).
        frame.render_widget(
            Paragraph::new(Span::styled("…", theme.muted())),
            Rect::new(geo.line.x + 1, geo.line.y, 1, 1),
        );
    }
    for (i, row) in rows
        .iter()
        .enumerate()
        .skip(first)
        .take(usize::from(field.height))
    {
        let y = field.y + u16::try_from(i - first).unwrap_or(0);
        let mut spans = vec![Span::styled(row.shown.clone(), text_st)];
        if focused && i == caret_row {
            // Split the row at the caret: the cell under it is reversed.
            let mut before = String::new();
            let mut under = String::new();
            let mut after = String::new();
            let mut col = 0u16;
            for c in row.shown.chars() {
                let w = width(c.encode_utf8(&mut [0; 4]));
                if col < caret_col {
                    before.push(c);
                } else if under.is_empty() && col == caret_col {
                    under.push(c);
                } else {
                    after.push(c);
                }
                col += w;
            }
            if under.is_empty() {
                under.push(' ');
            }
            spans = vec![
                Span::styled(before, text_st),
                Span::styled(under, caret_st),
                Span::styled(after, text_st),
            ];
        }
        frame.render_widget(
            Paragraph::new(Line::from(spans)),
            Rect::new(field.x, y, field.width, 1),
        );
    }
    // The limit, near it: `3200/4096 B`, `warn` at the cap.
    let len = win.prompt.len();
    if len >= SHOW_LENGTH_FROM {
        let at_cap = win.prompt.truncated() || len >= super::prompt::MAX_PROMPT;
        let label = format!(" {len}/{} B", super::prompt::MAX_PROMPT);
        let st = if at_cap {
            Style::default().fg(theme.warn).add_modifier(Modifier::BOLD)
        } else {
            theme.muted()
        };
        let w = width(&label).min(field.width);
        let y = field.y + field.height.saturating_sub(1);
        frame.render_widget(
            Paragraph::new(Span::styled(label, st.bg(theme.surface))),
            Rect::new(field.x + field.width - w, y, w, 1),
        );
    }
}

/// The spinner row above the prompt while an answer runs: `⠋ thinking…`
/// (or `waiting for you` while a send of it is held), then `[ Stop ]`.
fn spinner_row(state: &AppState, area: Rect, frame: &mut Frame, hits: &mut HitMap) {
    let theme = &state.theme;
    let snap = &state.apprentice_snapshot;
    let frame_ch = crate::render_view::SPINNER
        .get(state.apprentice.spin % crate::render_view::SPINNER.len())
        .copied()
        .unwrap_or('⠋');
    let waiting = cards::current_exchange(snap).is_some_and(|ex| {
        ex.handoffs.iter().any(|id| {
            snap.handoffs
                .iter()
                .any(|h| h.id == *id && h.state == hexe_core::apprentice::HandoffState::Pending)
        })
    });
    let label = if waiting {
        "waiting for you"
    } else {
        "thinking…"
    };
    let stop = "[ Stop ]";
    let mut spans = vec![
        Span::styled(frame_ch.to_string(), Style::default().fg(theme.accent)),
        Span::styled(format!(" {label}"), theme.muted()),
    ];
    let used = 2 + width(label);
    let stop_x = area.x + used + BUTTON_GAP;
    if stop_x + width(stop) <= area.x + area.width {
        spans.push(Span::raw(" ".repeat(usize::from(BUTTON_GAP))));
        spans.push(Span::styled(stop, theme.button(false, false)));
        hits.push(
            Rect::new(stop_x, area.y, width(stop), 1),
            HitTarget::Button(Box::new(Action::Apprentice(ApprenticeCmd::Stop))),
        );
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

// ---------------------------------------------------------------------------
// The exchange: lines, give-way, scrolling
// ---------------------------------------------------------------------------

/// One drawn row of the exchange area.
#[derive(Debug, Clone)]
struct VLine {
    /// Cells before the text.
    indent: u16,
    /// The text runs (cut to fit with `…`).
    segs: Vec<(String, Style)>,
    /// A run right-aligned at the end (a card's state word).
    right: Option<(String, Style)>,
    /// What a click on the row does.
    hit: LineHit,
    /// The card this row belongs to, if any.
    card: Option<u64>,
}

impl VLine {
    fn text(indent: u16, segs: Vec<(String, Style)>) -> Self {
        Self {
            indent,
            segs,
            right: None,
            hit: LineHit::None,
            card: None,
        }
    }

    /// A blank spacer row (the first thing to give way).
    fn spacer() -> Self {
        Self::text(0, Vec::new())
    }
}

/// What a row of the exchange does under the pointer.
#[derive(Debug, Clone)]
enum LineHit {
    None,
    /// The whole row runs this action on press.
    Row(Action),
    /// Buttons: `(label, style, target)` laid out 3 cells apart.
    Buttons(Vec<(String, Style, HitTarget)>),
}

/// How much the cards give way (§3.1: blank spacer rows first, then the
/// share row, then the sample/becomes rows collapse, then the steps).
#[derive(Debug, Clone, Copy)]
struct Cfg {
    spacers: bool,
    share: bool,
    sample_full: bool,
    steps_full: bool,
    /// The state copy shrinks to its headline (and `[ Start ]`).
    brief: bool,
}

#[allow(clippy::too_many_arguments)] // one call site; the parts are the layout
fn fit(
    state: &AppState,
    cards: &[Card],
    focus: Option<u64>,
    more: usize,
    win: &Window,
    sheet: bool,
    w: u16,
    h: u16,
) -> Vec<VLine> {
    // The sheet starts compact (mock B): no spacer rows, one row of steps,
    // one of sample.
    let full = !sheet;
    let tries = [
        Cfg {
            spacers: full,
            share: true,
            sample_full: full,
            steps_full: full,
            brief: false,
        },
        Cfg {
            spacers: false,
            share: true,
            sample_full: full,
            steps_full: full,
            brief: false,
        },
        Cfg {
            spacers: false,
            share: false,
            sample_full: full,
            steps_full: full,
            brief: false,
        },
        Cfg {
            spacers: false,
            share: false,
            sample_full: false,
            steps_full: full,
            brief: false,
        },
        Cfg {
            spacers: false,
            share: false,
            sample_full: false,
            steps_full: false,
            brief: false,
        },
        Cfg {
            spacers: false,
            share: false,
            sample_full: false,
            steps_full: false,
            brief: true,
        },
    ];
    let mut last = Vec::new();
    for cfg in tries {
        // The model's prose is scrolled, never a reason for the cards to
        // give way (it can be long; the cards are what the user acts on).
        let (lines, elastic) = exchange(state, cards, focus, more, win, cfg, w);
        last = lines;
        if last.len().saturating_sub(elastic) <= usize::from(h) {
            break;
        }
    }
    last
}

/// The furthest the exchange area scrolls on a screen of `area` (the
/// window's scroll keys start from it while the view follows the bottom).
pub fn scroll_max(state: &AppState, win: &Window, area: Rect) -> u16 {
    let Some(place) = placement(area) else {
        return 0;
    };
    let Some(geo) = prompt_geometry(area) else {
        return 0;
    };
    let text = text_rect(place);
    let snapshot = &state.apprentice_snapshot;
    let (cards, more) = cards::shown(snapshot, &state.apprentice);
    let on_prompt = super::prompt_focused(snapshot, win);
    let focus = focused(&cards, win.focus).filter(|_| !on_prompt);
    let bottom = geo
        .line
        .y
        .saturating_sub(u16::from(super::answering(snapshot)));
    let h = bottom.saturating_sub(text.y + 1);
    let sheet = matches!(place, Placement::Sheet(_));
    let (lines, _) = exchange_lines(state, &cards, focus, more, win, sheet, text.width, h);
    // A focused card taller than the area ends with the `↑ N above` cue on
    // the area's first row (UA1), so its last row is one step further down.
    let card_rows = focus.map_or(0, |f| lines.iter().filter(|l| l.card == Some(f)).count());
    let shown = if card_rows > usize::from(h) && h >= CUE_MIN_ROWS {
        h - 1
    } else {
        h
    };
    u16::try_from(lines.len().saturating_sub(usize::from(shown))).unwrap_or(u16::MAX)
}

/// The exchange's rows at `w` cells and the width they were laid out in:
/// one cell less on the sheet while they overflow its `h` rows (A3, the
/// bar's cell; narrower rows are never fewer).
#[allow(clippy::too_many_arguments)] // the inputs of `fit`
fn exchange_lines(
    state: &AppState,
    cards: &[Card],
    focus: Option<u64>,
    more: usize,
    win: &Window,
    sheet: bool,
    w: u16,
    h: u16,
) -> (Vec<VLine>, u16) {
    let lines = fit(state, cards, focus, more, win, sheet, w, h);
    if sheet && lines.len() > usize::from(h) && w > 12 {
        let narrow = fit(state, cards, focus, more, win, sheet, w - 1, h);
        return (narrow, w - 1);
    }
    (lines, w)
}

/// The first row of the focused card, if it is shown.
fn card_head(lines: &[VLine], focus: Option<u64>) -> Option<usize> {
    focus?;
    lines
        .iter()
        .position(|l| l.card.is_some() && l.card == focus)
}

/// Exchange areas this tall or taller name rows cut off above or below.
const CUE_MIN_ROWS: u16 = 4;

/// The view of `lines` in an area of `h` rows: the first line shown, the
/// rows it gets, and whether the area's first row is an `↑ N above` cue
/// and its last a `↓ N more` cue (UA1, APPRENTICE-01, CONV-14). The view
/// is refitted to the rows the cues leave, so the focused card's head
/// and buttons are never under one.
fn cued_view(
    lines: &[VLine],
    focus: Option<u64>,
    scroll: u16,
    h: u16,
    follow: bool,
) -> (usize, u16, bool, bool) {
    let (mut up, mut down) = (false, false);
    let mut visible = scrolled(lines, focus, scroll, h, follow);
    if h < CUE_MIN_ROWS {
        return (visible, h, false, false);
    }
    // The top cue is for the focused card cut at its head (a tall waiting
    // request scrolled to its buttons); lines merely scrolled above a card
    // that shows whole cost no row.
    let head = card_head(lines, focus);
    // A cue, once needed, stays (fewer rows never bring the ends into
    // view), so this settles in at most three passes.
    for _ in 0..3 {
        let rows = h - u16::from(up) - u16::from(down);
        visible = scrolled(lines, focus, scroll, rows, follow);
        let need_up = head.is_some_and(|first| first < visible);
        let need_down = lines.len() > visible + usize::from(rows);
        if (need_up || up, need_down || down) == (up, down) {
            break;
        }
        up |= need_up;
        down |= need_down;
    }
    let rows = h - u16::from(up) - u16::from(down);
    let visible = scrolled(lines, focus, scroll, rows, follow);
    (visible, rows, up, down)
}

/// The first row shown: the requested scroll, moved so the focused card's
/// rows stay in view.
fn scrolled(lines: &[VLine], focus: Option<u64>, scroll: u16, h: u16, follow: bool) -> usize {
    let h = usize::from(h);
    let max = lines.len().saturating_sub(h);
    // The prompt has focus and the user is at the bottom: follow it, so a
    // streaming answer stays in view (§3.1, AP6).
    if follow {
        return max;
    }
    let mut top = usize::from(scroll).min(max);
    let rows: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.card.is_some() && l.card == focus)
        .map(|(i, _)| i)
        .collect();
    if let (Some(first), Some(last)) = (rows.first(), rows.last()) {
        // The view keeps the focused card in it: a card that fits is shown
        // whole; a taller one (a waiting request at 80×24, UA1
        // APPRENTICE-01) starts at its first row and scrolls down to its
        // last, never past either.
        let end = (last + 1).saturating_sub(h);
        top = top.clamp(end.min(*first), end.max(*first));
    }
    top.min(max)
}

/// Every row of the exchange area for `cfg`.
/// Every row of the exchange area for `cfg`, and how many of them are the
/// model's prose (scrolled, never a reason for the cards to give way).
fn exchange(
    state: &AppState,
    cards: &[Card],
    focus: Option<u64>,
    more: usize,
    win: &Window,
    cfg: Cfg,
    w: u16,
) -> (Vec<VLine>, usize) {
    let theme = &state.theme;
    let snap = &state.apprentice_snapshot;
    let extras: &Extras = &state.apprentice;
    let (mut out, elastic) = match cards::current_exchange(snap).filter(|_| snap.running) {
        Some(ex) => driver_exchange(state, ex, cards, focus, more, win, cfg, w),
        None => (mcp_exchange(state, cards, focus, more, win, cfg, w), 0),
    };
    // A remote model endpoint says where prompts go, first (§3.3); the
    // built-in model's own copy says it already when nothing was asked.
    let intro = cards.is_empty() && driver_intro(snap);
    if let Some(label) = remote_body(state).filter(|_| !intro) {
        let at = usize::from(cfg.spacers).min(out.len());
        let rows: Vec<VLine> = word_wrap(&label, w)
            .into_iter()
            .map(|r| VLine::text(0, vec![(r, Style::default().fg(theme.warn))]))
            .collect();
        out.splice(at..at, rows);
    }
    if let Some(line) = extras.not_sent.as_ref().filter(|_| snap.running) {
        for r in word_wrap(line, w) {
            out.push(VLine::text(0, vec![(r, theme.muted())]));
        }
    }
    if let Some(strip) = thread_strip(state, w) {
        out.insert(0, strip);
    }
    (out, elastic)
}

/// The first body row for a remote model endpoint (§3.3).
fn remote_body(state: &AppState) -> Option<String> {
    use crate::engine::apprentice::DriverState as D;
    let d = &state.apprentice_snapshot.driver;
    if !state.apprentice_snapshot.running
        || !d.remote
        || matches!(d.state, D::Unconfigured | D::Refused(_))
    {
        return None;
    }
    let ep = cards::safe(d.endpoint_label.as_deref().unwrap_or("?"), 256);
    let how = if d.plaintext { " unencrypted" } else { "" };
    if d.memory_uploaded {
        return Some(format!(
            "Prompts, project memory and tool results go to {ep}{how} (allowed by config)."
        ));
    }
    Some(format!(
        "Prompts and tool results go to {ep}{how} (allowed by config)."
    ))
}

/// The thread switcher (AP6 §16.7): `main · #1 cart ↻ · #2 jwt •`, one
/// button per thread (a click shows it), the shown one in `accent`; only
/// when a task exists. Markers: [`ThreadSummary::marker`]. Titles are
/// escaped by the engine. Too many for the row: whole labels only, the
/// shown one always among them, the rest folded to `+N` buttons that show
/// the nearest folded thread (UX 3).
///
/// [`ThreadSummary::marker`]: crate::engine::apprentice::ThreadSummary::marker
fn thread_strip(state: &AppState, w: u16) -> Option<VLine> {
    let snap = &state.apprentice_snapshot;
    if snap.threads.len() < 2 {
        return None;
    }
    let theme = &state.theme;
    let mut labels = Vec::new();
    let mut shown_at = 0;
    for (i, t) in snap.threads.iter().enumerate().take(usize::from(u8::MAX)) {
        let shown = t.id == snap.shown_thread;
        if shown {
            shown_at = i;
        }
        let style = if shown {
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        } else if t.closed {
            theme.muted()
        } else {
            Style::default().fg(theme.text)
        };
        labels.push((strip_label(t), style));
    }
    let widths: Vec<u16> = labels.iter().map(|(l, _)| width(l)).collect();
    let fold = fold_strip(&widths, shown_at, w, BUTTON_GAP);
    let at = |i: usize| {
        HitTarget::Button(Box::new(Action::Apprentice(ApprenticeCmd::ShowThreadAt(
            u8::try_from(i).unwrap_or(u8::MAX),
        ))))
    };
    let mut buttons = Vec::new();
    if fold.start > 0 && fold.marks {
        buttons.push((
            format!("+{}", fold.start),
            theme.muted(),
            at(fold.start - 1),
        ));
    }
    for (i, (label, style)) in labels
        .into_iter()
        .enumerate()
        .take(fold.end)
        .skip(fold.start)
    {
        buttons.push((label, style, at(i)));
    }
    let after = widths.len() - fold.end;
    if after > 0 && fold.marks {
        buttons.push((format!("+{after}"), theme.muted(), at(fold.end)));
    }
    let mut l = VLine::text(0, Vec::new());
    l.hit = LineHit::Buttons(buttons);
    Some(l)
}

/// One switcher label: `#2 jwt audit ✗•` (escaped, the title cut to 24
/// cells before the marker, so the marker is never cut off).
pub fn strip_label(t: &crate::engine::apprentice::ThreadSummary) -> String {
    let mut label = ellipsize(&cards::safe(&t.label(), 64), 24);
    if let Some(m) = t.marker() {
        label.push(' ');
        label.push_str(m);
    }
    label
}

/// Which labels of a thread switcher fit in `room` cells (UX 3): the run
/// `start..end` of whole labels holding `shown`, grown towards `main` first,
/// with room kept for a `+N` before (`start > 0`) and after (`end < n`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StripFold {
    /// The first label shown.
    pub start: usize,
    /// One past the last label shown.
    pub end: usize,
    /// The `+N` marks fit too (in too little room only the shown label is
    /// drawn, never a mark in its place).
    pub marks: bool,
}

/// Folds `widths` (one per label, `gap` cells apart) into `room` cells
/// around `shown`. The shown label is always kept, even alone in too
/// little room.
pub fn fold_strip(widths: &[u16], shown: usize, room: u16, gap: u16) -> StripFold {
    let n = widths.len();
    if n == 0 {
        return StripFold {
            start: 0,
            end: 0,
            marks: false,
        };
    }
    let shown = shown.min(n - 1);
    let digits = |k: usize| u32::try_from(k.to_string().len()).unwrap_or(u32::MAX);
    let used = |s: usize, e: usize| -> u32 {
        let mut total: u32 = widths
            .get(s..e)
            .unwrap_or_default()
            .iter()
            .map(|w| u32::from(*w))
            .sum();
        total += u32::from(gap) * u32::try_from(e - s - 1).unwrap_or(0);
        if s > 0 {
            total += 1 + digits(s) + u32::from(gap);
        }
        if e < n {
            total += u32::from(gap) + 1 + digits(n - e);
        }
        total
    };
    let fits = |s: usize, e: usize| used(s, e) <= u32::from(room);
    let (mut start, mut end) = (shown, shown + 1);
    loop {
        let mut grew = false;
        if start > 0 && fits(start - 1, end) {
            start -= 1;
            grew = true;
        }
        if end < n && fits(start, end + 1) {
            end += 1;
            grew = true;
        }
        if !grew {
            break;
        }
    }
    StripFold {
        start,
        end,
        marks: fits(start, end),
    }
}

/// Tool lines a window shows before `+N earlier`.
const EXCHANGE_TOOL_LINES: usize = 3;
/// The tail of the model's prose the window shows (the rest: `z open`).
const PROSE_SHOWN: usize = 4 * 1024;
/// Rows of prose the window shows at most (the last ones).
const PROSE_ROWS: usize = 24;

/// The built-in model's exchange (AP6, §3.1): `> prompt`, its tool lines as
/// they happen, the model's prose (muted, escaped, bounded, no markup and no
/// button), how it ended, then the cards built from its typed handoffs.
#[allow(clippy::too_many_arguments)] // one call site; the parts are the layout
fn driver_exchange(
    state: &AppState,
    ex: &crate::engine::apprentice::ExchangeView,
    cards: &[Card],
    focus: Option<u64>,
    more: usize,
    win: &Window,
    cfg: Cfg,
    w: u16,
) -> (Vec<VLine>, usize) {
    use crate::engine::apprentice::{ExchangeEnding, ToolState};
    let theme = &state.theme;
    let snap = &state.apprentice_snapshot;
    let muted = theme.muted();
    let mut out = Vec::new();
    if cfg.spacers {
        out.push(VLine::spacer());
    }
    // A task's result in main (AP6 §16.3; QA-2014: after a restart a task
    // closed on load leaves one as main's latest): HEXE's line, then the
    // task's answer as muted prose (data). It has no prompt of its own and
    // no handoff to miss, so neither `> ` nor `no handoff` is drawn.
    if let Some(label) = ex.from_task.as_deref() {
        for r in word_wrap(&cards::safe(label, 256), w) {
            out.push(VLine::text(0, vec![(r, muted)]));
        }
        let prose_rows = prose_lines(&ex.prose, Some("task"), w, muted);
        let elastic = prose_rows.len();
        out.extend(prose_rows);
        for (i, card) in cards.iter().enumerate() {
            if i > 0 && cfg.spacers {
                out.push(VLine::spacer());
            }
            let focused = focus == Some(card.id);
            let requested = if focused { win.button } else { None };
            card_lines(theme, card, focused, requested, cfg, w, &mut out);
        }
        return (out, elastic);
    }
    // `> prompt`: the accent `>`, the text wrapped with a hanging indent of
    // 2; one row with `…` when space runs short.
    let prompt = crate::ui::escape::escaped_text(&ex.prompt.replace('\n', " "));
    let rows = if cfg.steps_full {
        word_wrap(&prompt, w.saturating_sub(2).max(1))
    } else {
        vec![ellipsize(&prompt, w.saturating_sub(2))]
    };
    for (i, r) in rows.into_iter().enumerate() {
        let lead = if i == 0 { "> " } else { "  " };
        out.push(VLine::text(
            0,
            vec![
                (lead.to_owned(), Style::default().fg(theme.accent)),
                (r, Style::default().fg(theme.text)),
            ],
        ));
    }
    if cfg.spacers {
        out.push(VLine::spacer());
    }

    // Tool lines, HEXE's words from the typed results (never `ok` before it
    // happened: a held call reads what its handoff did).
    let held: Vec<&hexe_core::apprentice::Handoff> = ex
        .handoffs
        .iter()
        .filter_map(|id| snap.handoffs.iter().find(|h| h.id == *id))
        .map(|h| &**h)
        .filter(|h| {
            matches!(
                h.kind(),
                hexe_core::apprentice::HandoffKind::Send
                    | hexe_core::apprentice::HandoffKind::Check
            )
        })
        .collect();
    let mut nth_held = 0usize;
    let mut lines = Vec::new();
    for t in ex.tools.iter() {
        let is_held = HELD_TOOLS.contains(&t.name.as_str());
        let handoff = if is_held {
            let h = held.get(nth_held).copied();
            nth_held += 1;
            h
        } else {
            None
        };
        let (word, style) = match (t.state, handoff.map(|h| h.state)) {
            (_, Some(hexe_core::apprentice::HandoffState::Pending)) => {
                ("waiting for you", Style::default().fg(theme.warn))
            }
            (ToolState::Refused, _) => ("refused", Style::default().fg(theme.danger)),
            (ToolState::Running, _) => ("running", muted),
            (ToolState::Ok, Some(s)) => held_word(theme, s),
            (ToolState::Ok, None) => ("ok", Style::default().fg(theme.ok)),
        };
        let mut segs = vec![
            (cards::safe(&t.name, 64), muted),
            (" · ".to_owned(), muted),
            (word.to_owned(), style),
        ];
        if t.capped {
            segs.push((" · result capped".to_owned(), muted));
        }
        lines.push(VLine::text(0, segs));
    }
    let earlier = lines.len().saturating_sub(EXCHANGE_TOOL_LINES);
    if earlier > 0 {
        out.push(VLine::text(0, vec![(format!("+{earlier} earlier"), muted)]));
    }
    out.extend(lines.into_iter().skip(earlier));

    // The model's prose: data, not chrome. Muted, escaped (no terminal
    // sequence, no bidi trick), never parsed for markup or buttons, the last
    // PROSE_SHOWN bytes in at most PROSE_ROWS rows.
    let prose_rows = prose_lines(&ex.prose, snap.driver.model.as_deref(), w, muted);
    let elastic = prose_rows.len();
    out.extend(prose_rows);

    // How it ended (§6): one line of HEXE's, whole.
    let ending = match &ex.ending {
        Some(ExchangeEnding::Stopped(line)) => Some(line.clone()),
        Some(ExchangeEnding::Halted(t)) => Some(format!("Halted at {}", super::clock(*t))),
        _ => None,
    };
    if let Some(line) = ending {
        for r in word_wrap(&cards::safe(&line, 1024), w) {
            out.push(VLine::text(0, vec![(r, muted)]));
        }
    }

    for (i, card) in cards.iter().enumerate() {
        if i > 0 && cfg.spacers {
            out.push(VLine::spacer());
        }
        let focused = focus == Some(card.id);
        let requested = if focused { win.button } else { None };
        card_lines(theme, card, focused, requested, cfg, w, &mut out);
        if i == 0 && more > 0 && card.pending {
            let mut l = VLine::text(
                INDENT,
                vec![(format!("+{more} more need you · z open"), muted)],
            );
            l.hit = LineHit::Row(Action::Apprentice(ApprenticeCmd::Zoom));
            out.push(l);
        }
    }
    let finished = matches!(
        ex.ending,
        Some(ExchangeEnding::Done | ExchangeEnding::Stopped(_))
    );
    if finished && ex.handoffs.is_empty() {
        out.push(VLine::text(0, vec![(no_handoff_line(ex), muted)]));
    }
    (out, elastic)
}

/// The closing line of a finished exchange that left no handoff
/// (QA-2353): true to what its tool calls did. A `send_request` that
/// returned ok without a card was a safe-method send the confirm policy
/// lets through (GET/HEAD/OPTIONS/TRACE): it went out, so the line counts
/// it instead of claiming nothing was sent. (A held send, a dropped one and
/// every check leave a card, so they never reach this line.)
pub(crate) fn no_handoff_line(ex: &crate::engine::apprentice::ExchangeView) -> String {
    let sent = ex
        .tools
        .iter()
        .filter(|t| t.name == "send_request" && t.state == crate::engine::apprentice::ToolState::Ok)
        .count();
    match sent {
        0 => "no handoff · nothing was imported, applied or sent".to_owned(),
        1 => "no handoff · 1 request sent · nothing imported or applied".to_owned(),
        n => format!("no handoff · {n} requests sent · nothing imported or applied"),
    }
}

/// What a held call's handoff did, for its tool line.
fn held_word(theme: &Theme, state: hexe_core::apprentice::HandoffState) -> (&'static str, Style) {
    use hexe_core::apprentice::HandoffState as S;
    match state {
        S::Sent => ("sent", Style::default().fg(theme.ok)),
        S::Ran => ("ran", Style::default().fg(theme.ok)),
        S::Approved => ("approved", theme.muted()),
        S::Denied(_) => ("denied", theme.muted()),
        S::Expired => ("expired", theme.muted()),
        _ => ("ok", Style::default().fg(theme.ok)),
    }
}

/// Most cells of the model or client name in a prose label.
const SAYS_NAME: u16 = 40;

/// The label above prose (AP3 review): HEXE's fixed words first, then the
/// name the model endpoint or the MCP client gave (escaped, at most
/// [`SAYS_NAME`] cells, cut to `w`), so a hostile name can never pose as
/// HEXE's own wording: `model says · qwen` for the built-in driver,
/// `client says · <name>` for an MCP client's text, `model says` (`client
/// says`) without a name.
pub fn says_label(name: Option<&str>, client: bool, w: u16) -> String {
    let fixed = if client { "client says" } else { "model says" };
    let name = name
        .map(|m| cards::safe(m, 128).replace(['\r', '\n'], " "))
        .filter(|m| !m.trim().is_empty());
    match name {
        Some(m) => {
            let room = w.saturating_sub(width(fixed) + 3).clamp(1, SAYS_NAME);
            format!("{fixed} · {}", ellipsize(&m, room))
        }
        None => fixed.to_owned(),
    }
}

/// Cells the model's prose is indented by, under its `<model> says` label:
/// HEXE's own lines (tool lines, endings, `no handoff …`) start at column 0,
/// so no prose row can pass for one of them (item 1 of the AP6 review).
const PROSE_INDENT: u16 = 2;

/// The model's prose as rows: a muted [`says_label`] (`model says ·
/// <model>`, `model says` without one), then the tail of
/// [`PROSE_SHOWN`] bytes, each line escaped and word-wrapped, indented by
/// [`PROSE_INDENT`], at most [`PROSE_ROWS`] (the last ones), with a muted
/// row saying what was left out. The cue is the label and the indent, not
/// a colour, so it survives `none`.
fn prose_lines(prose: &str, model: Option<&str>, w: u16, muted: Style) -> Vec<VLine> {
    if prose.trim().is_empty() {
        return Vec::new();
    }
    let mut start = prose.len().saturating_sub(PROSE_SHOWN);
    while !prose.is_char_boundary(start) {
        start += 1;
    }
    let tail = prose.get(start..).unwrap_or_default();
    let inner = w.saturating_sub(PROSE_INDENT).max(1);
    let mut rows: Vec<String> = Vec::new();
    for line in tail.trim_matches('\n').split('\n') {
        let line = crate::ui::escape::escaped_text(line);
        if line.is_empty() {
            rows.push(String::new());
        } else {
            rows.extend(word_wrap(&line, inner));
        }
    }
    let cut = start > 0 || rows.len() > PROSE_ROWS;
    let skip = rows.len().saturating_sub(PROSE_ROWS);
    let mut out = vec![VLine::text(0, vec![(says_label(model, false, w), muted)])];
    if cut {
        out.push(VLine::text(
            0,
            vec![("… earlier text not shown · z open".to_owned(), muted)],
        ));
    }
    out.extend(
        rows.into_iter()
            .skip(skip)
            .map(|r| VLine::text(PROSE_INDENT, vec![(r, muted)])),
    );
    out
}

/// The exchange of an MCP client (no prompt HEXE saw): tool lines, cards,
/// or the state copy.
fn mcp_exchange(
    state: &AppState,
    cards: &[Card],
    focus: Option<u64>,
    more: usize,
    win: &Window,
    cfg: Cfg,
    w: u16,
) -> Vec<VLine> {
    let theme = &state.theme;
    let snap = &state.apprentice_snapshot;
    let extras: &Extras = &state.apprentice;
    let mut out = Vec::new();
    let head = |t: &str| {
        (
            t.to_owned(),
            Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        )
    };
    let muted = |t: &str| (t.to_owned(), theme.muted());
    let push_wrapped = |out: &mut Vec<VLine>, seg: (String, Style)| {
        for row in word_wrap(&seg.0, w) {
            out.push(VLine::text(0, vec![(row, seg.1)]));
        }
    };
    if cfg.spacers {
        out.push(VLine::spacer());
    }

    // Unavailable: HEXE's reason and Retry, before anything else.
    if let Some(why) = extras.unavailable.as_ref().filter(|_| !snap.running) {
        push_wrapped(&mut out, head("Apprentice unavailable."));
        push_wrapped(
            &mut out,
            muted(&format!("{}. See the log.", cards::safe(why, 512))),
        );
        out.push(start_row(state, "Retry", ""));
        return out;
    }

    if !cards.is_empty() && snap.running {
        out.extend(tool_lines(state));
    }
    for (i, card) in cards.iter().enumerate() {
        if i > 0 && cfg.spacers {
            out.push(VLine::spacer());
        }
        let focused = focus == Some(card.id);
        let requested = if focused { win.button } else { None };
        card_lines(theme, card, focused, requested, cfg, w, &mut out);
        if i == 0 && more > 0 && card.pending {
            let mut l = VLine::text(
                INDENT,
                vec![(format!("+{more} more need you · z open"), theme.muted())],
            );
            l.hit = LineHit::Row(Action::Apprentice(ApprenticeCmd::Zoom));
            out.push(l);
        }
    }

    if !snap.running {
        if !cards.is_empty() && cfg.spacers {
            out.push(VLine::spacer());
        }
        if let Some(h) = &extras.halted {
            let denied = match h.denied {
                0 => String::new(),
                1 => " · 1 pending send denied".to_owned(),
                n => format!(" · {n} pending sends denied"),
            };
            push_wrapped(&mut out, muted(&format!("Halted at {}{denied}.", h.at)));
        }
        if cards.is_empty() && cfg.brief {
            push_wrapped(&mut out, head("Apprentice is off."));
            out.push(start_row(state, "Start", "  starts it at Tier 1"));
        } else if cards.is_empty() {
            push_wrapped(&mut out, head("Apprentice is off."));
            push_wrapped(
                &mut out,
                muted("It lets an MCP client, or a local model, read this project and hand work back to you."),
            );
            push_wrapped(
                &mut out,
                muted("Read-only and local by default. Nothing is sent to any target."),
            );
            out.push(start_row(
                state,
                "Start",
                &format!("  starts it at Tier 1 · {}", start_route(state).text()),
            ));
            push_wrapped(
                &mut out,
                muted("Tier 2 (scope-caged send) is started from the palette only."),
            );
            // AT9: the autonomous run lives in its own panel; say where.
            push_wrapped(
                &mut out,
                muted("Tier 3 (autonomous run): palette › Tier 3 run panel."),
            );
        } else {
            out.push(start_row(
                state,
                "Start",
                "  Apprentice is off · starts it at Tier 1",
            ));
        }
        return out;
    }

    if cards.is_empty() {
        let tier = snap.tier;
        // AP6 review: with the built-in model configured and nothing asked
        // yet, the window speaks for the driver, not the MCP listener (§5).
        if driver_intro(snap) {
            out.extend(driver_intro_lines(state, cfg.brief, w));
            return out;
        }
        if snap.clients == 0 {
            let addr = snap
                .addr
                .map_or_else(|| "127.0.0.1".to_owned(), |a| a.to_string());
            push_wrapped(
                &mut out,
                head(&format!("Listening on {addr} · {}", tier.label())),
            );
            if cfg.brief {
                return out;
            }
            push_wrapped(
                &mut out,
                muted("Point an MCP client at that address. What it hands over shows up here."),
            );
            push_wrapped(
                &mut out,
                muted(if tier.allows_send() {
                    "Tier 2 sends only inside your scope and asks before any change."
                } else {
                    "Tier 1 never sends a packet to a target."
                }),
            );
        } else {
            let n = if snap.clients == 1 {
                "1 MCP client connected".to_owned()
            } else {
                format!("{} MCP clients connected", snap.clients)
            };
            push_wrapped(&mut out, head(&format!("{n} · waiting for its first call")));
        }
    }
    out
}

/// The body speaks for the built-in model (§5): the server runs, a model
/// is configured (ready, waiting for the remote consent, or refused) and
/// nothing has been asked or handed over yet.
fn driver_intro(snap: &crate::engine::apprentice::ApprenticeSnapshot) -> bool {
    use crate::engine::apprentice::DriverState as D;
    snap.running
        && cards::current_exchange(snap).is_none()
        && matches!(
            snap.driver.state,
            D::Ready | D::NeedsConsent | D::Refused(_)
        )
}

/// The built-in model's copy with no exchange yet (§5):
///
/// ```text
/// Ready · <model> on 127.0.0.1:11434
/// Ask about what is on screen. It reads this project through read-only tools.
/// Anything it hands over shows up here. Nothing is sent to a target.
/// ```
///
/// A remote endpoint adds `· remote` (`· unencrypted`) to the headline and
/// `Your questions and what it reads go to that server.`; Tier 2 says what
/// it sends; a connected MCP client is counted; a refusal reads `Not ready`
/// with HEXE's reason (and where to change it) under the headline. Every
/// value comes from the snapshot, escaped and bounded. `brief` (a short
/// sheet) drops the second line and the client count: the headline, the
/// reason or remote line and what is (not) sent stay.
fn driver_intro_lines(state: &AppState, brief: bool, w: u16) -> Vec<VLine> {
    use crate::engine::apprentice::DriverState as D;
    let theme = &state.theme;
    let snap = &state.apprentice_snapshot;
    let d = &snap.driver;
    let head = Style::default().fg(theme.text).add_modifier(Modifier::BOLD);
    let warn = Style::default().fg(theme.warn);
    let muted = theme.muted();
    let mut out = Vec::new();
    let push = |out: &mut Vec<VLine>, text: &str, style: Style| {
        for row in word_wrap(text, w.max(1)) {
            out.push(VLine::text(0, vec![(row, style)]));
        }
    };
    let refused = match &d.state {
        D::Refused(why) => Some(cards::safe(why, 512)),
        _ => None,
    };
    let mut headline = if refused.is_some() {
        "Not ready".to_owned()
    } else {
        "Ready".to_owned()
    };
    let model = d
        .model
        .as_deref()
        .map(|m| cards::safe(m, 128))
        .filter(|m| !m.trim().is_empty());
    let label = d
        .endpoint_label
        .as_deref()
        .map(|l| cards::safe(l, 256))
        .filter(|l| !l.trim().is_empty());
    match (model, label) {
        (Some(m), Some(l)) => headline.push_str(&format!(" · {m} on {l}")),
        (Some(m), None) => headline.push_str(&format!(" · {m}")),
        (None, Some(l)) => headline.push_str(&format!(" · {l}")),
        (None, None) => {}
    }
    if d.remote {
        headline.push_str(" · remote");
        if d.plaintext {
            headline.push_str(" · unencrypted");
        }
    }
    push(&mut out, &headline, head);
    if let Some(why) = &refused {
        push(&mut out, why, warn);
    } else if d.remote {
        push(
            &mut out,
            if d.memory_uploaded {
                "Your questions, what it reads and project memory (MEMORY.md, sent with every prompt) go to that server."
            } else {
                "Your questions and what it reads go to that server."
            },
            warn,
        );
    }
    // Memory (AP6 §14): said where the agent is introduced.
    if refused.is_none() && d.memory.enabled() && !brief {
        push(
            &mut out,
            if d.memory == hexe_core::apprentice::MemoryMode::Review {
                "It keeps project memory; each write waits for your review."
            } else {
                "It keeps project memory (MEMORY.md); review it in the lens memory view."
            },
            muted,
        );
    }
    let tier2 = snap.tier.allows_send();
    if !brief {
        push(
            &mut out,
            if tier2 {
                "Ask about what is on screen. It reads this project through its tools."
            } else {
                "Ask about what is on screen. It reads this project through read-only tools."
            },
            muted,
        );
    }
    push(
        &mut out,
        if tier2 {
            "Anything it hands over shows up here. Tier 2 sends only inside your scope; a state-changing send or a check waits for you."
        } else {
            "Anything it hands over shows up here. Nothing is sent to a target."
        },
        muted,
    );
    if brief {
        return out;
    }
    match snap.clients {
        0 => {}
        1 => push(&mut out, "1 MCP client connected", muted),
        n => push(&mut out, &format!("{n} MCP clients connected"), muted),
    }
    out
}

/// `[ Start ]` (or `[ Retry ]`) followed by `after` in muted text.
fn start_row(state: &AppState, label: &str, after: &str) -> VLine {
    let theme = &state.theme;
    let mut l = VLine::text(0, Vec::new());
    l.hit = LineHit::Buttons(vec![(
        format!("[ {label} ]"),
        theme.button(false, true),
        HitTarget::Button(Box::new(Action::Apprentice(ApprenticeCmd::Start))),
    )]);
    l.segs = vec![(after.to_owned(), theme.muted())];
    l
}

/// The tools whose calls can wait for the user: their line says what the
/// call did (`waiting for you`, `sent`, `denied`, …), never a bare `ok`.
const HELD_TOOLS: &[&str] = &["send_request", "run_check"];

/// The tool line one activity row stands for: `(tool, word, style)`, or
/// `None` when the row is not a tool call or another row says it better.
pub(crate) fn tool_word(
    theme: &Theme,
    snap: &crate::engine::apprentice::ApprenticeSnapshot,
    a: &crate::engine::apprentice::Activity,
) -> Option<(String, &'static str, Style)> {
    use crate::engine::apprentice::CallWord as W;
    use hexe_core::apprentice::HandoffState as S;
    let warn = Style::default().fg(theme.warn);
    let ok = Style::default().fg(theme.ok);
    let danger = Style::default().fg(theme.danger);
    if let Some(call) = a.call {
        // The handoff a held step belongs to, by its confirm id.
        let state = call.confirm.and_then(|c| {
            snap.handoffs
                .iter()
                .find(|h| h.confirm_id() == Some(c))
                .map(|h| h.state)
        });
        let (word, style) = match call.word {
            // Only while it still waits: the resolution row follows.
            W::Waiting if state == Some(S::Pending) => ("waiting for you", warn),
            W::Approved if state == Some(S::Approved) => ("approved", theme.muted()),
            W::Waiting | W::Approved => return None,
            W::Denied => ("denied", theme.muted()),
            W::Dropped => ("dropped", danger),
            W::Sent => ("sent", ok),
            W::Ran => ("ran", ok),
            W::Failed => ("failed", danger),
        };
        return Some((call.tool.to_owned(), word, style));
    }
    let kind = a.kind.as_str();
    if NOT_TOOLS.contains(&kind) {
        return None;
    }
    if HELD_TOOLS.contains(&kind) {
        // The MCP reply of a held tool says only that the call returned;
        // its typed steps above say what happened. A refused call (bad
        // arguments) has no step, so it shows here.
        return (a.is_error && a.detail == crate::engine::apprentice::TOOL_ERROR)
            .then(|| (cards::safe(kind, 64), "refused", danger));
    }
    Some(if a.is_error {
        (cards::safe(kind, 64), "refused", danger)
    } else {
        (cards::safe(kind, 64), "ok", ok)
    })
}

/// The last tool calls: `name · ok` / `name · refused`, and for a held
/// call what it did (`send_request · waiting for you` in `warn`).
fn tool_lines(state: &AppState) -> Vec<VLine> {
    let theme = &state.theme;
    let snap = &state.apprentice_snapshot;
    let calls: Vec<_> = snap
        .activity
        .iter()
        .filter_map(|a| tool_word(theme, snap, a))
        .collect();
    calls
        .iter()
        .skip(calls.len().saturating_sub(TOOL_LINES))
        .map(|(tool, word, style)| {
            VLine::text(
                0,
                vec![
                    (tool.clone(), theme.muted()),
                    (" · ".to_owned(), theme.muted()),
                    ((*word).to_owned(), *style),
                ],
            )
        })
        .collect()
}

/// The style of `tone` (a muted card mutes everything but the buttons).
fn tone(theme: &Theme, tone: Tone, muted: bool) -> Style {
    if muted {
        return theme.muted();
    }
    match tone {
        Tone::Text => Style::default().fg(theme.text),
        Tone::Bold => Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        Tone::Muted => theme.muted(),
        Tone::Ok => Style::default().fg(theme.ok),
        Tone::Warn => Style::default().fg(theme.warn),
        Tone::Danger => Style::default().fg(theme.danger),
        Tone::DangerBold => Style::default()
            .fg(theme.danger)
            .add_modifier(Modifier::BOLD),
        Tone::Str => theme.syntax.json_string,
        Tone::Method => theme.syntax.http_method,
        Tone::Struck => Style::default()
            .fg(theme.text_disabled)
            .add_modifier(Modifier::CROSSED_OUT),
    }
}

fn segs(theme: &Theme, s: &[Seg], muted: bool) -> Vec<(String, Style)> {
    s.iter()
        .map(|g| (g.text.clone(), tone(theme, g.tone, muted)))
        .collect()
}

/// The URL a request goes to in `max` cells: cut as [`ellipsize_middle`]
/// while its host and a path fit there; a longer host keeps its last labels
/// and port.
pub fn fit_url(url: &str, max: u16) -> String {
    let start = url.find("://").map_or(0, |i| i + 3);
    let host_end = url
        .get(start..)
        .and_then(|r| r.find(['/', '?', '#']))
        .map_or(url.len(), |i| start + i);
    let (place, rest) = url.split_at(host_end);
    let long = usize::from(width(place)) > usize::from(max.saturating_sub(1)) * 2 / 3;
    if long || !rest.starts_with('/') {
        return crate::ui::target_text::fit_target(url, max);
    }
    ellipsize_middle(url, max)
}

/// `s` cut in the middle to `max` cells, keeping the head (scheme and host)
/// and the tail (the end of the path).
pub fn ellipsize_middle(s: &str, max: u16) -> String {
    if width(s) <= max || max < 8 {
        return ellipsize(s, max);
    }
    let chars: Vec<char> = s.chars().collect();
    // Keep the scheme and host when they fit in half the room.
    let host_end = s
        .find("://")
        .map(|i| i + 3)
        .and_then(|start| s.get(start..).and_then(|r| r.find('/')).map(|j| start + j))
        .map_or(0, |b| s.get(..b).map_or(0, |p| p.chars().count()));
    let room = usize::from(max) - 1;
    let head = if host_end > 0 && host_end <= room * 2 / 3 {
        host_end
    } else {
        room / 2
    };
    let tail = room - head;
    let a: String = chars.iter().take(head).collect();
    let b: String = chars
        .iter()
        .skip(chars.len().saturating_sub(tail))
        .collect();
    let out = format!("{a}…{b}");
    if width(&out) <= max {
        out
    } else {
        ellipsize(s, max)
    }
}

fn card_lines(
    theme: &Theme,
    card: &Card,
    focused: bool,
    requested: Option<usize>,
    cfg: Cfg,
    w: u16,
    out: &mut Vec<VLine>,
) {
    let m = card.muted;
    // Header: `▸ Kind  title …  state`.
    let mut head = Vec::new();
    if focused {
        head.push(("▸ ".to_owned(), Style::default().fg(theme.accent)));
    }
    let kind_tone = if card.kind == hexe_core::apprentice::HandoffKind::Refusal {
        Tone::DangerBold
    } else {
        Tone::Bold
    };
    head.push((card.kind.label().to_owned(), tone(theme, kind_tone, m)));
    head.push(("  ".to_owned(), Style::default()));
    let right = (card.right.text.clone(), tone(theme, card.right.tone, m));
    let used = head.iter().map(|(t, _)| width(t)).sum::<u16>() + width(&right.0) + 1;
    let room = w.saturating_sub(used);
    let mut title = segs(theme, &card.title, m);
    if card.kind == hexe_core::apprentice::HandoffKind::Send {
        // METHOD url: the URL is cut in the middle (host and path tail kept).
        if let Some(url) = title.get_mut(2) {
            let method_w = card.title.first().map_or(0, |s| width(&s.text)) + 1;
            url.0 = fit_url(&url.0, room.saturating_sub(method_w));
        }
    } else if matches!(
        card.kind,
        hexe_core::apprentice::HandoffKind::Recipe | hexe_core::apprentice::HandoffKind::Cast
    ) {
        // `Recipe "name"` / `Cast "name"`: visible delimiters around the model's name, in
        // the string role, so nothing in it looks like a button (QA-1690).
        if let Some(first) = title.first_mut() {
            let inner = ellipsize(&first.0, cards::NAME_CELLS.saturating_sub(2));
            first.0 = format!("\"{inner}\"");
        }
    } else if card.kind == hexe_core::apprentice::HandoffKind::Refusal {
        if let Some(first) = title.first_mut() {
            first.0 = ellipsize(&first.0, cards::NAME_CELLS);
        }
    }
    head.extend(title);
    let mut header = VLine::text(0, head);
    header.right = Some(right);
    header.card = Some(card.id);
    header.hit = LineHit::Row(Action::Apprentice(ApprenticeCmd::FocusCard(card.id)));
    out.push(header);

    let row = |segs: Vec<(String, Style)>| {
        let mut l = VLine::text(INDENT, segs);
        l.card = Some(card.id);
        l
    };
    let muted_st = tone(theme, Tone::Muted, m);
    for r in &card.rows {
        match r {
            Row::Line(s) => out.push(row(segs(theme, s, m))),
            Row::Steps(steps) => {
                if cfg.steps_full {
                    for s in steps {
                        out.push(row(step_full(theme, s, m)));
                    }
                } else {
                    let mut line = Vec::new();
                    for (i, s) in steps.iter().enumerate() {
                        if i > 0 {
                            line.push(("   ".to_owned(), Style::default()));
                        }
                        line.push((format!("{} ", s.n), muted_st));
                        line.push((s.op.clone(), step_style(theme, s, m)));
                    }
                    out.push(row(line));
                }
            }
            Row::Sample { sample, result } => {
                let str_st = tone(theme, Tone::Str, m);
                let res = (result.text.clone(), tone(theme, result.tone, m));
                if cfg.sample_full {
                    out.push(row(vec![
                        ("sample   ".to_owned(), muted_st),
                        (sample.clone(), str_st),
                    ]));
                    out.push(row(vec![("becomes  ".to_owned(), muted_st), res]));
                } else {
                    out.push(row(vec![
                        ("sample  ".to_owned(), muted_st),
                        (sample.clone(), str_st),
                        ("  becomes  ".to_owned(), muted_st),
                        res,
                    ]));
                }
            }
            Row::Share { text, len } => {
                if cfg.share {
                    let shown: String = text.chars().take(cards::SHARE_SHOWN).collect();
                    let shown = if text.chars().count() > cards::SHARE_SHOWN {
                        format!("{shown}…")
                    } else {
                        shown
                    };
                    let disabled = Style::default().fg(theme.text_disabled);
                    let mut l = row(vec![(shown, disabled)]);
                    l.right = Some((format!("{len} chars"), disabled));
                    out.push(l);
                }
            }
            Row::Para(seg) => {
                let st = tone(theme, seg.tone, m);
                for r in word_wrap(&seg.text, w.saturating_sub(INDENT).max(1)) {
                    out.push(row(vec![(r, st)]));
                }
            }
            Row::Body(body) => {
                let rows = word_wrap(body, w.saturating_sub(INDENT).max(1));
                let cut = rows.len() > cards::NOTE_ROWS;
                let keep = if cut {
                    cards::NOTE_ROWS - 1
                } else {
                    rows.len()
                };
                for r in rows.iter().take(keep) {
                    out.push(row(vec![(r.clone(), muted_st)]));
                }
                if cut {
                    out.push(row(vec![("…  z open".to_owned(), muted_st)]));
                }
            }
        }
    }
    if !card.buttons.is_empty() {
        if cfg.spacers
            && matches!(
                card.kind,
                hexe_core::apprentice::HandoffKind::Recipe
                    | hexe_core::apprentice::HandoffKind::Cast
            )
        {
            let mut s = VLine::spacer();
            s.card = Some(card.id);
            out.push(s);
        }
        let filled = card.filled(requested);
        let buttons: Vec<(String, Style, HitTarget)> = card
            .buttons
            .iter()
            .enumerate()
            .map(|(i, b)| button(theme, card.id, b, filled == Some(i)))
            .collect();
        // QA-2462: a button row that cannot hold every button wraps onto the
        // next row, so the last one (Approve/Run) is never drawn cut off and
        // stays reachable by mouse.
        let room = w.saturating_sub(INDENT).max(1);
        let mut line: Vec<(String, Style, HitTarget)> = Vec::new();
        let mut used: u16 = 0;
        for b in buttons {
            let bw = width(&b.0);
            let gap = if line.is_empty() { 0 } else { BUTTON_GAP };
            if !line.is_empty() && used.saturating_add(gap).saturating_add(bw) > room {
                let mut l = row(Vec::new());
                l.hit = LineHit::Buttons(std::mem::take(&mut line));
                out.push(l);
                used = 0;
            }
            let gap = if line.is_empty() { 0 } else { BUTTON_GAP };
            used = used.saturating_add(gap).saturating_add(bw);
            line.push(b);
        }
        if !line.is_empty() {
            let mut l = row(Vec::new());
            l.hit = LineHit::Buttons(line);
            out.push(l);
        }
    }
    // Trailing rows (a disabled button's reason, a result) wrap: they are
    // HEXE's own sentences and must be read whole.
    for a in &card.after {
        match a.as_slice() {
            [one] => {
                let st = tone(theme, one.tone, false);
                for r in word_wrap(&one.text, w.saturating_sub(INDENT).max(1)) {
                    out.push(row(vec![(r, st)]));
                }
            }
            _ => out.push(row(segs(theme, a, false))),
        }
    }
}

fn step_style(theme: &Theme, s: &Step, muted: bool) -> Style {
    if s.enabled {
        tone(theme, Tone::Text, muted)
    } else {
        tone(theme, Tone::Struck, muted)
    }
}

/// `1  url-encode  mode=all_chars` (each argument at most 24 cells).
fn step_full(theme: &Theme, s: &Step, muted: bool) -> Vec<(String, Style)> {
    let mut v = vec![
        (format!("{}  ", s.n), tone(theme, Tone::Muted, muted)),
        (s.op.clone(), step_style(theme, s, muted)),
    ];
    for a in &s.args {
        v.push((
            format!("  {}", ellipsize(a, cards::ARG_CELLS)),
            tone(theme, Tone::Muted, muted),
        ));
    }
    v
}

/// One `[ Label ]` with its style and target.
fn button(theme: &Theme, id: u64, b: &Btn, filled: bool) -> (String, Style, HitTarget) {
    let style = if !b.enabled {
        Style::default().fg(theme.text_disabled)
    } else if filled {
        // The default is never drawn destructive-filled (§3.3).
        theme.button(false, true)
    } else {
        theme.button(b.which.destructive(), false)
    };
    let action = Box::new(Action::Apprentice(ApprenticeCmd::Press(id, b.which)));
    let target = if b.enabled && b.which.on_release() {
        HitTarget::ReleaseButton(action)
    } else {
        HitTarget::Button(action)
    };
    (format!("[ {} ]", b.label), style, target)
}

/// Draws one exchange row in `area` (one row high), with its hits.
fn draw_line(line: &VLine, area: Rect, frame: &mut Frame, hits: &mut HitMap) {
    let x0 = area.x + line.indent.min(area.width);
    let mut room = area.width.saturating_sub(line.indent);
    let mut x = x0;
    let mut spans = Vec::new();
    if let LineHit::Buttons(buttons) = &line.hit {
        for (i, (label, style, target)) in buttons.iter().enumerate() {
            let gap = if i > 0 { BUTTON_GAP } else { 0 };
            let w = width(label);
            if gap + w > room {
                break;
            }
            if gap > 0 {
                spans.push(Span::raw(" ".repeat(usize::from(gap))));
            }
            hits.push(Rect::new(x + gap, area.y, w, 1), target.clone());
            spans.push(Span::styled(label.clone(), *style));
            x += gap + w;
            room -= gap + w;
        }
    }
    let right_w = line.right.as_ref().map_or(0, |(t, _)| width(t) + 1);
    let mut text_room = room.saturating_sub(right_w);
    for (t, st) in &line.segs {
        if text_room == 0 {
            break;
        }
        let cut = ellipsize(t, text_room);
        let w = width(&cut);
        text_room = text_room.saturating_sub(w);
        x += w;
        spans.push(Span::styled(cut, *st));
    }
    frame.render_widget(
        Paragraph::new(Line::from(spans)),
        Rect::new(x0, area.y, area.width.saturating_sub(line.indent), 1),
    );
    if let Some((t, st)) = &line.right {
        let w = width(t).min(area.width);
        let rx = area.x + area.width - w;
        if rx >= x {
            frame.render_widget(
                Paragraph::new(Span::styled(t.clone(), *st)),
                Rect::new(rx, area.y, w, 1),
            );
        }
    }
    if let LineHit::Row(a) = &line.hit {
        hits.push(area, HitTarget::Button(Box::new(a.clone())));
    }
}

// ---------------------------------------------------------------------------
// The card component, for the lens detail (AP3)
// ---------------------------------------------------------------------------

/// One drawn row of a handoff card. The lens detail (AP3) draws the
/// window's cards through this, so there is one card component, never a
/// fork: same rows, same buttons, same hit targets.
#[derive(Debug, Clone)]
pub(crate) struct CardRow(VLine);

impl CardRow {
    /// Draws the row in `area` (one row high) with its hit targets.
    pub(crate) fn draw(&self, area: Rect, frame: &mut Frame, hits: &mut HitMap) {
        draw_line(&self.0, area, frame, hits);
    }
}

/// The rows of `card` at `w` cells with nothing given way (the lens has the
/// room): every step, the sample and the result on their own rows, the
/// share string, and a note's body whole (the window cuts it at
/// [`cards::NOTE_ROWS`]). `focused` draws `▸`; `requested` is the filled
/// button (`None`: the card's default).
pub(crate) fn card_rows(
    theme: &Theme,
    card: &Card,
    focused: bool,
    requested: Option<usize>,
    w: u16,
) -> Vec<CardRow> {
    let cfg = Cfg {
        spacers: true,
        share: true,
        sample_full: true,
        steps_full: true,
        brief: false,
    };
    // A body drawn as a muted paragraph is the same rows, uncut.
    let mut whole = card.clone();
    for r in &mut whole.rows {
        if let Row::Body(b) = r {
            *r = Row::Para(Seg::new(std::mem::take(b), Tone::Muted));
        }
    }
    let mut out = Vec::new();
    card_lines(theme, &whole, focused, requested, cfg, w, &mut out);
    out.into_iter().map(CardRow).collect()
}
