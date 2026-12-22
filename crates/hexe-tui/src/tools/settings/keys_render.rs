//! Drawing the keymap editor (J2): its rows (context picker, search,
//! bindings with their key chips), the footer and the capture panel.
//! Pure: it reads the tool and records hit regions.

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use super::keys::{self, CaptureButton, Group, KeyRow, Slot, Stage};
use super::model::Row;
use super::Settings;
use crate::action::{Action, SettingsCmd};
use crate::config::KEYMAP_FILE;
use crate::hit::HitTarget;
use crate::keymap::label::Labeler;
use crate::keymap::{Context, KeyChord};
use crate::theme::Theme;
use crate::ui::{ellipsize, width};

/// At most this many keymap warnings are listed above the rows (all of
/// them are in Problems).
const WARNINGS_SHOWN: usize = 3;
/// Height of the capture panel, its rule included.
pub const CAPTURE_ROWS: u16 = 7;

/// The rows of Settings › Keymap.
pub fn rows(t: &Settings, out: &mut Vec<Row>) {
    let Some(c) = &t.config else {
        out.push(note("No config loaded yet"));
        return;
    };
    out.push(Row::KeyContext);
    out.push(Row::KeySearch);
    let warnings: Vec<&str> = c
        .warnings
        .iter()
        .filter(|w| w.file.ends_with(KEYMAP_FILE))
        .map(|w| w.message.as_str())
        .collect();
    let s = |n: usize| if n == 1 { "" } else { "s" };
    let summary = match &c.sources.keymap {
        None => "Default keys · no keymap.toml yet, your first change creates it".to_owned(),
        Some(_) => {
            let n = t.keys.user.len();
            format!(
                "keymap.toml · {n} override{} · {} warning{}",
                s(n),
                warnings.len(),
                s(warnings.len())
            )
        }
    };
    out.push(note(summary));
    for w in warnings.iter().take(WARNINGS_SHOWN) {
        out.push(Row::Note {
            text: (*w).to_owned(),
            warn: true,
        });
    }
    if warnings.len() > WARNINGS_SHOWN {
        out.push(Row::Note {
            text: format!("… {} more in Problems", warnings.len() - WARNINGS_SHOWN),
            warn: true,
        });
    }
    let mut group = None;
    for (i, r) in t.keys.rows.iter().enumerate() {
        if group != Some(r.group) {
            out.push(Row::Blank);
            out.push(Row::Heading(r.group.title()));
            group = Some(r.group);
        }
        out.push(Row::Binding(i));
    }
    if t.keys.rows.is_empty() {
        out.push(Row::Blank);
        out.push(note(if t.keys.query.is_empty() {
            "Nothing bound in this context"
        } else {
            "No matching actions · Esc clears the search"
        }));
    }
    if t.keys.query.is_empty() && t.keys.ctx != Context::Global {
        out.push(Row::Blank);
        out.push(note("/ finds any action, to bind it in this context too"));
    }
    out.push(Row::Blank);
    out.push(Row::Button(
        super::actions::ButtonId::ShowKeys,
        "[ Show keyboard shortcuts ]",
    ));
}

fn note(text: impl Into<String>) -> Row {
    Row::Note {
        text: text.into(),
        warn: false,
    }
}

/// The label column of the keymap rows: the widest action title shown,
/// 14..=30 cells.
pub fn label_width(t: &Settings) -> u16 {
    t.keys
        .rows
        .iter()
        .map(|r| width(r.action.title()))
        .chain([width("Context"), width("Search")])
        .max()
        .unwrap_or(14)
        .clamp(14, 30)
}

/// A chord as a chip shows it (`Ctrl+I`, `Ctrl+. (kitty)` when this
/// terminal cannot send it).
fn chip_text(labels: &Labeler, c: &KeyChord) -> (String, bool) {
    let mut s = labels.full(c);
    let ok = labels.deliverable(c);
    if !ok {
        s.push_str(" (kitty)");
    }
    (s, ok)
}

/// Appends the spans of a keymap row after the selection marker and
/// records its click targets.
#[allow(clippy::too_many_arguments)]
pub fn row_spans(
    t: &Settings,
    i: usize,
    row: &Row,
    selected: bool,
    base: Style,
    label_w: u16,
    wide: bool,
    r: Rect,
    hits: &mut super::tree::Hits<'_>,
    theme: &Theme,
    labels: &Labeler,
    spans: &mut Vec<Span<'static>>,
) {
    let label = |s: &str| format!("{:<w$}", ellipsize(s, label_w), w = usize::from(label_w));
    let x0 = r.x + 3 + label_w + 3;
    match row {
        Row::KeyContext => {
            let ctx = t.keys.ctx;
            spans.push(Span::styled(label("Context"), base.fg(theme.text)));
            spans.push(Span::styled("   ", base));
            let name = format!(" {} ", ctx.title());
            let mut x = x0;
            for (text, step) in [("‹", Some(false)), (name.as_str(), None), ("›", Some(true))] {
                let w = width(text);
                let st = match step {
                    Some(_) => base.fg(theme.accent),
                    None => base.fg(theme.text).add_modifier(Modifier::BOLD),
                };
                if let Some(forward) = step {
                    if x < r.x + r.width {
                        hits.control(
                            Rect::new(x, r.y, w.min(r.x + r.width - x), 1),
                            HitTarget::Button(Box::new(Action::Settings(
                                SettingsCmd::KeyContextStep(forward),
                            ))),
                        );
                    }
                }
                x = x.saturating_add(w);
                spans.push(Span::styled(text.to_owned(), st));
            }
            let here = t.live_keymap().map_or(0, |k| k.declared_in(ctx).len());
            let mut info = format!("   [{}]", ctx.name());
            if ctx != Context::Global {
                info.push_str(" · inherits Global");
            }
            info.push_str(&format!(" · {here} bound here"));
            let used: u16 = spans.iter().map(|s| width(&s.content)).sum();
            spans.push(Span::styled(
                ellipsize(&info, r.width.saturating_sub(used + 1)),
                base.patch(theme.muted()),
            ));
        }
        Row::KeySearch => {
            spans.push(Span::styled(label("Search"), base.fg(theme.text)));
            spans.push(Span::styled("   ", base));
            let room = r.width.saturating_sub(label_w + 6 + 1);
            match &t.keys.search {
                Some(line) => {
                    super::render::push_input(spans, line, room.min(40), base, theme);
                }
                None if t.keys.query.is_empty() => spans.push(Span::styled(
                    ellipsize("/ an action's title, id or key", room),
                    base.patch(theme.muted()),
                )),
                None => {
                    let n = t.keys.rows.len();
                    let text = format!(
                        "\"{}\" · {n} match{} · Esc clears",
                        super::model::escape(&t.keys.query),
                        if n == 1 { "" } else { "es" }
                    );
                    spans.push(Span::styled(ellipsize(&text, room), base.fg(theme.text)));
                }
            }
        }
        Row::Binding(b) => {
            let Some(kr) = t.keys.rows.get(*b) else {
                return;
            };
            binding_spans(
                t, i, kr, selected, base, label_w, wide, r, hits, theme, labels, spans,
            );
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn binding_spans(
    t: &Settings,
    i: usize,
    kr: &KeyRow,
    selected: bool,
    base: Style,
    label_w: u16,
    wide: bool,
    r: Rect,
    hits: &mut super::tree::Hits<'_>,
    theme: &Theme,
    labels: &Labeler,
    spans: &mut Vec<Span<'static>>,
) {
    let Some(keymap) = t.live_keymap() else {
        return;
    };
    let title = format!(
        "{:<w$}",
        ellipsize(kr.action.title(), label_w),
        w = usize::from(label_w)
    );
    spans.push(Span::styled(title, base.fg(theme.text)));
    spans.push(Span::styled(" ", base));
    let dotted = Settings::binding_dotted(kr);
    let (m, mfg) = if t.binding_pending(kr) {
        ("…", theme.text)
    } else if t.row_error(&dotted).is_some() {
        ("✗", theme.danger)
    } else if t.keys.overridden(kr.ctx, &kr.action) {
        ("•", theme.text)
    } else {
        (" ", theme.text)
    };
    spans.push(Span::styled(m, base.fg(mfg)));
    spans.push(Span::styled(" ", base));
    // Wide: the chips end at a fixed column and the id follows (§3.2).
    let end_col = if wide {
        (label_w + 6 + 60).min(r.width)
    } else {
        r.width
    };
    let tag = match kr.group {
        Group::Elsewhere => Some(format!("in {}", kr.ctx.title())),
        _ => None,
    };
    let tag_w = if wide {
        0
    } else {
        tag.as_ref().map_or(0, |s| width(s) + 2)
    };
    let room = end_col.saturating_sub(label_w + 6 + tag_w + 1);
    let chosen = if selected { Some(t.key_chip(kr)) } else { None };
    let muted = base.patch(theme.muted());
    // (text, style, click target, must stay visible)
    let mut items: Vec<(String, Style, Option<HitTarget>, bool)> = Vec::new();
    let editable = keys::editable_chords(keymap, kr);
    match kr.group {
        Group::Global => {
            for c in keymap.declared(Context::Global, &kr.action) {
                let (text, _) = chip_text(labels, c);
                items.push((format!(" {text} "), muted, None, false));
            }
            items.push(("· global ".to_owned(), muted, None, false));
        }
        Group::Unbound => items.push((" — ".to_owned(), muted, None, false)),
        Group::Here | Group::Elsewhere if editable.is_empty() => {
            items.push((" unbound here ".to_owned(), muted, None, false));
        }
        Group::Here | Group::Elsewhere => {}
    }
    for (ci, c) in editable.iter().enumerate() {
        let (text, ok) = chip_text(labels, c);
        let (text, st) = if chosen == Some(ci) {
            (format!("[{text}]"), base.patch(theme.active_subtab()))
        } else if ok {
            (format!(" {text} "), base.fg(theme.text))
        } else {
            (format!(" {text} "), base.fg(theme.text_disabled))
        };
        let hit = HitTarget::Label {
            press: Box::new(Action::Settings(SettingsCmd::KeyChip(i, ci))),
            double: Box::new(Action::Settings(SettingsCmd::KeyCapture(i, ci))),
            middle: Box::new(Action::Settings(SettingsCmd::KeyChip(i, ci))),
        };
        items.push((text, st, Some(hit), chosen == Some(ci)));
    }
    let add = editable.len();
    let (text, st) = if chosen == Some(add) {
        ("[+ add]".to_owned(), base.patch(theme.active_subtab()))
    } else {
        (" + add ".to_owned(), base.fg(theme.accent))
    };
    let add_hit = HitTarget::Button(Box::new(Action::Settings(SettingsCmd::KeyCapture(i, add))));
    items.push((text, st, Some(add_hit), true));
    // Too many keys for the room: the selected chip and `+ add` stay, the
    // others are kept in order where they fit (a long kitty-only key may
    // give way to its short fallback), and `+N` counts the cut ones.
    let total: u16 = items.iter().map(|it| width(&it.0)).sum();
    let mut keep: Vec<bool> = vec![true; items.len()];
    if total > room {
        let musts: u16 = items.iter().filter(|it| it.3).map(|it| width(&it.0)).sum();
        let mut budget = room.saturating_sub(musts + 4);
        for (k, it) in keep.iter_mut().zip(&items) {
            if it.3 {
                continue;
            }
            let w = width(&it.0);
            if w <= budget {
                budget -= w;
            } else {
                *k = false;
            }
        }
    }
    let mut x = r.x + label_w + 6;
    let right = x.saturating_add(room);
    // The cut keys are counted (`+2`), so a fallback never just vanishes.
    let hidden = items
        .iter()
        .zip(&keep)
        .filter(|(it, k)| !**k && it.2.is_some())
        .count();
    let cut = keep.iter().any(|k| !k);
    let last = items.len().saturating_sub(1);
    for (n, (it, k)) in items.into_iter().zip(keep).enumerate() {
        if !k {
            continue;
        }
        if n == last && cut {
            // Before `+ add`: how many keys are not shown.
            let more = if hidden > 0 {
                format!(" +{hidden}")
            } else {
                " …".to_owned()
            };
            x = x.saturating_add(width(&more));
            spans.push(Span::styled(more, muted));
        }
        let w = width(&it.0);
        if x.saturating_add(w) > right {
            break;
        }
        if let Some(h) = it.2 {
            hits.control(Rect::new(x, r.y, w, 1), h);
        }
        x = x.saturating_add(w);
        spans.push(Span::styled(it.0, it.1));
    }
    let used: u16 = spans.iter().map(|s| width(&s.content)).sum();
    if wide {
        let start = end_col.saturating_add(2);
        let pad = start.saturating_sub(used);
        spans.push(Span::styled(" ".repeat(usize::from(pad)), base));
        let mut doc = kr.action.id().to_owned();
        if let Some(tag) = &tag {
            doc = format!("{doc} · {tag}");
        }
        spans.push(Span::styled(
            ellipsize(&doc, r.width.saturating_sub(start + 1)),
            base.patch(theme.muted()),
        ));
    } else if let Some(tag) = tag {
        let pad = r.width.saturating_sub(used + width(&tag) + 1);
        spans.push(Span::styled(" ".repeat(usize::from(pad)), base));
        spans.push(Span::styled(tag, base.patch(theme.muted())));
    }
}

/// The footer of the keymap section: the selected row's entry, its
/// default, where it is set, and `[ Reset to default ]`.
pub fn draw_footer(
    t: &Settings,
    f: Rect,
    deck: bool,
    frame: &mut Frame,
    hits: &mut super::tree::Hits<'_>,
    theme: &Theme,
    labels: &Labeler,
) {
    let (path, doc, info, reset) = footer_text(t, labels);
    let note = alt_note(t);
    if deck {
        frame.render_widget(
            Paragraph::new(Line::styled(
                format!(" {}", ellipsize(&doc, f.width.saturating_sub(1))),
                theme.muted(),
            )),
            Rect { height: 1, ..f },
        );
        return;
    }
    let rule_w = f.width.saturating_sub(width(&path) + 2);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(format!(" {path} "), Style::default().fg(theme.text_muted)),
            Span::styled(
                "─".repeat(usize::from(rule_w)),
                Style::default().fg(theme.border),
            ),
        ])),
        Rect { height: 1, ..f },
    );
    let doc_line = match note {
        // Alt-only (keymap-no-alt.md): the full title, then the note.
        Some((title, note)) => {
            let room = f.width.saturating_sub(1);
            let title = ellipsize(&title, room);
            let rest = ellipsize(&format!(" · {note}"), room.saturating_sub(width(&title)));
            Line::from(vec![
                Span::styled(format!(" {title}"), Style::default().fg(theme.text)),
                Span::styled(rest, theme.muted()),
            ])
        }
        None => Line::styled(
            format!(" {}", ellipsize(&doc, f.width.saturating_sub(1))),
            Style::default().fg(theme.text),
        ),
    };
    frame.render_widget(
        Paragraph::new(doc_line),
        Rect::new(f.x, f.y + 1, f.width, 1),
    );
    let button = reset.then(|| "[ Reset to default ]".to_owned());
    let room = f
        .width
        .saturating_sub(2 + button.as_ref().map_or(0, |b| width(b) + 3));
    let mut text = String::new();
    for part in &info {
        let next = if text.is_empty() {
            part.clone()
        } else {
            format!("{text} · {part}")
        };
        if width(&next) > room {
            break;
        }
        text = next;
    }
    let mut spans = vec![Span::styled(format!(" {text}"), theme.muted())];
    if let Some(b) = button {
        let sep = if text.is_empty() { "" } else { " · " };
        spans.push(Span::styled(sep, theme.muted()));
        let x = f.x + 1 + width(&text) + width(sep);
        spans.push(Span::styled(b.clone(), Style::default().fg(theme.accent)));
        hits.control(
            Rect::new(
                x,
                f.y + 2,
                width(&b).min(f.width.saturating_sub(x - f.x)),
                1,
            ),
            HitTarget::Button(Box::new(Action::Settings(SettingsCmd::KeyReset))),
        );
    }
    frame.render_widget(
        Paragraph::new(Line::from(spans)),
        Rect::new(f.x, f.y + 2, f.width, 1),
    );
}

/// Rule text, doc line, info parts and whether Reset is offered.
/// The note on an Alt-only binding (`docs/ux/keymap-no-alt.md`): the
/// selected row's full title and the advice, if its keys are Alt-only.
pub const ALT_NOTE: &str =
    "Alt-only: unreliable on macOS and some multiplexers; add a Ctrl or F-key";

fn alt_note(t: &Settings) -> Option<(String, &'static str)> {
    let Some(Row::Binding(_)) = t.selected() else {
        return None;
    };
    let kr = t.key_row()?;
    let keymap = t.live_keymap()?;
    let chords = match kr.group {
        Group::Global => keymap.declared(Context::Global, &kr.action),
        _ => keys::editable_chords(keymap, &kr),
    };
    keys::alt_only(chords).then(|| (kr.action.title().to_owned(), ALT_NOTE))
}

fn footer_text(t: &Settings, labels: &Labeler) -> (String, String, Vec<String>, bool) {
    let join = |cs: &[KeyChord]| -> String {
        cs.iter()
            .map(|c| labels.full(c))
            .collect::<Vec<_>>()
            .join(", ")
    };
    match t.selected() {
        Some(Row::Binding(_)) => {
            let Some(kr) = t.key_row() else {
                return (String::new(), String::new(), Vec::new(), false);
            };
            let keymap = t.live_keymap();
            let editable = keymap.map_or(&[][..], |k| keys::editable_chords(k, &kr));
            let chip = t.key_chip(&kr);
            let what = match editable.get(chip) {
                Some(c) => format!("Enter changes {} · Del removes it", labels.full(c)),
                None => "Enter adds a key".to_owned(),
            };
            let doc = format!("{} · {what}", kr.action.title());
            let mut info = Vec::new();
            let default = keys::default_keymap()
                .map(|d| d.declared(kr.ctx, &kr.action).to_vec())
                .unwrap_or_default();
            info.push(if default.is_empty() {
                "No default key here".to_owned()
            } else {
                format!("Default {}", join(&default))
            });
            match t.keys.line(kr.ctx, &kr.action) {
                Some(l) => info.push(format!("set in keymap.toml:{l}")),
                None if kr.group == Group::Global => info.push("inherited from Global".to_owned()),
                None => info.push("not in keymap.toml".to_owned()),
            }
            let path = format!("[{}] \"{}\"", kr.ctx.name(), kr.action.id());
            (path, doc, info, t.keys.overridden(kr.ctx, &kr.action))
        }
        Some(Row::KeyContext) => (
            KEYMAP_FILE.to_owned(),
            "Keys work where their context has focus; every context inherits Global".to_owned(),
            vec![
                "← → switch context".to_owned(),
                format!("Enter lists all {}", Context::ALL.len()),
            ],
            false,
        ),
        Some(Row::KeySearch) => (
            KEYMAP_FILE.to_owned(),
            "Finds actions by title, id or key, in every context".to_owned(),
            vec![
                "ctrl+e and Ctrl+E both find a key".to_owned(),
                "alt-only lists Alt-only keys".to_owned(),
            ],
            false,
        ),
        _ => (
            KEYMAP_FILE.to_owned(),
            "Your keymap.toml: only bindings that differ from the defaults".to_owned(),
            Vec::new(),
            false,
        ),
    }
}

/// Lines of the capture panel below its rule: text, style and the button
/// row (last) with its labels.
pub fn draw_capture(
    t: &Settings,
    f: Rect,
    frame: &mut Frame,
    hits: &mut super::tree::Hits<'_>,
    theme: &Theme,
    labels: &Labeler,
) {
    let Some(cap) = &t.keys.capture else { return };
    if f.height == 0 {
        return;
    }
    let what = match (cap.slot, t.live_keymap()) {
        (Slot::Replace(i), Some(k)) => k.declared(cap.ctx, &cap.action).get(i).map_or_else(
            || "add a key".to_owned(),
            |c| format!("change {}", labels.full(c)),
        ),
        _ => "add a key".to_owned(),
    };
    let head = ellipsize(
        &format!("{} · [{}] · {what}", cap.action.title(), cap.ctx.name()),
        f.width.saturating_sub(4),
    );
    let rule_w = f.width.saturating_sub(width(&head) + 2);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(format!(" {head} "), Style::default().fg(theme.accent)),
            Span::styled(
                "─".repeat(usize::from(rule_w)),
                Style::default().fg(theme.border),
            ),
        ])),
        Rect { height: 1, ..f },
    );
    let text = Style::default().fg(theme.text);
    let warn = Style::default().fg(theme.warn);
    let danger = Style::default().fg(theme.danger);
    let mut lines: Vec<(String, Style)> = Vec::new();
    let buttons: Vec<(String, Action, Style)> = match &cap.stage {
        Stage::Waiting => {
            lines.push((
                "Press the new key · Esc cancels".to_owned(),
                text.add_modifier(Modifier::BOLD),
            ));
            lines.push((
                "Every key counts, even Ctrl+Q and Ctrl+C · a click cancels".to_owned(),
                theme.muted(),
            ));
            lines.push((
                if labels.enhanced {
                    "The kitty keyboard protocol is on: every chord arrives as pressed".to_owned()
                } else {
                    "No kitty keyboard protocol here: some chords arrive as others".to_owned()
                },
                theme.muted(),
            ));
            vec![(
                "[ Cancel ]".to_owned(),
                Action::Settings(SettingsCmd::CaptureButton(0)),
                Style::default().fg(theme.accent),
            )]
        }
        Stage::Review(r) => {
            match r.chord {
                Some(c) => lines.push((
                    format!("Got {} · the terminal sent {}", labels.full(&c), r.raw),
                    text.add_modifier(Modifier::BOLD),
                )),
                None => lines.push((
                    format!("hexe cannot bind this key · the terminal sent {}", r.raw),
                    warn,
                )),
            }
            if let Some(a) = &r.analysis {
                review_lines(cap.ctx, &cap.action, a, labels, &mut lines, theme);
            }
            if let Some(why) = r.buttons.iter().find_map(|(_, v)| v.as_ref().err()) {
                lines.push((format!("✗ {why}"), danger));
            }
            r.buttons
                .iter()
                .enumerate()
                .map(|(n, (b, verdict))| {
                    let name = match b {
                        CaptureButton::Bind => "Bind",
                        CaptureButton::BindUnbinding(..) => "Bind, unbind it",
                        CaptureButton::Retry => "Other key",
                        CaptureButton::Cancel => "Cancel",
                    };
                    let st = if verdict.is_err() {
                        Style::default().fg(theme.text_disabled)
                    } else if n == r.selected {
                        theme.selected()
                    } else {
                        Style::default().fg(theme.accent)
                    };
                    (
                        format!("[ {name} ]"),
                        Action::Settings(SettingsCmd::CaptureButton(n)),
                        st,
                    )
                })
                .collect()
        }
    };
    // A warning wraps to a second line rather than losing its end.
    let room = f.width.saturating_sub(2);
    let mut wrapped: Vec<(String, Style)> = Vec::new();
    for (l, st) in &lines {
        let parts = crate::ui::word_wrap(l, room);
        match parts.as_slice() {
            [] => wrapped.push((String::new(), *st)),
            [one] => wrapped.push((one.clone(), *st)),
            [first, rest @ ..] => {
                wrapped.push((first.clone(), *st));
                wrapped.push((ellipsize(&format!("  {}", rest.join(" ")), room), *st));
            }
        }
    }
    let lines = wrapped;
    let body = usize::from(f.height.saturating_sub(2));
    for (n, (l, st)) in lines.iter().take(body).enumerate() {
        let y = f.y + 1 + u16::try_from(n).unwrap_or(0);
        frame.render_widget(
            Paragraph::new(Line::styled(
                format!(" {}", ellipsize(l, f.width.saturating_sub(2))),
                *st,
            )),
            Rect::new(f.x, y, f.width, 1),
        );
    }
    let by = f.y + f.height.saturating_sub(1);
    let mut x = f.x + 1;
    let mut spans = vec![Span::raw(" ")];
    for (n, (label, action, st)) in buttons.into_iter().enumerate() {
        if n > 0 {
            spans.push(Span::raw("  "));
            x = x.saturating_add(2);
        }
        let w = width(&label);
        if x.saturating_add(w) > f.x + f.width {
            break;
        }
        hits.control(Rect::new(x, by, w, 1), HitTarget::Button(Box::new(action)));
        x = x.saturating_add(w);
        spans.push(Span::styled(label, st));
    }
    frame.render_widget(
        Paragraph::new(Line::from(spans)),
        Rect::new(f.x, by, f.width, 1),
    );
}

/// The review's findings, most serious first.
fn review_lines(
    ctx: Context,
    action: &Action,
    a: &keys::Analysis,
    labels: &Labeler,
    out: &mut Vec<(String, Style)>,
    theme: &Theme,
) {
    let warn = Style::default().fg(theme.warn);
    let danger = Style::default().fg(theme.danger);
    let key = labels.full(&a.chord);
    if a.already {
        out.push((
            format!("{key} is already a key of {} here", action.title()),
            theme.muted(),
        ));
        return;
    }
    if let Some(other) = &a.same {
        out.push((
            format!("✗ {key} is {} here: only one can have it", other.title()),
            danger,
        ));
    }
    for (c, other) in a.hidden_by.iter().take(2) {
        out.push((
            format!(
                "! In [{}] {key} is {}, which wins there",
                c.name(),
                other.title()
            ),
            warn,
        ));
    }
    for (c, other) in a.hides.iter().take(2) {
        out.push((
            format!(
                "! It hides [{}] {} wherever [{}] has focus",
                c.name(),
                other.title(),
                ctx.name()
            ),
            warn,
        ));
    }
    if let Some(c) = a.types_in.first() {
        out.push((format!("! In {} it types text instead", c.title()), warn));
    }
    if a.steals_typing {
        out.push((
            format!(
                "! {key} is typing in {}: bound, it no longer types",
                ctx.title()
            ),
            warn,
        ));
    }
    if a.kitty {
        let sends = match a.collapse {
            Some(c) => format!("sends {}", labels.full(&c)),
            None => "sends nothing".to_owned(),
        };
        out.push((
            if labels.enhanced {
                format!("! Needs the kitty keyboard protocol: a terminal without it {sends}")
            } else {
                format!(
                    "! Needs the kitty keyboard protocol, which is off here: this terminal {sends}"
                )
            },
            warn,
        ));
    }
    if !a.twins.is_empty() {
        let twins: Vec<String> = a.twins.iter().take(2).map(|c| labels.full(c)).collect();
        out.push((
            format!(
                "! Without the kitty protocol {} arrive{} as {key} too",
                twins.join(", "),
                if twins.len() == 1 { "s" } else { "" }
            ),
            warn,
        ));
    }
    if a.altgr {
        out.push((
            "! AltGr types a character with this chord on some layouts".to_owned(),
            warn,
        ));
    }
}

/// The capture panel's height in a pane with `body` rows.
pub fn capture_height(body: u16) -> u16 {
    CAPTURE_ROWS.min(body.saturating_sub(3))
}
