//! The `Dialog` role (§10): a modal box over a dimmed area, titled with the
//! node's label. Its children in order are its body: a blank row first,
//! then each `Paragraph` a centred row (the first in `text`, the later
//! ones muted hints) and a `TextInput` a field row drawn from its
//! [`PaintItem::Input`] payload (with the caret); its `Button`s are the
//! last row, centred, the one offering a `Primary` action the default, one
//! offering a `Destructive` action in `danger`. Clicks on the dimmed area
//! are swallowed; a button runs on release.

use hexe_core::tree::{ActionKind, Role};
use ratatui::layout::{Alignment, Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use ratatui::Frame;

use super::{Actions, Paint, PaintItem, Part};
use crate::hit::{HitMap, HitTarget};
use crate::theme::Theme;
use crate::tree::{Node, Tree};
use crate::ui::width;

/// Widest a dialog gets.
pub const MAX_WIDTH: u16 = 64;

/// Draws dialog `node` of `tree` centred over `area`.
#[allow(clippy::too_many_arguments)] // the role renderer's inputs
pub fn draw(
    tree: &Tree,
    node: &Node,
    actions: &Actions<'_>,
    paint: &Paint<'_>,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    // Dim what is underneath; clicks there are swallowed.
    frame
        .buffer_mut()
        .set_style(area, Style::default().fg(theme.border));
    hits.push(area, HitTarget::Backdrop);
    let w = area.width.saturating_sub(2).min(MAX_WIDTH);
    let kids = tree.children(node);
    let mut body: Vec<Line> = vec![Line::raw("")];
    let mut field = None;
    let mut prompt = true;
    for k in kids {
        match k.role {
            Role::Paragraph => {
                let style = if prompt {
                    Style::default().fg(theme.text)
                } else {
                    theme.muted()
                };
                prompt = false;
                body.push(Line::styled(k.label.text.clone(), style));
            }
            Role::TextInput => {
                if let Some(PaintItem::Input(input)) = paint.get(k.id) {
                    field = Some((input, body.len()));
                }
                body.push(Line::raw(""));
            }
            _ => {}
        }
    }
    let buttons: Vec<(&Node, &crate::action::Action)> = kids
        .iter()
        .filter(|k| k.role == Role::Button)
        .filter_map(|k| {
            Some((
                k,
                k.actions
                    .first()
                    .and_then(|a| actions.get(k.id, a.name.as_str()))?,
            ))
        })
        .collect();
    let rows = u16::try_from(body.len()).unwrap_or(u16::MAX);
    // Border (2) + body + blank + buttons.
    let rect = place(area, w, rows.saturating_add(4));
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
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    hits.push(rect, HitTarget::Overlay);
    hits.place(rect, node.id, Part::Body);
    if inner.height == 0 || inner.width == 0 {
        return;
    }
    frame.render_widget(Paragraph::new(body).alignment(Alignment::Center), inner);
    if let Some((input, row)) = field {
        let fw = inner.width.saturating_sub(4);
        let base = Style::default()
            .fg(theme.text)
            .bg(theme.bg)
            .add_modifier(Modifier::UNDERLINED);
        let (spans, caret) = crate::line_input::spans(input, fw, base, theme);
        let y = inner
            .y
            .saturating_add(u16::try_from(row).unwrap_or(u16::MAX));
        let fr = Rect::new(inner.x + 2, y, fw, 1);
        hits.text_field(fr);
        frame.render_widget(Paragraph::new(Line::from(spans)), fr);
        frame.set_cursor_position(Position::new(fr.x.saturating_add(caret), fr.y));
    }
    // Buttons on the last inner row, centred.
    let y = inner.y + inner.height - 1;
    let texts: Vec<String> = buttons
        .iter()
        .map(|(n, _)| format!("[ {} ]", n.label.text))
        .collect();
    let gap: u16 = 3;
    let total = texts.iter().map(|t| width(t)).sum::<u16>().saturating_add(
        gap.saturating_mul(u16::try_from(texts.len().saturating_sub(1)).unwrap_or(0)),
    );
    let mut x = inner.x + inner.width.saturating_sub(total) / 2;
    for ((n, action), text) in buttons.into_iter().zip(texts) {
        let w = width(&text).min((inner.x + inner.width).saturating_sub(x));
        let kind = |k| n.actions.iter().any(|a| a.kind == k);
        let style = theme.button(kind(ActionKind::Destructive), kind(ActionKind::Primary));
        let br = Rect::new(x, y, w, 1);
        frame.render_widget(Paragraph::new(Span::styled(text, style)), br);
        hits.push(br, HitTarget::ReleaseButton(Box::new(action.clone())));
        hits.place(br, n.id, Part::Body);
        x = x.saturating_add(w).saturating_add(gap);
    }
}

/// A `w`×`h` rect centred in `area`, clamped (where a dialog goes).
pub fn place(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height);
    Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + (area.height - h) / 2,
        width: w,
        height: h,
    }
}

#[cfg(test)]
mod tests {
    use hexe_core::tree::{ActionName, NodeAction, NodeId, NodeKey, NodeSpec, NodeState, TreeText};
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    use super::*;
    use crate::action::Action;
    use crate::tree::TreeBuilder;

    fn button(key: &'static str, label: &'static str, kind: ActionKind) -> NodeSpec {
        NodeSpec::new(NodeKey::slot(key), Role::Button, TreeText::hexe(label))
            .action(NodeAction::new("nav.cancel", "Cancel", kind))
    }

    /// The role draws the title, the prompt and the hints in order, the
    /// buttons on the last row, records the box and each button in the
    /// layout map, and runs a button's resolved action on release.
    #[test]
    fn a_dialog_draws_its_children_and_records_them() {
        let spec = NodeSpec::new(NodeKey::slot("d"), Role::Dialog, TreeText::hexe("Ask"))
            .state(NodeState::MODAL)
            .child(NodeSpec::new(
                NodeKey::slot("p"),
                Role::Paragraph,
                TreeText::hexe("Proceed?"),
            ))
            .child(NodeSpec::new(
                NodeKey::slot("h"),
                Role::Paragraph,
                TreeText::hexe("Esc cancels"),
            ))
            .child(button("ok", "Drop", ActionKind::Destructive))
            .child(button("no", "Keep", ActionKind::Primary));
        let tree = TreeBuilder::new().build(spec);
        let Some(d) = tree.root() else {
            panic!("no root");
        };
        let ok = d.id.child(&NodeKey::slot("ok"));
        let no = d.id.child(&NodeKey::slot("no"));
        let table = vec![
            (ok, ActionName::new("nav.cancel"), Action::Cancel),
            (no, ActionName::new("nav.cancel"), Action::Confirm),
        ];
        let theme = Theme::dark();
        let mut hits = HitMap::new();
        let mut term = match Terminal::new(TestBackend::new(40, 10)) {
            Ok(t) => t,
            Err(e) => panic!("{e}"),
        };
        if let Err(e) = term.draw(|f| {
            draw(
                &tree,
                d,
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
        let rows: Vec<String> = (0..10)
            .map(|y| {
                (0..40)
                    .filter_map(|x| {
                        term.backend()
                            .buffer()
                            .cell((x, y))
                            .map(|c| c.symbol().to_owned())
                    })
                    .collect()
            })
            .collect();
        let text = rows.join("\n");
        assert!(text.contains(" Ask "), "{text}");
        let p = rows.iter().position(|r| r.contains("Proceed?"));
        let h = rows.iter().position(|r| r.contains("Esc cancels"));
        assert!(p.is_some() && p < h, "{text}");
        assert!(text.contains("[ Drop ]   [ Keep ]"), "{text}");
        let placed: Vec<NodeId> = hits.layout().iter().map(|(_, id, _)| *id).collect();
        assert_eq!(placed, vec![d.id, ok, no]);
    }

    /// `place` centres and clamps.
    #[test]
    fn place_centres_and_clamps() {
        assert_eq!(place(Rect::new(0, 0, 10, 10), 4, 2), Rect::new(3, 4, 4, 2));
        assert_eq!(place(Rect::new(2, 2, 3, 3), 9, 9), Rect::new(2, 2, 3, 3));
    }
}
