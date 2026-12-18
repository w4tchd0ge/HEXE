//! The `Toolbar` role (§10): one row of verbs, drawn from the toolbar
//! node's children. A `Button` is `[ Label ]` (the default look when it
//! offers a `Primary` action, `On` while `EXPANDED`, `text_disabled` while
//! `DISABLED`); a `ComboBox` is a chip (`group … ▾`, its parts toned); a
//! `Label` is a muted note. Each child records its rect in the layout map.
//!
//! How a child gives way is a layout hint ([`Hint`], keyed by node id,
//! never in the tree): its give-way rank (lowest goes first, `None` never
//! drops), shorter forms, right alignment, and a chip's text and tone. The
//! layout is a pure function of the width and the items ([`layout`]): left
//! ones from one cell in, right ones ending one cell from the right edge,
//! [`GAP`] cells between two, and a button sheds a shorter form or drops
//! whole until the row fits, never cut.

use std::collections::HashMap;

use hexe_core::tree::{ActionKind, NodeId, NodeState, Role};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use ratatui::Frame;

use super::{Actions, Part};
use crate::hit::HitMap;
use crate::theme::Theme;
use crate::tree::{Node, Tree};
use crate::ui::width;

/// Cells between two items.
pub const GAP: u16 = 2;

/// A chip's state colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tone {
    /// `text`.
    #[default]
    Normal,
    /// Something runs (`accent`).
    Busy,
    /// It cannot run (`danger`).
    Danger,
    /// Something to fix first (`warn`).
    Warn,
}

/// How one toolbar child gives way and what a chip shows (a layout hint).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Hint {
    /// Give-way rank: the lowest goes first; `None` never drops.
    pub drop: Option<u8>,
    /// Shorter forms, each with its give-way rank.
    pub shorter: Vec<(u8, String)>,
    /// Right-aligned.
    pub right: bool,
    /// The text drawn instead of the node's own (a chip's full form).
    pub text: Option<String>,
    /// A chip's state colour.
    pub tone: Tone,
    /// A spot (QA-1843): its action flips under the pointer (`[ Cast ]` /
    /// `[ Cancel ]`), so a double or middle press is swallowed
    /// ([`crate::dispatch::gesture`]).
    pub spot: bool,
}

/// The toolbar's hints, by node.
pub type Hints = HashMap<NodeId, Hint>;

/// One item [`layout`] places.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// Its widest form.
    pub label: String,
    /// Give-way rank (`None` never drops).
    pub drop: Option<u8>,
    /// Shorter forms with their ranks.
    pub shorter: Vec<(u8, String)>,
    /// Right-aligned.
    pub right: bool,
}

/// One kept item: where it starts (cells from the bar's left edge), its
/// index in the items and the label drawn.
pub type Placed = (u16, usize, String);

/// How a child is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    Default,
    Plain,
    On,
    Disabled,
    Chip(Tone),
    Note,
}

fn look(node: &Node, tone: Tone) -> Look {
    match node.role {
        Role::ComboBox => Look::Chip(tone),
        Role::Label => Look::Note,
        _ if node.state.contains(NodeState::DISABLED) => Look::Disabled,
        _ if node.state.contains(NodeState::EXPANDED) => Look::On,
        _ if node.actions.iter().any(|a| a.kind == ActionKind::Primary) => Look::Default,
        _ => Look::Plain,
    }
}

/// The text a child is drawn as.
fn text(node: &Node, hint: Option<&Hint>) -> String {
    if let Some(t) = hint.and_then(|h| h.text.clone()) {
        return t;
    }
    match node.role {
        Role::Button => format!("[ {} ]", node.label.text),
        _ => node.label.text.clone(),
    }
}

/// Draws toolbar `bar` of `tree` into the one-row `area` and records each
/// drawn child in the layout map.
#[allow(clippy::too_many_arguments)] // tree, node, side tables, frame
pub fn draw(
    tree: &Tree,
    bar: &Node,
    hints: &Hints,
    actions: Actions<'_>,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let row = Rect { height: 1, ..area };
    frame.render_widget(Block::default().style(theme.base()), row);
    hits.place(row, bar.id, Part::Body);
    let kids = tree.children(bar);
    let items: Vec<Item> = kids
        .iter()
        .map(|n| {
            let h = hints.get(&n.id);
            Item {
                label: text(n, h),
                drop: h.map_or(Some(0), |h| h.drop),
                shorter: h.map(|h| h.shorter.clone()).unwrap_or_default(),
                right: h.is_some_and(|h| h.right),
            }
        })
        .collect();
    for (x, i, label) in layout(row.width, &items) {
        let Some(n) = kids.get(i) else { continue };
        let w = width(&label).min(row.width.saturating_sub(x));
        if w == 0 {
            continue;
        }
        let rect = Rect::new(row.x.saturating_add(x), row.y, w, 1);
        let tone = hints.get(&n.id).map(|h| h.tone).unwrap_or_default();
        let line = match look(n, tone) {
            Look::Chip(tone) => chip_spans(&label, tone, theme),
            look => {
                let style = match look {
                    Look::Default => theme.button(false, true),
                    Look::On => theme
                        .button(false, false)
                        .add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
                    Look::Disabled => Style::default().fg(theme.text_disabled),
                    Look::Note => theme.muted(),
                    _ => theme.button(false, false),
                };
                Line::from(Span::styled(label.clone(), style))
            }
        };
        frame.render_widget(Paragraph::new(line), rect);
        // Mouse → node (ST3, §9): the press runs what the node offers.
        let spot = hints.get(&n.id).is_some_and(|h| h.spot);
        let gesture = crate::dispatch::gesture(n, actions, spot);
        hits.place_node(rect, n.id, Part::Body, gesture);
    }
}

/// Where each kept button starts in a bar `width_cells` wide: by rank, a
/// button sheds a shorter form or drops until the row fits (left ones from
/// one cell in, right ones ending one cell from the right edge, at least
/// [`GAP`] between the two groups). Pure; never cuts a button.
pub fn layout(width_cells: u16, buttons: &[Item]) -> Vec<Placed> {
    // Per button: its current label (None = dropped) and the next shorter
    // form it can take.
    let mut labels: Vec<Option<String>> = buttons.iter().map(|b| Some(b.label.clone())).collect();
    let mut step: Vec<usize> = vec![0; buttons.len()];
    let need = |labels: &[Option<String>]| -> u32 {
        let (mut left, mut right) = (0u32, 0u32);
        let (mut nl, mut nr) = (0u32, 0u32);
        for (b, l) in buttons.iter().zip(labels) {
            let Some(l) = l else { continue };
            let w = u32::from(width(l));
            if b.right {
                right += w;
                nr += 1;
            } else {
                left += w;
                nl += 1;
            }
        }
        let gaps = u32::from(GAP) * (nl.saturating_sub(1) + nr.saturating_sub(1));
        let between = if nl > 0 && nr > 0 { u32::from(GAP) } else { 0 };
        // One cell in from each edge.
        left + right + gaps + between + 2
    };
    while need(&labels) > u32::from(width_cells) {
        // The cheapest next step: a shorter form, else a drop.
        let victim = buttons
            .iter()
            .enumerate()
            .filter(|(i, _)| labels.get(*i).is_some_and(Option::is_some))
            .filter_map(|(i, b)| {
                let k = step.get(i).copied().unwrap_or(0);
                match b.shorter.get(k) {
                    Some((r, _)) if b.drop.is_none_or(|d| *r < d) => Some((*r, i, true)),
                    _ => b.drop.map(|d| (d, i, false)),
                }
            })
            .min();
        let Some((_, i, shorten)) = victim else {
            break;
        };
        if shorten {
            let k = step.get(i).copied().unwrap_or(0);
            if let (Some(slot), Some((_, l))) = (labels.get_mut(i), buttons[i].shorter.get(k)) {
                *slot = Some(l.clone());
            }
            if let Some(s) = step.get_mut(i) {
                *s += 1;
            }
        } else if let Some(slot) = labels.get_mut(i) {
            *slot = None;
        }
    }
    let mut out = Vec::with_capacity(buttons.len());
    let mut x = 1u16;
    for (i, b) in buttons.iter().enumerate() {
        let Some(Some(l)) = labels.get(i).filter(|_| !b.right) else {
            continue;
        };
        out.push((x, i, l.clone()));
        x = x.saturating_add(width(l)).saturating_add(GAP);
    }
    let mut rx = width_cells.saturating_sub(1);
    let mut right: Vec<Placed> = Vec::new();
    for (i, b) in buttons.iter().enumerate().rev() {
        let Some(Some(l)) = labels.get(i).filter(|_| b.right) else {
            continue;
        };
        rx = rx.saturating_sub(width(l));
        right.push((rx, i, l.clone()));
        rx = rx.saturating_sub(GAP);
    }
    right.reverse();
    out.extend(right);
    out
}

/// The chip's spans: `group` and punctuation muted, values `text`, the
/// state in its tone, `▾` muted (brief §7).
fn chip_spans(label: &str, tone: Tone, theme: &Theme) -> Line<'static> {
    let muted = theme.muted();
    let text = Style::default().fg(theme.text);
    let state = match tone {
        Tone::Normal => text,
        Tone::Busy => Style::default().fg(theme.accent),
        Tone::Danger => Style::default().fg(theme.danger),
        Tone::Warn => Style::default().fg(theme.warn),
    };
    let body = label.strip_suffix(" ▾").unwrap_or(label);
    let mut spans = Vec::new();
    for (k, part) in body.split(" · ").enumerate() {
        if k > 0 {
            spans.push(Span::styled(" · ", muted));
        }
        match k {
            0 => match part.strip_prefix("group ") {
                Some(name) => {
                    spans.push(Span::styled("group ", muted));
                    spans.push(Span::styled(name.to_owned(), text));
                }
                None => spans.push(Span::styled(part.to_owned(), text)),
            },
            1 => spans.push(Span::styled(part.to_owned(), text)),
            _ => spans.push(Span::styled(part.to_owned(), state)),
        }
    }
    spans.push(Span::styled(" ▾", muted));
    Line::from(spans)
}
