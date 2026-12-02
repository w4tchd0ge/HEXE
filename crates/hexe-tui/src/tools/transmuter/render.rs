//! Drawing Transmuter: the panel stack, each panel's bar and editor, the
//! `▲` / `▼` rows and the in-panel teaching text. Pure: reads state,
//! writes the frame and hit regions, and notes editor and bar geometry in
//! the hit map (handed back through `ToolView::on_layout`).

use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::Frame;

use super::actions::{PanelCmd, PanelView, Picker, TransmuterCmd};
use super::recipe::cmd::RecipeCmd;
use super::recipe::RecipeView;
use super::{size_label, window, Panel, State, Transmuter, TxView, Window, SLOT_BAR, SLOT_BODY};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::tools::tab::TabId;
use crate::tools::{fill_marked, pane_block_marked, RenderCx, ToolView};
use crate::ui::{ellipsize, width};

/// The `✕` in an output's title (removes the transform that made it).
const REMOVE: &str = " ✕ ";

/// Where the panels go in the tool area.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackLayout {
    /// `(panel, rect)` for the panels on screen, top to bottom.
    pub panels: Vec<(usize, Rect)>,
    /// The `▲ n more above` row, when panels are scrolled out above.
    pub above: Option<Rect>,
    /// The `▼ n more below` row, when panels are scrolled out below.
    pub below: Option<Rect>,
    /// Which panels are shown.
    pub window: Window,
}

/// Lays the panels out in `area`.
pub fn layout(d: &Transmuter, area: Rect) -> StackLayout {
    let n = d.panels.len();
    let w = window(n, d.focus(), d.top, area.height);
    let mut body = area;
    let (mut above, mut below) = (None, None);
    // A row only for an arrow that is drawn; the panels get the rest.
    if w.scrolls && w.start > 0 && body.height >= 1 {
        above = Some(Rect { height: 1, ..body });
        body = Rect {
            y: body.y.saturating_add(1),
            height: body.height - 1,
            ..body
        };
    }
    if w.scrolls && w.start + w.count < n && body.height >= 1 {
        below = Some(Rect {
            y: body.bottom().saturating_sub(1),
            height: 1,
            ..body
        });
        body.height -= 1;
    }
    let rects = Layout::vertical(vec![Constraint::Fill(1); w.count.max(1)]).split(body);
    let panels = (w.start..w.start + w.count)
        .zip(rects.iter().copied())
        .collect();
    StackLayout {
        panels,
        above,
        below,
        window: w,
    }
}

/// One control in a panel's bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarItem {
    /// Offset from the bar's left edge.
    pub x: u16,
    /// What it says (padded with a space each side).
    pub text: String,
    /// What a click runs.
    pub action: PanelCmd,
    /// The chip of the current view.
    pub active: bool,
}

/// The bar of `panel` in `width` cells: view chips, then the pickers and
/// Smart decode (short labels when the long ones do not fit; whatever
/// still does not fit is left out, rightmost first).
pub fn bar_items(panel: &Panel, cells: u16) -> Vec<BarItem> {
    let views: Vec<(String, PanelCmd, bool)> = PanelView::ALL
        .into_iter()
        .filter(|v| *v != PanelView::Jwt || panel.has_jwt())
        .map(|v| {
            (
                format!(" {} ", v.label()),
                PanelCmd::View(v),
                panel.view() == v,
            )
        })
        .collect();
    let long: Vec<(String, PanelCmd, bool)> = Picker::ALL
        .into_iter()
        .map(|p| (format!(" {} ▾ ", p.label()), PanelCmd::Picker(p), false))
        .chain([(" Smart decode ".to_owned(), PanelCmd::Smart, false)])
        .collect();
    let short: Vec<(String, PanelCmd, bool)> = Picker::ALL
        .into_iter()
        .map(|p| {
            let word = p.label().split(' ').next().unwrap_or_default();
            (format!(" {word} ▾ "), PanelCmd::Picker(p), false)
        })
        .chain([(" Smart ".to_owned(), PanelCmd::Smart, false)])
        .collect();
    let total =
        |v: &[(String, PanelCmd, bool)]| -> u16 { v.iter().map(|(t, _, _)| width(t)).sum::<u16>() };
    // One cell between the chips and the pickers.
    let room = cells.saturating_sub(total(&views)).saturating_sub(1);
    let pickers = if total(&long) <= room { long } else { short };
    let chips = views.len();
    let mut out = Vec::new();
    let mut x = 0u16;
    for (i, (text, action, active)) in views.into_iter().chain(pickers).enumerate() {
        if i == chips {
            x = x.saturating_add(1);
        }
        let w = width(&text);
        if x.saturating_add(w) > cells {
            break;
        }
        out.push(BarItem {
            x,
            text,
            action,
            active,
        });
        x = x.saturating_add(w);
    }
    out
}

/// The panel's title: `Output 2 · Base64 decode · 12 B`, plus its state.
fn title(d: &Transmuter, i: usize, p: &Panel) -> String {
    let name = d.panes.specs().get(i).map_or("Output", |s| s.title);
    let made_by = i
        .checked_sub(1)
        .and_then(|k| d.panels.get(k))
        .and_then(Panel::transform);
    let mut parts = vec![name.to_owned()];
    match (p.state(), made_by) {
        (State::Failed(_), Some(t)) => parts.push(format!("✗ {}", t.title())),
        (_, Some(t)) => parts.push(t.title().to_owned()),
        _ => {}
    }
    match p.state() {
        State::Pending => parts.push("working…".to_owned()),
        // An empty Input says so in its body; `0 B` is only a result.
        State::Ready if i == 0 && p.bytes().is_empty() => {}
        State::Ready => parts.push(size_label(p.bytes().len())),
        State::Failed(_) | State::Blocked => {}
    }
    if p.view() == PanelView::Jwt {
        parts.push("JWT".to_owned());
    }
    parts.join(" · ")
}

/// Teaching text drawn over an empty panel, if any: headline, then lines.
fn empty_text(d: &Transmuter, i: usize, p: &Panel) -> Option<(Style, Vec<String>)> {
    if !p.bytes().is_empty() || p.view() == PanelView::Jwt {
        return None;
    }
    let lines = match p.state() {
        State::Failed(reason) => {
            return Some((
                Style::default().add_modifier(Modifier::BOLD),
                vec![
                    "This transform failed".to_owned(),
                    reason.clone(),
                    "Pick another one in the panel above".to_owned(),
                ],
            ))
        }
        State::Blocked => vec![
            "Waiting for the step above".to_owned(),
            "A transform further up failed".to_owned(),
        ],
        State::Pending => {
            let above = i
                .checked_sub(1)
                .and_then(|k| d.panels.get(k))
                .map_or(0, |a| a.bytes().len());
            vec![format!("Working on {}", size_label(above))]
        }
        State::Ready if i == 0 => d
            .panes
            .specs()
            .first()
            .map(|s| s.empty.iter().map(|l| (*l).to_owned()).collect())
            .unwrap_or_default(),
        State::Ready => vec![
            "Empty result".to_owned(),
            "The transform produced no bytes".to_owned(),
        ],
    };
    Some((Style::default(), lines))
}

/// The area under the tool's first row (the strip, or the lens context
/// line's row the app hands over too, `LensData::strip_row`).
pub fn body(area: Rect) -> Rect {
    Rect {
        y: area.y.saturating_add(1),
        height: area.height.saturating_sub(1),
        ..area
    }
}

/// What the recipe bar shows (the lens context line, the classic strip).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecipeBar {
    /// `prefs-dark •`, `Untitled •`, `uid-sign • key in file`.
    pub name: String,
    /// State chips: text, `warn`, the action a click runs.
    pub states: Vec<(String, bool, Action)>,
}

fn rc(c: RecipeCmd) -> Action {
    Action::Transmuter(TransmuterCmd::Recipe(c))
}

/// The recipe bar of `v` (§1.1): the name (≤ 24 cells), `•` when unsaved,
/// `key in file`, then `N to fill in`, `auto-bake off` and the payload
/// chip.
pub fn recipe_bar(v: &RecipeView) -> RecipeBar {
    let r = v.recipe();
    let mut name = ellipsize(&r.name, 24);
    if v.dirty() {
        name.push_str(" •");
    }
    if v.saved_file().is_some() && super::recipe::secret_count(r) > 0 {
        name.push_str(" key in file");
    }
    let mut states = Vec::new();
    let fill = v.problems().to_fill();
    if fill > 0 {
        states.push((format!("{fill} to fill in"), true, rc(RecipeCmd::NextError)));
    }
    if !v.auto_bake() {
        states.push(("auto-bake off".to_owned(), true, rc(RecipeCmd::AutoBake)));
    }
    if !r.operations.is_empty() {
        let refused = v.problems().refused.len();
        if refused == 0 {
            states.push(("payload-safe".to_owned(), false, rc(RecipeCmd::NextRefused)));
        } else {
            states.push((
                format!("not for payloads · {refused}"),
                true,
                rc(RecipeCmd::NextRefused),
            ));
        }
    }
    RecipeBar { name, states }
}

/// Draws the tool: the classic strip (row 0; the lens context line takes
/// that row), then the view shown.
pub fn render_tool(
    d: &Transmuter,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    if area.height < 2 {
        return;
    }
    if !cx.theme.shell.is_lens() {
        render_strip(d, Rect { height: 1, ..area }, frame, hits, cx);
    }
    let body = body(area);
    match d.view {
        TxView::Recipe => super::recipe::render_view(&d.recipe, index, body, frame, hits, cx),
        TxView::Panels => render(d, index, body, frame, hits, cx),
    }
}

/// The classic sub-tab strip: `Panels  Recipe`, and in the recipe view the
/// recipe bar right of the tabs (same give-way as the context line:
/// buttons first, then the payload chip; the name and the state chips
/// stay).
fn render_strip(d: &Transmuter, area: Rect, frame: &mut Frame, hits: &mut HitMap, cx: &RenderCx) {
    let theme = cx.theme;
    let mut x = area.x;
    for (label, view, cmd) in [
        (" Panels ", TxView::Panels, TransmuterCmd::ShowPanels),
        (" Recipe ", TxView::Recipe, TransmuterCmd::ShowRecipe),
    ] {
        let w = width(label).min(area.right().saturating_sub(x));
        if w == 0 {
            break;
        }
        let style = if d.view == view {
            theme.active_subtab()
        } else {
            theme.muted()
        };
        let r = Rect::new(x, area.y, w, 1);
        frame.render_widget(Paragraph::new(Span::styled(label, style)), r);
        hits.push(r, HitTarget::Button(Box::new(Action::Transmuter(cmd))));
        x = x.saturating_add(w);
    }
    if d.view != TxView::Recipe {
        return;
    }
    let bar = recipe_bar(&d.recipe);
    let start = x.saturating_add(2);
    let end = area.right().saturating_sub(1);
    let room = end.saturating_sub(start);
    let buttons = [
        ("Open…", RecipeCmd::Open),
        ("Save", RecipeCmd::Save),
        ("Share…", RecipeCmd::Share),
    ];
    // Give-way: Share…, Open…, Save, then the payload chip.
    let name_w = width(&bar.name);
    let states_w = |n: usize| -> u16 {
        bar.states
            .iter()
            .take(n)
            .map(|(t, _, _)| width(t) + 2)
            .sum()
    };
    let mut n_states = bar.states.len();
    let mut keep = [true, true, true];
    let buttons_w = |keep: &[bool; 3]| -> u16 {
        buttons
            .iter()
            .zip(keep)
            .filter(|(_, k)| **k)
            .map(|((t, _), _)| width(t) + 2)
            .sum()
    };
    for drop in [2usize, 0, 1] {
        if name_w + 2 + states_w(n_states) + buttons_w(&keep) <= room {
            break;
        }
        keep[drop] = false;
    }
    while n_states > 0
        && name_w + 2 + states_w(n_states) + buttons_w(&keep) > room
        && bar
            .states
            .get(n_states - 1)
            .is_some_and(|(t, _, _)| t.starts_with("payload") || t.starts_with("not for"))
    {
        n_states -= 1;
    }
    let name = ellipsize(&bar.name, room);
    let nr = Rect::new(start, area.y, width(&name), 1);
    let dirty = d.recipe.dirty();
    let name_style = if d.recipe.recipe().name == hexe_core::recipe::UNTITLED {
        theme.muted()
    } else {
        Style::default().fg(theme.text).add_modifier(Modifier::BOLD)
    };
    let mut spans = Vec::new();
    match name.split_once(" •") {
        Some((n, rest)) if dirty => {
            spans.push(Span::styled(n.to_owned(), name_style));
            spans.push(Span::styled(
                " •".to_owned(),
                Style::default().fg(theme.warn),
            ));
            spans.push(Span::styled(rest.to_owned(), theme.muted()));
        }
        _ => spans.push(Span::styled(name.clone(), name_style)),
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), nr);
    hits.push(nr, HitTarget::Button(Box::new(rc(RecipeCmd::Details))));
    // Right-aligned: states, then buttons.
    let mut right: Vec<(String, Style, Action)> = bar
        .states
        .iter()
        .take(n_states)
        .map(|(t, warn, a)| {
            (
                t.clone(),
                if *warn {
                    Style::default().fg(theme.warn)
                } else {
                    theme.muted()
                },
                a.clone(),
            )
        })
        .collect();
    for ((label, c), k) in buttons.iter().zip(keep) {
        if k {
            right.push((
                (*label).to_owned(),
                Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
                rc(*c),
            ));
        }
    }
    let total: u16 = right.iter().map(|(t, _, _)| width(t) + 2).sum();
    let mut rx = end.saturating_sub(total.saturating_sub(2));
    if rx < nr.right() + 1 {
        return;
    }
    for (t, style, a) in right {
        let w = width(&t);
        let r = Rect::new(rx, area.y, w, 1);
        frame.render_widget(Paragraph::new(Span::styled(t, style)), r);
        hits.push(r, HitTarget::Button(Box::new(a)));
        rx = rx.saturating_add(w + 2);
    }
}

/// Draws Transmuter's panels view into `area`.
pub fn render(
    d: &Transmuter,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    hits.note(index, SLOT_BODY, LayoutNote::Area(area));
    if area.height < 3 || area.width < 10 {
        return;
    }
    let theme = cx.theme;
    let stack = layout(d, area);
    let chain = d.pane_chain(0);
    for (i, rect) in &stack.panels {
        let (i, rect) = (*i, *rect);
        let Some(p) = d.panels.get(i) else {
            continue;
        };
        let focused = cx.show_focus && d.focus() == i;
        let title_room = rect.width.saturating_sub(6 + width(REMOVE));
        let title = ellipsize(&title(d, i, p), title_room);
        // Lens (QA-2103, shell.md L9): the focused editor's status is in
        // the status line, an unfocused panel's caveat the `!` on its rule.
        let status = p.editor().status();
        let caveat = crate::tools::border::has_caveat(&status, &[]);
        let block = pane_block_marked(&title, focused, caveat, theme);
        let inner = block.inner(rect);
        frame.render_widget(block, rect);
        if theme.shell.is_lens() {
            crate::tools::border::editor_status(
                &status,
                None,
                focused,
                rect,
                frame.buffer_mut(),
                hits,
                theme,
            );
        }
        hits.push(
            rect,
            HitTarget::Pane {
                tool: index,
                pane: i,
            },
        );
        if inner.height == 0 || inner.width < 2 {
            continue;
        }
        // The ✕ removes the transform that made this output.
        if i > 0 && rect.width > width(REMOVE) + 4 {
            let w = width(REMOVE);
            let x = rect.right().saturating_sub(w + 1);
            let r = Rect::new(x, rect.y, w, 1);
            frame.render_widget(Paragraph::new(Span::styled(REMOVE, theme.muted())), r);
            hits.push(
                r,
                HitTarget::ReleaseButton(Box::new(Action::Transmuter(TransmuterCmd::On {
                    panel: u8::try_from(i).unwrap_or(u8::MAX),
                    cmd: PanelCmd::Remove,
                }))),
            );
        }
        // Bar: chips pad their labels by a cell, so their text starts in
        // the body text's column (UX review 8.2 #5).
        let bar = Rect {
            width: inner.width.saturating_sub(1),
            height: 1,
            ..inner
        };
        hits.note(index, SLOT_BAR + i, LayoutNote::Area(bar));
        for item in bar_items(p, bar.width) {
            let style = if item.active {
                theme.selected().add_modifier(Modifier::BOLD)
            } else if matches!(item.action, PanelCmd::View(_)) {
                theme.muted()
            } else {
                Style::default().fg(theme.text).add_modifier(Modifier::BOLD)
            };
            let w = width(&item.text);
            let r = Rect::new(bar.x.saturating_add(item.x), bar.y, w, 1);
            frame.render_widget(Paragraph::new(Span::styled(item.text, style)), r);
            hits.push(
                r,
                HitTarget::Button(Box::new(Action::Transmuter(TransmuterCmd::On {
                    panel: u8::try_from(i).unwrap_or(u8::MAX),
                    cmd: item.action,
                }))),
            );
        }
        if inner.height < 2 {
            continue;
        }
        // One cell of padding off the left border (the editor's own
        // geometry, and so its hit-testing, starts after it).
        let ed_area = Rect {
            x: inner.x.saturating_add(1),
            y: inner.y.saturating_add(1),
            width: inner.width - 1,
            height: inner.height - 1,
        };
        let view = p
            .editor()
            .render(ed_area, frame.buffer_mut(), theme, focused);
        if focused {
            if let Some(c) = view.cursor {
                frame.set_cursor_position(c);
            }
        }
        hits.note(index, i, LayoutNote::Editor(view));
        if let Some((head_style, lines)) = empty_text(d, i, p) {
            let lines: Vec<Line> = lines
                .iter()
                .enumerate()
                .map(|(n, l)| {
                    let filled = fill_marked(l, &chain, &cx.labels, &cx.values);
                    let style = if n == 0 {
                        Style::default()
                            .fg(if matches!(p.state(), State::Failed(_)) {
                                theme.danger
                            } else {
                                theme.text
                            })
                            .add_modifier(Modifier::BOLD)
                            .patch(head_style)
                    } else {
                        theme.muted()
                    };
                    filled.line(style, theme)
                })
                .collect();
            let text_area = Rect {
                x: ed_area.x.saturating_add(1),
                width: ed_area.width.saturating_sub(2),
                y: ed_area
                    .y
                    .saturating_add(ed_area.height.saturating_sub(3) / 2),
                height: ed_area
                    .height
                    .saturating_sub(ed_area.height.saturating_sub(3) / 2),
            };
            frame.render_widget(
                Paragraph::new(lines)
                    .alignment(Alignment::Center)
                    .wrap(Wrap { trim: true }),
                text_area,
            );
        }
    }
    let n = d.panels.len();
    let w = stack.window;
    for (row, text, panel) in [
        (
            stack.above,
            format!("▲ {} more above", w.start),
            w.start.checked_sub(1),
        ),
        (
            stack.below,
            format!("▼ {} more below", n.saturating_sub(w.start + w.count)),
            Some(w.start + w.count),
        ),
    ] {
        let (Some(row), Some(panel)) = (row, panel) else {
            continue;
        };
        let text = format!(" {text} ");
        let r = Rect {
            width: width(&text).min(row.width),
            ..row
        };
        frame.render_widget(
            Paragraph::new(Span::styled(
                text,
                theme.muted().add_modifier(Modifier::BOLD),
            )),
            r,
        );
        hits.push(
            r,
            HitTarget::Button(Box::new(Action::Transmuter(TransmuterCmd::On {
                panel: u8::try_from(panel).unwrap_or(u8::MAX),
                cmd: PanelCmd::Focus,
            }))),
        );
    }
}
