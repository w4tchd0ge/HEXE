//! "Your setup" (FIRSTRUN, `docs/ux/first-run.md`): the rows on the left,
//! what the focused row means on the right, one line that is always there
//! (what is on, what is off, and that nothing is sent by itself) and the
//! buttons.
//!
//! ```text
//! ┏ Your setup ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
//! ┃ HEXE works as it stands. Change what you like; Enter takes it all as shown.  ┃
//! ┃                                                                              ┃
//! ┃ Look                      │─ Active checks · 41 · off ────────────────────── ┃
//! ┃  Terminal   kitty · tmux  │ Send test requests to the target. One runs only  ┃
//! ┃  Colours    auto          │ when you start it on a request; …                ┃
//! ┃  Eye candy  [x] on        │                                                  ┃
//! ┃                           │ / filter the 41 checks                           ┃
//! ┃ Scanner                   │  HIGH Path traversal (template)                  ┃
//! ┃  Passive    [x] on    34  │  MED  Open redirect to a tester-chosen host      ┃
//! ┃▸ Active     [ ] off   41  │  …                                               ┃
//! ┃  Intrusive  [ ] off   14  │  1–8 of 41                                       ┃
//! ┃                                                                              ┃
//! ┃ 34 passive checks on · 41 active off · 14 intrusive off. HEXE's scanner      ┃
//! ┃ sends nothing.                                                               ┃
//! ┃ [ Use these ]                                                                ┃
//! ┗ ↑↓ move · Space change · Tab checks · Enter use these · Esc keep defaults ━━━┛
//! ```
//!
//! Pure: drawn from the card's state. Rows are [`HitTarget::Label`]s (a
//! press focuses, a double press changes), a row's value is a button that
//! changes it, the preview row is a button that plays it again, the
//! buttons fire on release. Key names come from the live keymap. Under 76
//! cells one pane shows at a time. Every line is whole words: one that
//! does not fit takes a shorter wording, wraps or is left out.

use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use ratatui::Frame;

use super::{ellipsize, width, word_wrap, MIN_HEIGHT};
use crate::action::Action;
use crate::app::AppState;
use crate::engine::{CatalogEntry, CheckClass};
use crate::hit::{HitMap, HitTarget};
use crate::keymap::Context;
use crate::setup::{Focus, Row, SetupCard, SetupCmd, Source};
use hexe_core::findings::Severity;

/// Widest the card gets.
pub const MAX_WIDTH: u16 = 108;
/// Tallest the card gets.
pub const MAX_HEIGHT: u16 = 26;
/// Content cells from which both panes show side by side (an 80-column
/// screen has 76).
pub const TWO_PANES: u16 = 72;

/// The intro's sentences, most important first.
pub const INTRO: [&str; 2] = [
    "HEXE works as it stands. Change what you like; {confirm} takes it all as shown.",
    "Nothing on this card sends a request, and Settings changes all of it later.",
];

/// The sample rows of the eye-candy preview.
const SAMPLE: [(&str, &str, &str, &str); 3] = [
    ("GET", "/api/v1/cart", "200", "69 B"),
    ("GET", "/api/v1/products", "200", "1.2 KiB"),
    ("POST", "/api/v1/login", "302", "0 B"),
];

/// The card's rect in `area`.
fn rect(area: Rect) -> Rect {
    let w = if area.width <= 84 {
        area.width
    } else {
        area.width.saturating_sub(4).min(MAX_WIDTH)
    };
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

/// What `Esc` does, in the hints' word.
fn cancel_word(card: &SetupCard) -> &'static str {
    match card.focus {
        Focus::Filter | Focus::Checks => "back",
        _ if card.first_start => "keep defaults",
        _ => "close",
    }
}

/// The border's key hints from the live keymap, dropping from the front
/// until they fit `room` cells.
fn key_hints(state: &AppState, card: &SetupCard, room: u16) -> String {
    let moves = match (key(state, Action::ScrollUp), key(state, Action::ScrollDown)) {
        (Some(u), Some(d)) if width(&u) == 1 && width(&d) == 1 => Some(format!("{u}{d} move")),
        (Some(u), Some(d)) => Some(format!("{u}/{d} move")),
        (None, Some(d)) => Some(format!("{d} move")),
        _ => None,
    };
    let tab = card.row.class().map(|_| "checks").unwrap_or("buttons");
    let mut parts: Vec<String> = moves
        .into_iter()
        .chain(Some("Space change".to_owned()))
        .chain(key(state, Action::FocusNext).map(|k| format!("{k} {tab}")))
        .chain(key(state, Action::Confirm).map(|k| format!("{k} use these")))
        .chain(key(state, Action::Cancel).map(|k| format!("{k} {}", cancel_word(card))))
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

/// How a line of the right pane is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tone {
    Text,
    Muted,
    Warn,
}

/// What the right pane shows for the focused row, top to bottom, before
/// the checks.
fn about(state: &AppState, card: &SetupCard) -> Vec<(String, Tone)> {
    let f = &card.facts;
    let src = |row: Row| match f.source(row) {
        Source::File => " It is set in config.toml.",
        _ => "",
    };
    let mut v: Vec<(String, Tone)> = Vec::new();
    match card.row {
        Row::Terminal => {
            let how = match f.source(Row::Terminal) {
                Source::File => format!("Set to {} in config.toml.", f.terminal),
                _ => format!("HEXE detected {}.", f.terminal),
            };
            v.push((
                format!("{how} It only picks which keys and pictures HEXE shows first."),
                Tone::Text,
            ));
            v.push((
                "Space opens the list of terminals; it comes back here.".to_owned(),
                Tone::Muted,
            ));
        }
        Row::Colours => {
            v.push((
                format!("{}, {}.{}", f.colours.0, f.colours.1, src(Row::Colours)),
                Tone::Text,
            ));
            v.push((
                "Space opens Your colours: every palette and accent, previewed on the whole screen. It comes back here."
                    .to_owned(),
                Tone::Muted,
            ));
        }
        Row::EyeCandy => {
            v.push((
                format!(
                    "Short fades and sweeps when something new arrives: a row, a finding, a toast. None lasts half a second. Off also keeps the start sign still.{}",
                    src(Row::EyeCandy)
                ),
                Tone::Text,
            ));
            if let Some(why) = &f.eye_held {
                v.push((format!("! Off here: {why}."), Tone::Warn));
            } else if f.eye_16 {
                v.push((
                    "This terminal shows 16 colours: an effect is one short bold step.".to_owned(),
                    Tone::Muted,
                ));
            }
        }
        Row::Passive => {
            v.push((
                format!(
                    "Run by themselves on proxied traffic that is in scope. They read what your browser already sent and received. They send nothing.{}",
                    src(Row::Passive)
                ),
                Tone::Text,
            ));
        }
        Row::Active => {
            v.push((
                format!(
                    "Send test requests to the target. One runs only when you start it on a request; out of scope, HEXE asks first.{}",
                    src(Row::Active)
                ),
                Tone::Text,
            ));
            if !card.values.active {
                v.push((
                    "Off: HEXE offers none and starts none, for you or for the Apprentice."
                        .to_owned(),
                    Tone::Muted,
                ));
            }
        }
        Row::Intrusive => {
            let tone = if card.values.intrusive && card.values.active {
                Tone::Warn
            } else {
                Tone::Text
            };
            v.push((
                format!(
                    "Active checks that can leave a mark: they repeat one-time actions, write data or can lock an account. Only with the owner's consent.{}",
                    src(Row::Intrusive)
                ),
                tone,
            ));
            if card.intrusive_waits() {
                v.push((
                    "Ticked, and waiting: it comes on when active checks do.".to_owned(),
                    Tone::Warn,
                ));
            } else if !card.values.active {
                v.push(("Needs active checks on.".to_owned(), Tone::Muted));
            }
        }
    }
    let _ = state;
    v
}

/// The four-cell severity badge and its style.
fn badge(state: &AppState, severity: Option<Severity>) -> (&'static str, Style) {
    let Some(s) = severity else {
        return ("    ", Style::default());
    };
    let text = match s {
        Severity::Critical => "CRIT",
        Severity::High => "HIGH",
        Severity::Medium => "MED ",
        Severity::Low => "LOW ",
        Severity::Info => "INFO",
        Severity::None => "    ",
    };
    (text, state.theme.severity(s))
}

/// Draws the card `card` over `area`.
pub fn render(
    state: &AppState,
    card: &SetupCard,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
) {
    let theme = &state.theme;
    let rect = rect(area);
    frame.render_widget(Clear, rect);
    let block = super::overlay::overlay_block(state, "Your setup");
    let inner = block.inner(rect);
    hits.push(rect, HitTarget::Overlay);
    let room = rect.width.saturating_sub(4);
    let block = block.title_bottom(
        Line::styled(key_hints(state, card, room), theme.muted()).alignment(Alignment::Left),
    );
    frame.render_widget(block, rect);
    if inner.height < 8 || inner.width < 30 {
        return;
    }
    let x = inner.x + 1;
    let cw = inner.width.saturating_sub(2);
    let two = cw >= TWO_PANES;

    // Bottom up: the buttons, the line that is always there.
    let buttons_y = inner.bottom() - 1;
    buttons(
        state,
        card,
        Rect::new(x, buttons_y, cw, 1),
        two,
        frame,
        hits,
    );
    let tall = inner.height >= 16;
    let summary = card
        .summary_forms()
        .into_iter()
        .map(|f| word_wrap(&f, cw))
        .find(|l| l.len() <= if tall { 2 } else { 1 })
        .unwrap_or_default();
    let summary_h = u16::try_from(summary.len()).unwrap_or(1);
    let summary_y = buttons_y.saturating_sub(summary_h);
    for (i, line) in summary.iter().enumerate() {
        frame.render_widget(
            Paragraph::new(Span::styled(line.as_str(), Style::default().fg(theme.text))),
            Rect::new(x, summary_y + u16::try_from(i).unwrap_or(0), cw, 1),
        );
    }

    // Top down: the intro, as much of it as leaves the rows their nine.
    let mut y = inner.y;
    let confirm = key(state, Action::Confirm).unwrap_or_else(|| "Use these".to_owned());
    let spare = summary_y.saturating_sub(inner.y).saturating_sub(9);
    let intro: Vec<String> = (1..=INTRO.len())
        .rev()
        .map(|n| {
            let text = INTRO
                .get(..n)
                .unwrap_or_default()
                .join(" ")
                .replace("{confirm}", &confirm);
            word_wrap(&text, cw)
        })
        .find(|l| u16::try_from(l.len()).unwrap_or(u16::MAX) <= spare.min(2))
        .unwrap_or_default();
    for line in &intro {
        frame.render_widget(
            Paragraph::new(Span::styled(line.as_str(), theme.muted())),
            Rect::new(x, y, cw, 1),
        );
        y += 1;
    }
    // A blank row under the intro and one over the summary, when there
    // is room for both.
    let mut bottom = summary_y;
    if !intro.is_empty() && bottom.saturating_sub(y) >= 11 {
        y += 1;
        bottom -= 1;
    }
    let body = Rect::new(inner.x, y, inner.width, bottom.saturating_sub(y));
    if body.height == 0 {
        return;
    }
    if two {
        let lw: u16 = if cw >= 90 { 32 } else { 27 };
        rows(
            state,
            card,
            Rect::new(body.x, body.y, lw + 1, body.height),
            frame,
            hits,
        );
        let sep_x = body.x + lw + 1;
        for yy in body.y..body.bottom() {
            frame.render_widget(
                Paragraph::new(Span::styled("│", Style::default().fg(theme.border))),
                Rect::new(sep_x, yy, 1, 1),
            );
        }
        let right = Rect::new(
            sep_x + 1,
            body.y,
            inner.right().saturating_sub(sep_x + 2),
            body.height,
        );
        pane(state, card, right, frame, hits);
    } else if card.flipped {
        pane(
            state,
            card,
            Rect::new(x, body.y, cw, body.height),
            frame,
            hits,
        );
    } else {
        rows(state, card, body, frame, hits);
    }
}

/// The left pane: the two headings and the six rows.
fn rows(state: &AppState, card: &SetupCard, area: Rect, frame: &mut Frame, hits: &mut HitMap) {
    let theme = &state.theme;
    let roomy = area.height >= 9;
    let mut y = area.y;
    let mut group = "";
    for row in Row::ALL {
        if row.group() != group {
            if !group.is_empty() && roomy {
                y += 1;
            }
            group = row.group();
            if y >= area.bottom() {
                return;
            }
            frame.render_widget(
                Paragraph::new(Span::styled(
                    group,
                    Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
                )),
                Rect::new(area.x + 1, y, area.width.saturating_sub(1), 1),
            );
            y += 1;
        }
        if y >= area.bottom() {
            return;
        }
        row_line(
            state,
            card,
            row,
            Rect::new(area.x, y, area.width, 1),
            frame,
            hits,
        );
        y += 1;
    }
}

fn row_line(
    state: &AppState,
    card: &SetupCard,
    row: Row,
    r: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
) {
    let theme = &state.theme;
    let selected = row == card.row;
    let focused = card.focus == Focus::Rows;
    let disabled = card.row_disabled(row);
    let base = match (selected, focused) {
        (true, true) => theme.selected().add_modifier(Modifier::BOLD),
        (true, false) => Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        _ => Style::default().fg(theme.text),
    };
    let on_base = |s: Style| {
        s.patch(Style {
            bg: base.bg,
            ..Style::default()
        })
    };
    let name_style = if disabled {
        on_base(Style::default().fg(theme.text_disabled))
    } else {
        base
    };
    // The cue: accent while the rows have the focus, muted when not.
    let cue = match (selected, focused) {
        (true, true) => Span::styled("▸ ", on_base(theme.accented())),
        (true, false) => Span::styled("▸ ", on_base(theme.muted())),
        _ => Span::styled("  ", base),
    };
    let name = format!("{:<11}", row.title());
    let mut spans = vec![cue, Span::styled(name, name_style)];
    let mut used: u16 = 13;
    let value_x = r.x + used;
    let value_w;
    match card.values.get(row) {
        Some(on) => {
            let shown = on && !disabled;
            // An intrusive tick that waits for active checks is shown as
            // what it is: ticked, greyed, not in effect.
            let waits = row == Row::Intrusive && card.intrusive_waits();
            let (boxed, word) = if waits {
                ("[x]", " waits")
            } else if shown {
                ("[x]", " on ")
            } else {
                ("[ ]", " off")
            };
            let st = if disabled {
                on_base(Style::default().fg(theme.text_disabled))
            } else {
                on_base(theme.key_label())
            };
            let word_st = if disabled {
                on_base(Style::default().fg(theme.text_disabled))
            } else if shown {
                base
            } else {
                on_base(theme.muted())
            };
            spans.push(Span::styled(boxed, st));
            spans.push(Span::styled(word, word_st));
            value_w = 3 + width(word);
            used += value_w;
            // The live count of the row's class, right-aligned.
            if let Some(n) = row.class().and_then(|c| card.facts.count(c)) {
                let n = n.to_string();
                let pad = r.width.saturating_sub(used + width(&n) + 1);
                if pad >= 1 {
                    spans.push(Span::styled(" ".repeat(usize::from(pad)), base));
                    spans.push(Span::styled(n.clone(), on_base(theme.muted())));
                    used += pad + width(&n);
                }
            } else if row.class().is_some() {
                let pad = r.width.saturating_sub(used + 2);
                if pad >= 1 {
                    spans.push(Span::styled(" ".repeat(usize::from(pad)), base));
                    spans.push(Span::styled("…", on_base(theme.muted())));
                    used += pad + 1;
                }
            }
        }
        None => {
            let text = match row {
                Row::Terminal => card.facts.terminal.replace(" in ", " · "),
                // The row has 13 cells at 80 columns: the short form.
                _ => card
                    .facts
                    .colours
                    .0
                    .replace("Match my terminal (", "auto ("),
            };
            let room = r.width.saturating_sub(used + 1);
            let text = ellipsize(&text, room);
            value_w = width(&text);
            used += value_w;
            spans.push(Span::styled(text, base));
        }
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
            press: Box::new(Action::Setup(SetupCmd::Row(row))),
            double: Box::new(Action::Setup(SetupCmd::Toggle(row))),
            middle: Box::new(Action::Setup(SetupCmd::Row(row))),
        },
    );
    // The value is the control: a press on it changes the row.
    if value_w > 0 && !disabled {
        hits.push(
            Rect::new(
                value_x,
                r.y,
                value_w.min(r.right().saturating_sub(value_x)),
                1,
            ),
            HitTarget::Button(Box::new(Action::Setup(SetupCmd::Toggle(row)))),
        );
    }
}

/// The right pane: a rule naming the row, what it means, then the
/// preview or the checks.
fn pane(state: &AppState, card: &SetupCard, area: Rect, frame: &mut Frame, hits: &mut HitMap) {
    let theme = &state.theme;
    if area.height == 0 || area.width < 12 {
        return;
    }
    // The rule: `─ Active checks · 41 · off ───`.
    let mut title = card.row.long_title().to_owned();
    if let Some(class) = card.row.class() {
        if let Some(n) = card.facts.count(class) {
            title.push_str(&format!(" · {n}"));
        }
    }
    if let Some(on) = card.values.get(card.row) {
        let on = on && !card.row_disabled(card.row);
        title.push_str(if on { " · on" } else { " · off" });
    }
    let title = ellipsize(&title, area.width.saturating_sub(4));
    let rule = area.width.saturating_sub(width(&title) + 3);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("─ ", Style::default().fg(theme.border)),
            Span::styled(
                title,
                Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(" {}", "─".repeat(usize::from(rule))),
                Style::default().fg(theme.border),
            ),
        ])),
        Rect::new(area.x, area.y, area.width, 1),
    );
    let tx = area.x + 1;
    let tw = area.width.saturating_sub(1);
    let mut y = area.y + 1;
    // What the row means comes first and is never cut for the list.
    for (text, tone) in about(state, card) {
        let st = match tone {
            Tone::Text => Style::default().fg(theme.text),
            Tone::Muted => theme.muted(),
            Tone::Warn => Style::default().fg(theme.warn),
        };
        for line in word_wrap(&text, tw) {
            if y >= area.bottom() {
                return;
            }
            frame.render_widget(
                Paragraph::new(Span::styled(line, st)),
                Rect::new(tx, y, tw, 1),
            );
            y += 1;
        }
    }
    let rest = Rect::new(area.x, y, area.width, area.bottom().saturating_sub(y));
    match card.row {
        Row::EyeCandy if card.facts.eye_held.is_none() => preview(state, card, rest, frame, hits),
        Row::Passive | Row::Active | Row::Intrusive => checks(state, card, rest, frame, hits),
        _ => {}
    }
}

/// The eye-candy preview: three sample Traffic rows; the first one is
/// what the effect plays on (the app starts a `NewRow` fade over the
/// button's cells).
fn preview(state: &AppState, card: &SetupCard, area: Rect, frame: &mut Frame, hits: &mut HitMap) {
    let theme = &state.theme;
    if area.height < 3 {
        return;
    }
    let tx = area.x + 1;
    let tw = area.width.saturating_sub(1);
    let mut y = area.y + 1;
    let label = if card.eye_shown() {
        "Preview · a new row arrives like the first one"
    } else {
        "Preview · a new row just appears"
    };
    for line in word_wrap(label, tw).into_iter().take(1) {
        frame.render_widget(
            Paragraph::new(Span::styled(line, theme.muted())),
            Rect::new(tx, y, tw, 1),
        );
        y += 1;
    }
    let path_w = tw.saturating_sub(22).clamp(8, 24);
    let path_cells = usize::from(path_w);
    for (i, (method, path, status, size)) in SAMPLE.iter().enumerate() {
        if y >= area.bottom() {
            return;
        }
        let text = format!(
            " {method:<5}{:<path_cells$} {status} {size:>8}",
            ellipsize(path, path_w)
        );
        let text = ellipsize(&text, tw);
        let w = width(&text);
        let cell = Rect::new(tx, y, w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(text, Style::default().fg(theme.text))),
            cell,
        );
        if i == 0 {
            hits.push(
                cell,
                HitTarget::Button(Box::new(Action::Setup(SetupCmd::Preview))),
            );
        }
        y += 1;
    }
}

/// The checks of the focused row's class: the filter line, a window of
/// the list around the selected check, and where the window stands.
fn checks(state: &AppState, card: &SetupCard, area: Rect, frame: &mut Frame, hits: &mut HitMap) {
    let theme = &state.theme;
    if area.height < 3 {
        return;
    }
    let tx = area.x + 1;
    let tw = area.width.saturating_sub(1);
    let mut y = area.y + 1;
    let Some(class) = card.row.class() else {
        return;
    };
    let Some(total) = card.facts.count(class) else {
        frame.render_widget(
            Paragraph::new(Span::styled("loading the checks…", theme.muted())),
            Rect::new(tx, y, tw, 1),
        );
        return;
    };
    // The filter line.
    let typing = card.focus == Focus::Filter;
    let text = card.filter.text();
    let filter_rect = Rect::new(tx, y, tw, 1);
    let slash = key(state, Action::Search).unwrap_or_else(|| "/".to_owned());
    let line = if typing {
        let field = Style::default().fg(theme.text).bg(theme.surface_raised);
        let field = if theme.reverse_states() {
            Style::default().add_modifier(Modifier::UNDERLINED)
        } else {
            field
        };
        let chars: Vec<char> = text.chars().collect();
        let caret = card.filter.caret().min(chars.len());
        let before: String = chars.iter().take(caret).collect();
        let at: String = chars.get(caret).map_or(" ".to_owned(), |c| c.to_string());
        let after: String = chars.iter().skip(caret + 1).collect();
        let fw = usize::from(tw.saturating_sub(2)).min(32);
        let typed = chars.len() + usize::from(caret >= chars.len());
        Line::from(vec![
            Span::styled(format!("{slash} "), theme.key_label()),
            Span::styled(before, field),
            Span::styled(at, field.add_modifier(Modifier::REVERSED)),
            Span::styled(after, field),
            Span::styled(" ".repeat(fw.saturating_sub(typed)), field),
        ])
    } else if text.is_empty() {
        Line::from(vec![
            Span::styled(slash, theme.key_label()),
            Span::styled(format!(" filter the {total} checks"), theme.muted()),
        ])
    } else {
        Line::from(vec![
            Span::styled(slash, theme.key_label()),
            Span::styled(format!(" {text}"), Style::default().fg(theme.text)),
        ])
    };
    frame.render_widget(Paragraph::new(line), filter_rect);
    hits.push(
        filter_rect,
        HitTarget::Button(Box::new(Action::Setup(SetupCmd::Filter))),
    );
    y += 1;
    let list = card.checks();
    if list.is_empty() {
        if y < area.bottom() {
            let msg = if total == 0 {
                "No checks of this kind are loaded".to_owned()
            } else {
                ellipsize(
                    &format!(
                        "No check matches \"{}\"",
                        super::escape::escaped_text(text.trim())
                    ),
                    tw,
                )
            };
            frame.render_widget(
                Paragraph::new(Span::styled(msg, theme.muted())),
                Rect::new(tx, y, tw, 1),
            );
        }
        return;
    }
    // The last row says where the window stands (and, with the list
    // focused, what the selected check is).
    let room = area.bottom().saturating_sub(y);
    let foot = room >= 2;
    let window = usize::from(if foot { room - 1 } else { room });
    if window == 0 {
        return;
    }
    let sel = card.check.min(list.len() - 1);
    let first = if list.len() <= window {
        0
    } else {
        sel.saturating_sub(window / 2).min(list.len() - window)
    };
    let focused = card.focus == Focus::Checks;
    let show_id = tw >= 56;
    for (i, entry) in list.iter().enumerate().skip(first).take(window) {
        check_line(
            state,
            entry,
            i,
            focused && i == sel,
            show_id,
            Rect::new(area.x, y, area.width, 1),
            frame,
            hits,
        );
        y += 1;
    }
    if foot {
        let last = (first + window).min(list.len());
        let shown = if text.trim().is_empty() {
            format!("{}–{} of {}", first + 1, last, list.len())
        } else {
            format!(
                "{}–{} of {} · {} in all",
                first + 1,
                last,
                list.len(),
                total
            )
        };
        let detail = list.get(sel).filter(|_| focused).map(|e| detail(e));
        let line = match detail {
            Some(d) if width(&shown) + width(&d) + 3 <= tw => format!("{shown} · {d}"),
            Some(d) if width(&d) <= tw => d,
            _ => shown,
        };
        frame.render_widget(
            Paragraph::new(Span::styled(ellipsize(&line, tw), theme.muted())),
            Rect::new(tx, area.bottom() - 1, tw, 1),
        );
    }
}

/// What the foot says of the selected check.
fn detail(e: &CatalogEntry) -> String {
    let from = if e.builtin {
        "built in"
    } else {
        "from a check file"
    };
    match (e.class, e.max_requests) {
        (CheckClass::Passive, _) | (_, None) => format!("sends nothing · {from}"),
        (_, Some(1)) => format!("at most 1 request a run · {from}"),
        (_, Some(n)) => format!("at most {n} requests a run · {from}"),
    }
}

#[allow(clippy::too_many_arguments)]
fn check_line(
    state: &AppState,
    entry: &CatalogEntry,
    index: usize,
    selected: bool,
    show_id: bool,
    r: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
) {
    let theme = &state.theme;
    let base = if selected {
        theme.selected()
    } else {
        Style::default().fg(theme.text)
    };
    let on_base = |s: Style| {
        s.patch(Style {
            bg: base.bg,
            ..Style::default()
        })
    };
    let cue = if selected {
        Span::styled("▸ ", on_base(theme.accented()))
    } else {
        Span::styled("  ", base)
    };
    let (sev, sev_style) = badge(state, entry.severity);
    // A check file's words are someone else's: shown escaped.
    let name = super::escape::escaped_text(&entry.name);
    let id = super::escape::escaped_text(&entry.id);
    let id = if show_id { id } else { String::new() };
    let id_w = if id.is_empty() { 0 } else { width(&id) + 2 };
    let name_room = r.width.saturating_sub(2 + 5 + id_w + 1);
    let name = ellipsize(&name, name_room);
    let pad = r
        .width
        .saturating_sub(2 + 5 + width(&name) + id_w.saturating_sub(2) + 1);
    let mut spans = vec![
        cue,
        Span::styled(sev, on_base(sev_style)),
        Span::styled(" ", base),
        Span::styled(name, base),
    ];
    if !id.is_empty() {
        spans.push(Span::styled(" ".repeat(usize::from(pad)), base));
        spans.push(Span::styled(id, on_base(theme.muted())));
        spans.push(Span::styled(" ", base));
    } else if selected {
        spans.push(Span::styled(" ".repeat(usize::from(pad + 1)), base));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), r);
    hits.push(
        r,
        HitTarget::Button(Box::new(Action::Setup(SetupCmd::Check(index)))),
    );
}

fn buttons(
    state: &AppState,
    card: &SetupCard,
    r: Rect,
    two: bool,
    frame: &mut Frame,
    hits: &mut HitMap,
) {
    let theme = &state.theme;
    let mut list: Vec<(&str, SetupCmd, Option<Focus>, Option<&str>)> = vec![(
        "[ Use these ]",
        SetupCmd::Use,
        Some(Focus::Use),
        (!card.facts.can_save).then_some("no config directory · this session only"),
    )];
    if !card.first_start {
        list.push(("[ Cancel ]", SetupCmd::Cancel, Some(Focus::Cancel), None));
    }
    if !two {
        list.push((
            if card.flipped {
                "[ Back to the rows ]"
            } else {
                "[ About this row ]"
            },
            SetupCmd::Flip,
            None,
            None,
        ));
    }
    let mut x = r.x;
    for (label, cmd, focus, note) in list {
        let w = width(label).min(r.right().saturating_sub(x));
        if w < width(label) {
            break;
        }
        // The default button is filled while no other button holds focus.
        let filled =
            focus == Some(card.focus) || (cmd == SetupCmd::Use && card.focus != Focus::Cancel);
        let cell = Rect::new(x, r.y, w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(label, theme.button(false, filled))),
            cell,
        );
        hits.push(cell, HitTarget::ReleaseButton(Box::new(Action::Setup(cmd))));
        x = x.saturating_add(w).saturating_add(2);
        if let Some(note) = note {
            let room = r.right().saturating_sub(x);
            if width(note) <= room {
                frame.render_widget(
                    Paragraph::new(Span::styled(note, theme.muted())),
                    Rect::new(x, r.y, width(note), 1),
                );
                x = x.saturating_add(width(note)).saturating_add(2);
            }
        }
    }
}

/// The shipped checks as the engine's catalogue lists them, for the
/// capture scenarios (there is no engine to ask).
#[cfg(test)]
pub(crate) fn builtin_catalog_for_capture() -> Vec<CatalogEntry> {
    tests::builtin_catalog()
}

#[cfg(test)]
#[path = "setup_tests.rs"]
mod tests;
