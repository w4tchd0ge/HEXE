//! Drawing plugin sections in Settings (PC2, `docs/ux/settings.md` §18):
//! the Sections rows under `── Plugins ──`, a plugin section's rows and
//! footer, and the list and map editor. Pure, like [`super::render`].
//!
//! Every cell of chrome here is hexe's: the `◇`, the `[plugins.<key>]`
//! path (built from the registry entry), the hints. A plugin supplies
//! text and numbers only, cleaned by [`form::chrome`] (labels, help) or
//! shown through the escape model (values).

use hexe_core::field::{FieldKind, FieldSpec, FieldValue};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use ratatui::Frame;

use super::actions::{ButtonId, SettingsCmd};
use super::plugin::{Editing, FieldState, SecretView};
use super::render::{push_input, LineKind, LineSpec};
use super::{Settings, FIELDS};
use crate::action::Action;
use crate::config::registry::PluginSection;
use crate::hit::HitTarget;
use crate::theme::Theme;
use crate::ui::kit::form::{self, Click, Tone, PLUGIN_MARK};
use crate::ui::{ellipsize, width};

fn button(cmd: SettingsCmd) -> HitTarget {
    HitTarget::Button(Box::new(Action::Settings(cmd)))
}

fn used(spans: &[Span<'static>]) -> u16 {
    spans.iter().map(|s| width(&s.content)).sum()
}

/// The section's name for a row or a title: its cleaned title, else the
/// plugin's name, else its id.
pub fn name(sec: &PluginSection, max: u16) -> String {
    [&sec.title, &sec.name, &sec.plugin_id]
        .into_iter()
        .map(|s| form::chrome(s, max))
        .find(|s| !s.is_empty())
        .unwrap_or_else(|| sec.key.clone())
}

/// `◇ <Title> · [plugins.<key>]` plus `· read-only`.
pub fn title(t: &Settings, sec: &PluginSection) -> String {
    let mut s = format!("{PLUGIN_MARK} {} · {}", name(sec, 24), sec.table());
    if t.preview || t.read_only_reason().is_some() {
        s.push_str(" · read-only");
    }
    s
}

/// The pinned line: `◇ <plugin id> · a plugin's settings, checked by
/// HEXE`, giving way to shorter forms; the id is middle-cut first.
pub fn pinned(sec: &PluginSection, w: u16) -> String {
    let id = form::chrome(&sec.plugin_id, 64);
    // PC6 §13.8: a manifest's section before its plugin runs.
    let tails: &[&str] = match sec.pending {
        Some(p) if p.asks => &[
            " · not loaded · asks before it loads · Extensions",
            " · not loaded · asks before it loads",
            " · not loaded",
        ],
        Some(p) if p.changed => &[
            " · not loaded · applies when it is enabled · files changed",
            " · not loaded · applies when it is enabled",
            " · not loaded",
        ],
        Some(_) => &[
            " · not loaded · applies when it is enabled",
            " · not loaded",
        ],
        None => &[
            " · a plugin's settings, checked by HEXE",
            " · plugin settings",
        ],
    };
    for tail in tails {
        let text = format!("{PLUGIN_MARK} {id}{tail}");
        if width(&text) <= w {
            return text;
        }
    }
    format!(
        "{PLUGIN_MARK} {}",
        form::middle_cut(&id, w.saturating_sub(2))
    )
}

/// The word that ends the pinned line of a plugin that asks before it
/// loads: a link to Extensions, where the question is answered.
const LINK: &str = "Extensions";

/// Where the `Extensions` link sits in [`pinned`]'s text for width `w`:
/// its column and width in cells. `None` when the line has no link (the
/// plugin does not ask, or the word did not fit).
pub fn pinned_link(sec: &PluginSection, w: u16) -> Option<(u16, u16)> {
    let text = pinned(sec, w);
    let before = text.strip_suffix(&format!(" · {LINK}"))?;
    Some((width(before) + 3, width(LINK)))
}

/// When an edit takes effect: `applies now`, or for a plugin that has
/// not run `applies when enabled` (PC6 §13.8).
fn applies(sec: &PluginSection) -> &'static str {
    if sec.pending.is_some() {
        "applies when enabled"
    } else {
        "applies now"
    }
}

/// The label column's width: the longest label, 12..=24.
pub fn label_width(sec: &PluginSection) -> u16 {
    sec.fields
        .iter()
        .map(|f| width(&form::chrome(&f.label, 24)))
        .max()
        .unwrap_or(12)
        .clamp(12, 24)
}

/// The lines of the shown plugin section: one per field, plus a message
/// under a row whose value does not fit.
pub fn lines(t: &Settings, sec: &PluginSection) -> Vec<LineSpec> {
    let mut out = Vec::new();
    for (i, f) in sec.fields.iter().enumerate() {
        out.push(LineSpec {
            row: Some(i),
            kind: LineKind::Row,
        });
        let sub = |text: String, error: bool| LineSpec {
            row: Some(i),
            kind: LineKind::Sub { text, error },
        };
        let dotted = super::model::plugin_dotted(&sec.key, &f.key);
        let input = t.input.as_ref().filter(|x| x.target.dotted() == dotted);
        if let Some(input) = input {
            if let Some(e) = &input.error {
                out.push(sub(e.clone(), true));
            }
            if t.plugin_override(&sec.key, &f.key).is_some() {
                out.push(sub(
                    "◆ The project overrides this · you are editing your own value".to_owned(),
                    false,
                ));
            }
            continue;
        }
        if let Some(e) = t.row_error(&dotted) {
            out.push(sub(format!("✗ {e}"), true));
        } else if let FieldState::Invalid { reason, .. } = t.plugin_state(sec, f) {
            // The reason may quote a plugin's choice values (`expected
            // one of …`): escaped like a value, never drawn raw.
            out.push(sub(form::escape(&reason), true));
        }
    }
    out
}

/// A plugin's row of the Sections list.
#[allow(clippy::too_many_arguments)]
pub fn section_row(
    t: &Settings,
    sec: &PluginSection,
    selected: bool,
    focused: bool,
    row: Rect,
    frame: &mut Frame,
    theme: &Theme,
) {
    let base = if selected && focused {
        theme.selected()
    } else {
        theme.base()
    };
    let (set, bad) = t.plugin_counts(sec);
    let (count, count_style) = match (bad, set) {
        (0, 0) => (String::new(), theme.muted()),
        (0, n) => (format!("•{n}"), theme.muted()),
        (n, _) => (format!("!{n}"), Style::default().fg(theme.warn)),
    };
    // Two plugins with one cleaned name: each row says its key.
    let full = name(sec, 32);
    let clash = t
        .plugins
        .registry
        .plugins()
        .iter()
        .filter(|p| name(p, 32).to_lowercase() == full.to_lowercase())
        .count()
        > 1;
    let suffix = if clash {
        format!(" ·{}", form::middle_cut(&sec.key, 7))
    } else {
        String::new()
    };
    let gap = if count.is_empty() { 1 } else { 2 };
    let room = row
        .width
        .saturating_sub(5 + width(&suffix) + width(&count) + gap);
    let text = format!("{}{suffix}", ellipsize(&full, room.max(4)));
    let text = ellipsize(&text, row.width.saturating_sub(5 + width(&count) + gap));
    let pad = row
        .width
        .saturating_sub(5 + width(&text) + width(&count) + 1);
    let marker_style = if selected {
        base.patch(theme.accented())
    } else {
        base
    };
    let line = Line::from(vec![
        Span::styled(" ", base),
        Span::styled(if selected { "▸" } else { " " }, marker_style),
        Span::styled(" ", base),
        Span::styled(format!("{PLUGIN_MARK} "), base.patch(theme.muted())),
        // PC6 §13.8: a plugin that has not run is named muted.
        Span::styled(
            text,
            base.fg(if sec.pending.is_some() {
                theme.text_muted
            } else {
                theme.text
            }),
        ),
        Span::styled(" ".repeat(usize::from(pad)), base),
        Span::styled(count, base.patch(count_style)),
        Span::styled(" ", base),
    ]);
    frame.render_widget(Paragraph::new(line), row);
}

/// The `── Plugins ──` heading of the Sections list.
pub fn heading(row: Rect, frame: &mut Frame, theme: &Theme) {
    let rule = Style::default().fg(theme.border);
    let line = Line::from(vec![
        Span::styled(" ──", rule),
        Span::styled(" Plugins ", theme.muted()),
        Span::styled("──", rule),
    ]);
    frame.render_widget(Paragraph::new(line), row);
}

fn tone(t: Tone, set: bool, base: Style, theme: &Theme) -> Style {
    match t {
        Tone::Value if set => base.fg(theme.text),
        Tone::Value | Tone::Muted => base.fg(theme.text_muted),
        Tone::Accent => base.fg(theme.accent),
        Tone::Chip => base.fg(theme.text).add_modifier(Modifier::BOLD),
    }
}

/// The spans of field row `i` after the marker cells; records the hit
/// targets of its widget.
#[allow(clippy::too_many_arguments)]
pub fn row_spans(
    t: &Settings,
    i: usize,
    base: Style,
    label_w: u16,
    r: Rect,
    hits: &mut super::tree::Hits<'_>,
    theme: &Theme,
    spans: &mut Vec<Span<'static>>,
) {
    let Some(sec) = t.plugin_section() else {
        return;
    };
    let Some(f) = sec.fields.get(i) else { return };
    let label = form::chrome(&f.label, label_w);
    let label = if label.is_empty() {
        ellipsize(&f.key, label_w)
    } else {
        label
    };
    spans.push(Span::styled(
        format!("{label:<w$}", w = usize::from(label_w)),
        base.fg(theme.text),
    ));
    spans.push(Span::styled(" ", base));
    let state = t.plugin_state(sec, f);
    let needs = t.plugin_needs_value(sec, f);
    let over = t.plugin_override(&sec.key, &f.key);
    let (m, mfg) = match &state {
        FieldState::Invalid { .. } => ("✗", theme.danger),
        FieldState::Secret(SecretView::InConfig | SecretView::Unavailable(_)) => ("!", theme.warn),
        _ if needs => ("!", theme.warn),
        _ if over.is_some() => ("◆", theme.info),
        FieldState::Value { set: true, .. } | FieldState::Secret(SecretView::Set) => {
            ("•", theme.text)
        }
        _ => (" ", theme.text),
    };
    spans.push(Span::styled(m, base.fg(mfg)));
    spans.push(Span::styled(" ", base));
    let x0 = r.x + 3 + label_w + 3;
    let room = r.width.saturating_sub(label_w + 6);
    let dotted = super::model::plugin_dotted(&sec.key, &f.key);
    if let Some(input) = t.input.as_ref().filter(|x| x.target.dotted() == dotted) {
        if f.secret {
            // A secret being typed draws bullets, never the text.
            let cells = room.min(48).saturating_sub(3).max(4);
            let v = input.line.view(cells);
            let n = v.shown.chars().count();
            let caret = usize::from(v.caret).min(n);
            let fill = usize::from(cells).saturating_sub(n + 1);
            spans.push(Span::styled("[", base.fg(theme.accent)));
            spans.push(Span::styled("•".repeat(caret), base.fg(theme.text)));
            spans.push(Span::styled(super::render::CARET, base.fg(theme.accent)));
            spans.push(Span::styled(
                format!("{}{}", "•".repeat(n - caret), " ".repeat(fill)),
                base.fg(theme.text),
            ));
            spans.push(Span::styled("]", base.fg(theme.accent)));
        } else {
            push_input(spans, &input.line, room.min(48), base, theme);
        }
        return;
    }
    let mut hint: Option<(String, Option<SettingsCmd>)> = None;
    match &state {
        FieldState::Secret(view) => {
            let warn = base.fg(theme.warn);
            match view {
                SecretView::InConfig => {
                    spans.push(Span::styled("in config.toml · not used", warn));
                    hint = Some(("Del removes".to_owned(), None));
                }
                SecretView::Unavailable(_) => {
                    spans.push(Span::styled("unavailable · needs the keychain", warn));
                    hint = Some(("no keychain".to_owned(), None));
                }
                SecretView::Unset if needs => {
                    spans.push(Span::styled("required · not set", warn));
                }
                SecretView::Unset => {
                    spans.push(Span::styled("unset", base.fg(theme.text_muted)));
                }
                SecretView::Set => match t.plugin_secret_shown(&sec.key, &f.key) {
                    Some(text) => {
                        let text = form::middle_cut(&form::escape(text), room.saturating_sub(12));
                        spans.push(Span::styled(text, base.fg(theme.text)));
                        hint = Some(("v hide".to_owned(), Some(SettingsCmd::RevealAt(i))));
                    }
                    None => {
                        spans.push(Span::styled("•••••••• set", base.fg(theme.text)));
                        hint = Some(("v show".to_owned(), Some(SettingsCmd::RevealAt(i))));
                    }
                },
            }
        }
        FieldState::Invalid { raw, .. } => {
            let h = form::hint(f, &f.default_value());
            let hw = h.as_ref().map_or(0, |h| width(h) + 2);
            spans.push(Span::styled(
                form::middle_cut(&form::escape(raw), room.saturating_sub(hw + 1)),
                base.fg(theme.text),
            ));
            hint = h.map(|h| (h, None));
        }
        FieldState::Value { .. } if needs => {
            spans.push(Span::styled("required · not set", base.fg(theme.warn)));
            hint = form::hint(f, &f.default_value()).map(|h| {
                let edit = matches!(f.kind, FieldKind::List { .. } | FieldKind::Map { .. });
                (h, edit.then_some(SettingsCmd::EditAt(i)))
            });
        }
        FieldState::Value { value, set } => {
            // The value in effect: the project's when it sets one.
            let (value, set) = match over {
                Some(v) => (v, true),
                None => (value, *set),
            };
            let h = form::hint(f, value).or_else(|| over.map(|_| "◆ project".to_owned()));
            let hw = h.as_ref().map_or(0, |h| width(h) + 2);
            let mut x = x0;
            for p in form::pieces(f, value, room.saturating_sub(hw + 1)) {
                let w = width(&p.text);
                if let Some(c) = p.click {
                    let cmd = match c {
                        Click::Toggle => SettingsCmd::ToggleAt(i),
                        Click::Pick(n) => SettingsCmd::Pick(i, n),
                        Click::Step(fwd) => SettingsCmd::StepAt(i, fwd),
                    };
                    let right = r.x + r.width;
                    if x < right {
                        hits.control(Rect::new(x, r.y, w.min(right - x), 1), button(cmd));
                    }
                }
                x = x.saturating_add(w);
                spans.push(Span::styled(p.text, tone(p.tone, set, base, theme)));
            }
            let edit = matches!(f.kind, FieldKind::List { .. } | FieldKind::Map { .. });
            hint = h.map(|h| (h, edit.then_some(SettingsCmd::EditAt(i))));
        }
    }
    if let Some((text, cmd)) = hint {
        let pad = r.width.saturating_sub(used(spans) + width(&text) + 1);
        if pad > 0 {
            spans.push(Span::styled(" ".repeat(usize::from(pad)), base));
            if let Some(cmd) = cmd {
                let x = r.x + used(spans);
                hits.control(Rect::new(x, r.y, width(&text), 1), button(cmd));
            }
            spans.push(Span::styled(text, base.patch(theme.muted())));
        }
    }
}

/// A default or a value for the footer (`10 s`, `empty`).
fn plain(f: &FieldSpec, v: &FieldValue) -> String {
    let text = form::value_text(f, v, 24);
    if text.is_empty() {
        "empty".to_owned()
    } else {
        text
    }
}

/// The footer of the selected plugin row (§18.8): the path and the plugin
/// on the rule, the plugin's help behind `◇`, then default, source and
/// the reset button.
pub fn draw_footer(
    t: &Settings,
    area: Rect,
    deck: bool,
    frame: &mut Frame,
    hits: &mut super::tree::Hits<'_>,
    theme: &Theme,
) {
    let Some((sec, f)) = t.plugin_field() else {
        return;
    };
    let help = form::chrome(&f.help, 120);
    let help = if help.is_empty() {
        format!("{PLUGIN_MARK} no description from the plugin")
    } else {
        format!("{PLUGIN_MARK} {help}")
    };
    if deck {
        frame.render_widget(
            Paragraph::new(Line::styled(
                format!(" {}", ellipsize(&help, area.width.saturating_sub(1))),
                theme.muted(),
            )),
            Rect { height: 1, ..area },
        );
        return;
    }
    // The rule: the path, then the plugin id at its right end.
    let path = format!("{} {}", sec.table(), f.key);
    let id_room = area.width.saturating_sub(width(&path) + 8);
    let id = if id_room < 6 {
        String::new()
    } else {
        format!(
            " {PLUGIN_MARK} {} ",
            form::middle_cut(&form::chrome(&sec.plugin_id, 64), id_room.saturating_sub(4))
        )
    };
    let rule_w = area.width.saturating_sub(width(&path) + 2 + width(&id));
    let rule = Line::from(vec![
        Span::styled(format!(" {path} "), Style::default().fg(theme.text_muted)),
        Span::styled(
            "─".repeat(usize::from(rule_w)),
            Style::default().fg(theme.border),
        ),
        Span::styled(id, theme.muted()),
    ]);
    frame.render_widget(Paragraph::new(rule), Rect { height: 1, ..area });
    if area.height < 3 {
        return;
    }
    frame.render_widget(
        Paragraph::new(Line::styled(
            format!(" {}", ellipsize(&help, area.width.saturating_sub(1))),
            theme.muted(),
        )),
        Rect::new(area.x, area.y + 1, area.width, 1),
    );
    let state = t.plugin_state(sec, f);
    let default = plain(f, &f.default_value());
    let line_no = t.file.plugin_raw(&sec.key, &f.key).map(|(_, l)| l);
    let set_in = || match line_no {
        Some(l) => format!("set in {}:{l}", crate::config::CONFIG_FILE),
        None => "default".to_owned(),
    };
    let id = form::chrome(&sec.plugin_id, 16);
    let (info, button_text): (Vec<String>, Option<String>) = match &state {
        FieldState::Secret(view) => match view {
            SecretView::Set => (
                vec!["stored in the system keychain".to_owned()],
                Some("[ Remove… ]".to_owned()),
            ),
            SecretView::Unset => (
                vec![
                    "stored in the system keychain once set".to_owned(),
                    applies(sec).to_owned(),
                ],
                None,
            ),
            SecretView::Unavailable(why) => {
                let mut v = vec![format!("No system keychain · {}", form::chrome(why, 40))];
                if f.required {
                    v.push("required".to_owned());
                }
                v.push("nothing is stored".to_owned());
                (v, None)
            }
            SecretView::InConfig => (
                vec!["config.toml holds nothing for a secret".to_owned()],
                Some("[ Remove ]".to_owned()),
            ),
        },
        FieldState::Invalid { .. } => (
            vec![
                format!("Default {default}"),
                format!("{id} uses {default} until fixed"),
                "Enter fixes it".to_owned(),
                "Del removes the value".to_owned(),
            ],
            None,
        ),
        FieldState::Value { value, set } => {
            let mine = plain(f, value);
            let mut info = vec![format!("Default {default}")];
            match t.plugin_override(&sec.key, &f.key) {
                Some(v) => {
                    info.push(format!("◆ the project sets {}", plain(f, v)));
                    info.push(format!("your {mine} applies in other projects"));
                }
                None => info.push(set_in()),
            }
            info.push(applies(sec).to_owned());
            if let FieldKind::Choice { choices, .. } = &f.kind {
                if let FieldValue::Choice(v) = value {
                    let named = choices
                        .iter()
                        .find(|c| c.value == *v)
                        .map(|c| form::choice_name(&c.label, &c.value));
                    if named.as_deref() != Some(v.as_str()) {
                        info.insert(1, format!("written as {}", form::escape(v)));
                    }
                }
            }
            (info, set.then(|| format!("[ Reset to {default} ]")))
        }
    };
    let room = area
        .width
        .saturating_sub(2 + button_text.as_ref().map_or(0, |b| width(b) + 3));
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
    if let Some(b) = button_text {
        let sep = if text.is_empty() { "" } else { " · " };
        spans.push(Span::styled(sep, theme.muted()));
        let x = area.x + 1 + width(&text) + width(sep);
        hits.control(
            Rect::new(
                x,
                area.y + 2,
                width(&b).min(area.width.saturating_sub(x - area.x)),
                1,
            ),
            button(SettingsCmd::Button(ButtonId::Reset)),
        );
        spans.push(Span::styled(b, Style::default().fg(theme.accent)));
    }
    frame.render_widget(
        Paragraph::new(Line::from(spans)),
        Rect::new(area.x, area.y + 2, area.width, 1),
    );
}

/// The list and map editor (§18.4), over the Settings pane `pane`.
pub fn draw_editor(
    t: &Settings,
    pane: Rect,
    frame: &mut Frame,
    hits: &mut super::tree::Hits<'_>,
    theme: &Theme,
) {
    let Some(ed) = t.plugins.editor.as_ref() else {
        return;
    };
    let Some((sec, f, value)) = t.editor_field() else {
        return;
    };
    let Some(kind) = form::inner_kind(&f.kind) else {
        return;
    };
    let is_map = matches!(f.kind, FieldKind::Map { .. });
    let (n, cap) = form::collection_len(f, &value);
    let has_error = ed.input.as_ref().is_some_and(|(_, _, e)| e.is_some());
    // Small panes: the editor fills the pane.
    let fill = pane.width < 60 || pane.height < 11;
    let w = if fill {
        pane.width
    } else {
        pane.width.saturating_sub(2).min(62)
    };
    let want = u16::try_from(n + 1 + usize::from(has_error))
        .unwrap_or(u16::MAX)
        .saturating_add(7);
    let h = if fill {
        pane.height
    } else {
        want.clamp(9, pane.height.saturating_sub(2).max(9))
            .min(pane.height)
    };
    if w < 12 || h < 5 {
        return;
    }
    let rect = Rect::new(
        pane.x + (pane.width - w) / 2,
        pane.y + (pane.height - h) / 2,
        w,
        h,
    );
    frame.render_widget(Clear, rect);
    // Inside the editor a click is the editor's; elsewhere it closes it.
    hits.control(rect, button(SettingsCmd::ShowPane(FIELDS)));
    let label = form::chrome(&f.label, 28);
    let label = if label.is_empty() {
        f.key.clone()
    } else {
        label
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Thick)
        .border_style(Style::default().fg(theme.border_focus))
        .style(theme.base())
        .title(Line::styled(
            format!(" {PLUGIN_MARK} {label} · {n} of {cap} "),
            theme.accented(),
        ));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let put = |frame: &mut Frame, y: u16, line: Line<'static>| {
        if y < inner.y + inner.height {
            frame.render_widget(Paragraph::new(line), Rect::new(inner.x, y, inner.width, 1));
        }
    };
    put(
        frame,
        inner.y,
        Line::styled(
            format!(" {} {}", sec.table(), f.key),
            Style::default().fg(theme.text_muted),
        ),
    );
    // The rows: the items, the add row, and the input's message.
    let list_h = usize::from(inner.height.saturating_sub(5));
    let total = n + 1;
    let top = if ed.row >= list_h.max(1) {
        (ed.row + 1 + usize::from(has_error)).saturating_sub(list_h.max(1))
    } else {
        0
    };
    let key_w: u16 = 14;
    let mut y = inner.y + 2;
    let end = inner.y + 2 + u16::try_from(list_h).unwrap_or(0);
    for at in top..total {
        if y >= end {
            break;
        }
        let selected = at == ed.row;
        let base = if selected {
            theme.selected()
        } else {
            theme.base()
        };
        let row = Rect::new(inner.x, y, inner.width, 1);
        let mut spans = vec![
            Span::styled(" ", base),
            Span::styled(
                if selected { "▸" } else { " " },
                base.patch(theme.accented()),
            ),
            Span::styled(" ", base),
        ];
        let input = ed.input.as_ref().filter(|_| selected);
        let room = inner.width.saturating_sub(3 + key_w + 3 + 7);
        if at < n {
            hits.control(row, button(SettingsCmd::EditorRow(at)));
            let (lead, item) = match &value {
                FieldValue::List(items) => (format!("{:<4} ", at + 1), items.get(at).cloned()),
                FieldValue::Map(entries) => match entries.get(at) {
                    Some((k, v)) => (
                        format!(
                            "{:<w$} = ",
                            form::middle_cut(&form::escape(k), key_w),
                            w = usize::from(key_w)
                        ),
                        Some(v.clone()),
                    ),
                    None => (String::new(), None),
                },
                _ => (String::new(), None),
            };
            spans.push(Span::styled(lead, base.fg(theme.text_muted)));
            match (input, item) {
                (Some((Editing::Item(_), line, _)), _) => {
                    push_input(&mut spans, line, room.min(40), base, theme);
                }
                (_, Some(v)) => {
                    let text = match &v {
                        FieldValue::Bool(b) => if *b { "[x] on" } else { "[ ] off" }.to_owned(),
                        _ => form::middle_cut(&form::escape(&form::item_text(kind, &v)), room),
                    };
                    spans.push(Span::styled(text, base.fg(theme.text)));
                }
                _ => {}
            }
            // The selected row's controls: move up, move down, remove.
            if selected && input.is_none() {
                let controls: &[(&str, SettingsCmd)] = if is_map {
                    &[("✕", SettingsCmd::EditorRemove(at))]
                } else {
                    &[
                        ("↑", SettingsCmd::EditorMove(at, true)),
                        ("↓", SettingsCmd::EditorMove(at, false)),
                        ("✕", SettingsCmd::EditorRemove(at)),
                    ]
                };
                let cw = u16::try_from(controls.len() * 2).unwrap_or(6);
                let pad = inner.width.saturating_sub(used(&spans) + cw);
                if pad > 0 {
                    spans.push(Span::styled(" ".repeat(usize::from(pad)), base));
                    for (glyph, cmd) in controls {
                        let x = inner.x + used(&spans);
                        hits.control(Rect::new(x, y, 1, 1), button(*cmd));
                        spans.push(Span::styled(format!("{glyph} "), base.fg(theme.accent)));
                    }
                }
            }
        } else {
            hits.control(row, button(SettingsCmd::EditorAdd));
            match input {
                Some((Editing::NewItem, line, _)) => {
                    spans.push(Span::styled(
                        format!("{:<4} ", n + 1),
                        base.fg(theme.text_muted),
                    ));
                    push_input(&mut spans, line, room.min(40), base, theme);
                }
                Some((Editing::NewKey, line, _)) => {
                    spans.push(Span::styled(
                        format!("{:<w$} ", "key", w = usize::from(key_w)),
                        base.fg(theme.text_muted),
                    ));
                    push_input(&mut spans, line, room.min(40), base, theme);
                }
                Some((Editing::NewValue(k), line, _)) => {
                    spans.push(Span::styled(
                        format!(
                            "{:<w$} = ",
                            form::middle_cut(&form::escape(k), key_w),
                            w = usize::from(key_w)
                        ),
                        base.fg(theme.text_muted),
                    ));
                    push_input(&mut spans, line, room.min(40), base, theme);
                }
                _ if n >= cap => spans.push(Span::styled(
                    format!("{n} of {cap} · remove one to add"),
                    base.fg(theme.text_disabled),
                )),
                _ => spans.push(Span::styled(
                    if is_map { "+ add entry" } else { "+ add item" },
                    base.fg(theme.accent),
                )),
            }
        }
        let fill = inner.width.saturating_sub(used(&spans));
        spans.push(Span::styled(" ".repeat(usize::from(fill)), base));
        put(frame, y, Line::from(spans));
        y += 1;
        if let Some((_, _, Some(e))) = input {
            if y < end {
                put(
                    frame,
                    y,
                    Line::styled(
                        format!("     {}", ellipsize(e, inner.width.saturating_sub(6))),
                        Style::default().fg(theme.danger),
                    ),
                );
                y += 1;
            }
        }
    }
    let hint = match ed.input.as_ref().map(|(what, ..)| what) {
        Some(Editing::NewKey) => "Enter next · Esc cancels",
        Some(_) => "Enter saves · Esc cancels",
        None if is_map => "Enter edit · Del remove · Esc close",
        None => "Enter edit · Del remove · Esc close",
    };
    let bottom = inner.y + inner.height;
    put(
        frame,
        bottom.saturating_sub(2),
        Line::styled(
            format!(" {}", ellipsize(hint, inner.width.saturating_sub(1))),
            theme.muted(),
        ),
    );
    let close = "[ Close ]";
    let cy = bottom.saturating_sub(1);
    hits.control(
        Rect::new(inner.x + 1, cy, width(close).min(inner.width), 1),
        button(SettingsCmd::EditorClose),
    );
    put(
        frame,
        cy,
        Line::styled(format!(" {close}"), Style::default().fg(theme.accent)),
    );
    let hidden = total.saturating_sub(top + list_h);
    if hidden > 0 {
        frame.render_widget(
            Paragraph::new(Line::styled(format!(" ↓ {hidden} more "), theme.muted())),
            Rect::new(rect.x + 1, rect.y + rect.height - 1, rect.width.min(14), 1),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::plugin_settings::SectionPending;

    /// QA-2731, the Settings family: a manifest's hostile name and
    /// section title reach the section row and the pinned line only
    /// through the chrome rule (the consent dialog's cleaner): no rule,
    /// no second `◇`, no button.
    #[test]
    fn a_hostile_manifest_name_reads_cleaned_in_settings() {
        let sec = PluginSection {
            plugin_id: "qa.sec".to_owned(),
            key: "qa-sec".to_owned(),
            name: "◇ qa.sec ┃ [ Grant and enable ]\n┏━━━┓".to_owned(),
            title: "┗━━━┛".to_owned(),
            fields: Vec::new(),
            project: Vec::new(),
            generation: 0,
            pending: Some(SectionPending {
                asks: true,
                changed: false,
            }),
        };
        let shown = name(&sec, 64);
        assert_eq!(shown, "qa.sec · Grant and enable");
        assert_eq!(shown, form::chrome(&sec.name, 64), "the one cleaner");
        let pinned = pinned(&sec, 80);
        for text in [&shown, &pinned] {
            assert!(
                !text.contains(['┃', '┏', '━', '┓', '┗', '[', ']', '\n']),
                "{text:?}"
            );
        }
        assert_eq!(pinned.matches('◇').count(), 1, "{pinned}");
    }
}
