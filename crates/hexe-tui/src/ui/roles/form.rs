//! A form `Dialog` (§10, QA-2777): a modal box over a dimmed area, titled
//! with the dialog node's label, whose descendants are placed one row each
//! by the lens's layout ([`Form`]: a rect and a [`Look`] per node, layout
//! hints keyed by [`NodeId`], never in the tree). The roles it draws:
//!
//! - `Field` — a labelled value ([`super::field`]);
//! - `Toolbar` — its `Button`s left to right, [`GAP`] cells apart, after
//!   an optional muted lead: the one offering a `Primary` action is the
//!   default, a `FOCUSED` one bold and underlined, a `DISABLED` one in
//!   `text_disabled`; each runs its action on release;
//! - a `List` laid out as a strip: its items on one row, ` › ` between
//!   them, a placeholder when it has none;
//! - `MultilineTextInput` — a row with its label, the editor of its payload
//!   under it (K10);
//! - any other node (`Paragraph`, `Status`, `Alert`, `ListItem`,
//!   `ListBoxOption`): one row of toned text after an optional cue column
//!   (`▸` focused, `›` selected); a press runs its `Primary` action.
//!
//! What a row says beyond its node's text (padding, fitted cuts, the
//! columns a row lines up) is the layout's [`Piece`]s; the node is the
//! meaning, the layout only where and how wide. Clicks on the dimmed area
//! are swallowed.

use std::collections::HashMap;

use hexe_core::tree::{ActionKind, NodeId, NodeState, Role};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use ratatui::Frame;

use super::{field, Actions, Paint, PaintItem, Part};
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::theme::Theme;
use crate::tools::tab::TabId;
use crate::tree::{Node, Tree};
use crate::ui::width;

/// Cells between two buttons of a button row.
pub const GAP: u16 = 2;

/// How a piece of a row is coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// No style of its own (padding).
    Plain,
    /// `text`.
    Text,
    /// `text`, bold (a chosen or selected value).
    Strong,
    /// `text_muted`.
    Muted,
    /// `ok`.
    Ok,
    /// `warn`.
    Warn,
    /// `danger`.
    Danger,
    /// The selection colours (a picked list row).
    Selected,
}

impl Tone {
    /// The style of this tone in `theme`.
    pub fn style(self, theme: &Theme) -> Style {
        match self {
            Self::Plain => Style::default(),
            Self::Text => Style::default().fg(theme.text),
            Self::Strong => Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
            Self::Muted => theme.muted(),
            Self::Ok => Style::default().fg(theme.ok),
            Self::Warn => Style::default().fg(theme.warn),
            Self::Danger => Style::default().fg(theme.danger),
            Self::Selected => theme.on_selection(Style::default().fg(theme.selection_fg)),
        }
    }
}

/// A run of fitted text in one tone.
pub type Piece = (String, Tone);

/// A row's cue column (two cells before its text).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cue {
    /// Blank.
    Blank,
    /// `▸`: the row has focus.
    Focus,
    /// `›`: the row is selected, focus is elsewhere.
    Selected,
}

impl Cue {
    /// `▸` when `on`, else blank.
    pub fn focus(on: bool) -> Self {
        if on {
            Self::Focus
        } else {
            Self::Blank
        }
    }

    /// The cue as a span.
    pub fn span(self, theme: &Theme) -> Span<'static> {
        let text = match self {
            Self::Blank => "  ",
            Self::Focus => "▸ ",
            Self::Selected => "› ",
        };
        Span::styled(
            text,
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        )
    }
}

/// How one placed node is drawn (a layout hint).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Look {
    /// A row of text: an optional cue column, then the pieces (the node's
    /// label in its role's tone when there are none).
    Row {
        /// The cue column.
        cue: Option<Cue>,
        /// The fitted text.
        pieces: Vec<Piece>,
    },
    /// A `Field` ([`field::Look`]).
    Field(field::Look),
    /// A `Toolbar`'s buttons, after `lead` (muted, one cell before them).
    Buttons {
        /// Text before the buttons (empty for none).
        lead: String,
    },
    /// A `List` on one row, ` › ` between its items; `placeholder` (muted,
    /// in `width - 1` cells) when it has none.
    Strip {
        /// What an empty strip says.
        placeholder: String,
    },
    /// Text over several rows, one per line (a reason too long for one).
    Lines(Vec<Vec<Piece>>),
    /// A `MultilineTextInput`: a row with its label and `caption`, under it
    /// the editor of its payload.
    Editor(EditorLook),
}

/// How a `MultilineTextInput` is laid out and where its input goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorLook {
    /// The tab the pointer's gestures go to, as on any pane.
    pub tool: TabId,
    /// The number of the pane there.
    pub pane: usize,
    /// The slot of the editor's layout note.
    pub slot: usize,
    /// The label is padded to this many cells.
    pub label_w: u16,
    /// What stands beside the label.
    pub caption: String,
}

/// Cells before an editor's text: the cue column and an indent.
const EDITOR_INDENT: u16 = 4;

/// Where one node goes and how it looks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    /// Its rect (one row, but for [`Look::Lines`] and [`Look::Editor`]).
    pub rect: Rect,
    /// How it is drawn.
    pub look: Look,
}

/// A form dialog's layout: the box and its placed nodes. A node without a
/// slot is not drawn (it did not fit).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Form {
    /// The dialog box (border included).
    pub rect: Rect,
    /// The placed nodes.
    pub slots: HashMap<NodeId, Slot>,
}

impl Form {
    /// Places `id` at `rect` with `look`.
    pub fn put(&mut self, id: NodeId, rect: Rect, look: Look) {
        self.slots.insert(id, Slot { rect, look });
    }

    /// The box's inner area (inside the border).
    pub fn inner(&self) -> Rect {
        Block::default().borders(Borders::ALL).inner(self.rect)
    }
}

/// Draws form dialog `node` of `tree` laid out by `form` over `area`.
#[allow(clippy::too_many_arguments)] // the role renderer's inputs
pub fn draw(
    tree: &Tree,
    node: &Node,
    form: &Form,
    actions: &Actions<'_>,
    paint: &Paint<'_>,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    frame
        .buffer_mut()
        .set_style(area, Style::default().fg(theme.border));
    hits.push(area, HitTarget::Backdrop);
    let rect = form.rect;
    frame.render_widget(Clear, rect);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Thick)
        .border_style(Style::default().fg(theme.border_focus))
        .title(Span::styled(
            format!(" {} ", node.label.text),
            theme.accented(),
        ))
        .style(Style::default().bg(theme.surface).fg(theme.text));
    frame.render_widget(block, rect);
    hits.push(rect, HitTarget::Overlay);
    hits.place(rect, node.id, Part::Body);
    descend(tree, node, form, actions, paint, frame, hits, theme);
}

/// Draws the placed descendants of `node` in tree order.
#[allow(clippy::too_many_arguments)] // the role renderer's inputs
fn descend(
    tree: &Tree,
    node: &Node,
    form: &Form,
    actions: &Actions<'_>,
    paint: &Paint<'_>,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    for k in tree.children(node) {
        match form.slots.get(&k.id) {
            Some(Slot {
                rect,
                look: Look::Field(look),
            }) => field::draw(k, look, actions, paint, *rect, frame, hits, theme),
            Some(Slot {
                rect,
                look: Look::Buttons { lead },
            }) => {
                buttons(tree, k, lead, actions, *rect, frame, hits, theme);
                continue;
            }
            Some(Slot {
                rect,
                look: Look::Strip { placeholder },
            }) => {
                strip(tree, k, placeholder, actions, *rect, frame, hits, theme);
                continue;
            }
            Some(Slot {
                rect,
                look: Look::Row { cue, pieces },
            }) => row(k, *cue, pieces, actions, *rect, frame, hits, theme),
            Some(Slot {
                rect,
                look: Look::Lines(rows),
            }) => {
                let lines: Vec<Line> = rows.iter().map(|r| toned(r, theme)).collect();
                frame.render_widget(Paragraph::new(lines), *rect);
                hits.place(*rect, k.id, Part::Body);
            }
            Some(Slot {
                rect,
                look: Look::Editor(look),
            }) => editor(k, look, paint, *rect, frame, hits, theme),
            None => {}
        }
        descend(tree, k, form, actions, paint, frame, hits, theme);
    }
}

/// What a press on `node` runs: its `Primary` action as the tree resolves
/// it (the dispatcher's gesture), else nothing.
fn press(node: &Node, actions: &Actions<'_>) -> Option<HitTarget> {
    crate::dispatch::gesture(node, *actions, false)
}

/// `pieces` in their tones.
fn toned(pieces: &[Piece], theme: &Theme) -> Line<'static> {
    let span = |(t, tone): &Piece| Span::styled(t.clone(), tone.style(theme));
    Line::from(pieces.iter().map(span).collect::<Vec<_>>())
}

/// A `MultilineTextInput` (see the module header). It stands on `bg`, so
/// that an empty one is seen on the form.
fn editor(
    node: &Node,
    look: &EditorLook,
    paint: &Paint<'_>,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let focused = node.state.contains(NodeState::FOCUSED);
    let label = format!("{:<w$}", node.label.text, w = usize::from(look.label_w));
    let mut head = toned(
        &[(label, Tone::Muted), (look.caption.clone(), Tone::Text)],
        theme,
    );
    head.spans.insert(0, Cue::focus(focused).span(theme));
    frame.render_widget(Paragraph::new(head), Rect { height: 1, ..rect });
    let pane = HitTarget::Pane {
        tool: look.tool,
        pane: look.pane,
    };
    hits.place_node(rect, node.id, Part::Body, Some(pane));
    let area = Rect {
        x: rect.x.saturating_add(EDITOR_INDENT),
        y: rect.y.saturating_add(1),
        width: rect.width.saturating_sub(EDITOR_INDENT),
        height: rect.height.saturating_sub(1),
    };
    let Some(PaintItem::Editor(ed)) = paint.get(node.id) else {
        return;
    };
    if area.is_empty() {
        return;
    }
    let bg = Style::default().bg(theme.bg);
    frame.buffer_mut().set_style(area, bg);
    let view = ed.render(area, frame.buffer_mut(), theme, focused);
    if let (true, Some(at)) = (focused, view.cursor) {
        frame.set_cursor_position(at);
    }
    hits.note(look.tool, look.slot, LayoutNote::Editor(view));
}

/// One row of toned text (see the module header).
#[allow(clippy::too_many_arguments)] // the role renderer's inputs
fn row(
    node: &Node,
    cue: Option<Cue>,
    pieces: &[Piece],
    actions: &Actions<'_>,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let mut line: Vec<Span> = cue.map(|c| c.span(theme)).into_iter().collect();
    if pieces.is_empty() {
        let tone = match node.role {
            Role::Alert => Tone::Danger,
            Role::Status => Tone::Warn,
            _ => Tone::Muted,
        };
        line.push(Span::styled(node.label.text.clone(), tone.style(theme)));
    } else {
        line.extend(
            pieces
                .iter()
                .map(|(t, tone)| Span::styled(t.clone(), tone.style(theme))),
        );
    }
    frame.render_widget(Paragraph::new(Line::from(line)), rect);
    match press(node, actions) {
        Some(g) => hits.place_node(rect, node.id, Part::Body, Some(g)),
        None => hits.place(rect, node.id, Part::Body),
    }
}

/// A `Toolbar`'s buttons on one row (see the module header).
#[allow(clippy::too_many_arguments)] // the role renderer's inputs
fn buttons(
    tree: &Tree,
    bar: &Node,
    lead: &str,
    actions: &Actions<'_>,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let mut x = rect.x;
    let right = rect.right();
    if !lead.is_empty() {
        let w = width(lead).min(right.saturating_sub(x));
        frame.render_widget(
            Paragraph::new(Span::styled(lead.to_owned(), theme.muted())),
            Rect::new(x, rect.y, w, 1),
        );
        x = x.saturating_add(w).saturating_add(1);
    }
    hits.place(rect, bar.id, Part::Body);
    for b in tree.children(bar).iter().filter(|b| b.role == Role::Button) {
        let text = format!("[ {} ]", b.label.text);
        let w = width(&text).min(right.saturating_sub(x));
        if w == 0 {
            break;
        }
        let primary = b.actions.iter().any(|a| a.kind == ActionKind::Primary);
        let style = if b.state.contains(NodeState::DISABLED) {
            Style::default().fg(theme.text_disabled)
        } else if b.state.contains(NodeState::FOCUSED) {
            theme
                .button(false, primary)
                .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        } else {
            theme.button(false, primary)
        };
        let r = Rect::new(x, rect.y, w, 1);
        frame.render_widget(Paragraph::new(Span::styled(text, style)), r);
        // A disabled button still answers a press: its action says why
        // it does nothing (`Apply` with nothing to apply).
        let action = b
            .actions
            .first()
            .and_then(|a| actions.get(b.id, a.name.as_str()));
        let gesture = action.map(|a| HitTarget::ReleaseButton(Box::new(a.clone())));
        hits.place_node(r, b.id, Part::Body, gesture);
        x = x.saturating_add(w).saturating_add(GAP);
    }
}

/// A `List` on one row (see the module header).
#[allow(clippy::too_many_arguments)] // the role renderer's inputs
fn strip(
    tree: &Tree,
    list: &Node,
    placeholder: &str,
    actions: &Actions<'_>,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let items = tree.children(list);
    let right = rect.right();
    let mut x = rect.x;
    let y = rect.y;
    if items.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(placeholder.to_owned(), theme.muted())),
            Rect::new(x, y, rect.width.saturating_sub(1), 1),
        );
    }
    hits.place(rect, list.id, Part::Body);
    let sep = " › ";
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            frame.render_widget(
                Paragraph::new(Span::styled(sep, theme.muted())),
                Rect::new(x, y, width(sep).min(right.saturating_sub(x)), 1),
            );
            x = x.saturating_add(width(sep));
        }
        let text = item.label.text.clone();
        let w = width(&text).min(right.saturating_sub(x));
        if w == 0 {
            break;
        }
        let r = Rect::new(x, y, w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(text, Tone::Strong.style(theme))),
            r,
        );
        hits.place_node(r, item.id, Part::Body, press(item, actions));
        x = x.saturating_add(w);
    }
}

#[cfg(test)]
mod tests {
    use hexe_core::tree::{ActionName, NodeAction, NodeKey, NodeSpec, TreeText};
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    use super::*;
    use crate::action::Action;
    use crate::tree::TreeBuilder;

    fn text(term: &Terminal<TestBackend>, w: u16, h: u16) -> Vec<String> {
        (0..h)
            .map(|y| {
                (0..w)
                    .filter_map(|x| {
                        term.backend()
                            .buffer()
                            .cell((x, y))
                            .map(|c| c.symbol().to_owned())
                    })
                    .collect()
            })
            .collect()
    }

    /// A form draws its placed rows, button row and strip where the layout
    /// put them, skips a node it did not place, records each drawn node and
    /// gives a pressable row and each button the action it offers.
    #[test]
    fn a_form_draws_what_its_layout_placed() {
        let act = |n: &'static str, k| NodeAction::new(n, n, k);
        let spec = NodeSpec::new(NodeKey::slot("d"), Role::Dialog, TreeText::hexe("Form"))
            .state(NodeState::MODAL)
            .child(
                NodeSpec::new(NodeKey::slot("row"), Role::ListItem, TreeText::hexe("one"))
                    .action(act("pick", ActionKind::Primary)),
            )
            .child(NodeSpec::new(
                NodeKey::slot("gone"),
                Role::Paragraph,
                TreeText::hexe("not placed"),
            ))
            .child(NodeSpec::new(
                NodeKey::slot("chain"),
                Role::List,
                TreeText::hexe("Chain"),
            ))
            .child(
                NodeSpec::new(
                    NodeKey::slot("bar"),
                    Role::Toolbar,
                    TreeText::hexe("Buttons"),
                )
                .child(
                    NodeSpec::new(NodeKey::slot("ok"), Role::Button, TreeText::hexe("Ok"))
                        .state(NodeState::FOCUSED)
                        .action(act("ok", ActionKind::Primary)),
                )
                .child(
                    NodeSpec::new(NodeKey::slot("no"), Role::Button, TreeText::hexe("No"))
                        .action(act("no", ActionKind::Secondary)),
                ),
            );
        let tree = TreeBuilder::new().build(spec);
        let Some(d) = tree.root() else {
            panic!("no root");
        };
        let id = |k: &'static str| d.id.child(&NodeKey::slot(k));
        let table = vec![
            (id("row"), ActionName::new("pick"), Action::Confirm),
            (
                id("bar").child(&NodeKey::slot("ok")),
                ActionName::new("ok"),
                Action::Confirm,
            ),
            (
                id("bar").child(&NodeKey::slot("no")),
                ActionName::new("no"),
                Action::Cancel,
            ),
        ];
        let mut form = Form {
            rect: Rect::new(0, 0, 30, 6),
            ..Form::default()
        };
        form.put(
            id("row"),
            Rect::new(1, 1, 28, 1),
            Look::Row {
                cue: Some(Cue::Selected),
                pieces: vec![("one".into(), Tone::Strong), (" two".into(), Tone::Muted)],
            },
        );
        form.put(
            id("chain"),
            Rect::new(1, 2, 28, 1),
            Look::Strip {
                placeholder: "pick one".into(),
            },
        );
        form.put(
            id("bar"),
            Rect::new(1, 3, 28, 1),
            Look::Buttons {
                lead: "Lead".into(),
            },
        );
        let theme = Theme::dark();
        let mut hits = HitMap::new();
        let mut term = match Terminal::new(TestBackend::new(30, 6)) {
            Ok(t) => t,
            Err(e) => panic!("{e}"),
        };
        if let Err(e) = term.draw(|f| {
            draw(
                &tree,
                d,
                &form,
                &Actions(&table),
                &Paint::new(),
                f.area(),
                f,
                &mut hits,
                &theme,
            );
        }) {
            panic!("{e}");
        }
        let rows = text(&term, 30, 6);
        assert!(rows[0].contains(" Form "), "{rows:?}");
        assert!(rows[1].contains("› one two"), "{rows:?}");
        assert!(rows[2].contains("pick one"), "{rows:?}");
        assert!(rows[3].contains("Lead [ Ok ]  [ No ]"), "{rows:?}");
        assert!(!rows.join("").contains("not placed"));
        assert_eq!(hits.node_at(3, 1), Some(id("row")));
        assert_eq!(
            hits.hit(3, 1),
            Some(&HitTarget::Button(Box::new(Action::Confirm)))
        );
        let ok = id("bar").child(&NodeKey::slot("ok"));
        assert_eq!(hits.node_at(8, 3), Some(ok));
        assert_eq!(
            hits.hit(8, 3),
            Some(&HitTarget::ReleaseButton(Box::new(Action::Confirm)))
        );
    }
}
