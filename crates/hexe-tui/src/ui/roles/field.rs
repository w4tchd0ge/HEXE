//! The `Field` role (§5, §10; QA-2777): one form field on one row. After
//! an optional cue column (`▸` when the row has focus) comes the label
//! (muted, padded to the value column), then the value by kind:
//!
//! - **text** (`Text`, `Path`, `Bytes`): the [`PaintItem::Input`] line
//!   input in [`Look::cells`] cells — while `FOCUSED` underlined with its
//!   selection and the terminal cursor at the caret (the shared
//!   [`crate::line_input::spans`], so editing looks the same everywhere),
//!   otherwise its text cut to fit; without an input, the node's value;
//! - anything else (`Choice`, `Bool`, …): the node's value, `▾` after a
//!   choice, underlined while `FOCUSED` when the look says so, then the
//!   node's description in parentheses (a note on the value).
//!
//! A `Field(Path)` completes on Tab (rule 12, behaviour belongs to the
//! role): every one carries the [`COMPLETE`] action ([`with_complete`] is
//! the one place it is added), the dispatcher runs it for `Tab` on the
//! focused field ([`crate::dispatch::ROLE_KEYS`]), the kit's
//! [`crate::ui::kit::form::PathComplete`] asks the engine and takes the
//! answer, and the field's description is what the last Tab found,
//! drawn muted on the row the look gives a problem.
//!
//! A `DISABLED` field draws label and value in `text_disabled` and no
//! caret. An `INVALID` field draws its description (the problem) in
//! `danger` on the row the look gives it. A press on the row runs the
//! field's `Primary` action (focus it, or step a choice). The value is
//! text as the builder cleaned it; nothing in it is interpreted.

use hexe_core::field::FieldKind;
use hexe_core::tree::{
    ActionKind, ActionName, NodeAction, NodeId, NodeSpec, NodeState, Role, TreeText,
};
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use super::form::Cue;
use super::{Actions, Paint, PaintItem, Part};
use crate::action::Action;
use crate::hit::HitMap;
use crate::theme::Theme;
use crate::tree::Node;
use crate::ui::ellipsize;

/// The action every `Field(Path)` offers: complete the typed path
/// (rule 12; `Tab` runs it on the focused field).
pub const COMPLETE: &str = "field.complete";

/// The role of a path field (a file; the kind's default is not used by
/// the TUI's own forms).
pub const PATH: Role = Role::Field(FieldKind::Path {
    dir: false,
    default: String::new(),
});

/// True for a `Field(Path)`: the role that completes on Tab.
pub fn is_path(role: &Role) -> bool {
    matches!(role, Role::Field(FieldKind::Path { .. }))
}

/// `spec` (a `Field(Path)` at `id`) with its completion action, recorded
/// in `resolve` as [`Action::FieldComplete`]: the one place a path field
/// gets it, so no feature wires its own. Agents get `Never`: the answer
/// lists the local file system.
pub fn with_complete(
    spec: NodeSpec,
    id: NodeId,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
) -> NodeSpec {
    let action = Action::FieldComplete;
    resolve.push((id, ActionName::new(COMPLETE), action.clone()));
    spec.action(NodeAction::new(
        COMPLETE,
        action.title(),
        ActionKind::Secondary,
    ))
}

/// `spec` with what the last Tab found (`note`) as its description: names
/// read from the file system, so not HEXE's text.
pub fn with_note(spec: NodeSpec, note: Option<&crate::ui::kit::form::CompletionNote>) -> NodeSpec {
    match note {
        Some(n) => spec.description(TreeText::target(n.line(u16::MAX))),
        None => spec,
    }
}

/// The action every one-line text field offers: open its text in the
/// larger editor over the view ([`crate::field_editor`]). A double click on
/// the field runs it; it has no default key. The dispatcher adds it to
/// every node [`larger`] names something for, so no feature wires its own.
pub const EXPAND: &str = "field.expand";

/// What [`EXPAND`] opens for a field: one thing per role, decided in
/// [`larger`] and nowhere else, so a double click never does two.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Larger {
    /// The larger editor.
    Text,
    /// The search menu (`docs/ux/search-menu.md` §6); until it is built,
    /// the larger editor as well.
    Search,
}

/// What a field of `role` opens larger; `None`: not a one-line text field.
pub fn larger(role: &Role) -> Option<Larger> {
    match role {
        Role::SearchBox => Some(Larger::Search),
        Role::TextInput => Some(Larger::Text),
        r if typed(r) => Some(Larger::Text),
        _ => None,
    }
}

/// The focused one-line text field of a view, as its host holds it
/// ([`crate::tools::ToolView::text_field`]).
pub struct TextField<'a> {
    /// The field.
    pub input: &'a mut crate::line_input::LineInput,
    /// The one line of help for its kind ([`help`]).
    pub help: &'static str,
    /// The host answers a paste of several lines itself (a list takes them
    /// as items, a stored secret refuses them with its reason).
    pub own_paste: bool,
}

impl<'a> TextField<'a> {
    /// `input` with `help`.
    pub fn new(input: &'a mut crate::line_input::LineInput, help: &'static str) -> Self {
        Self {
            input,
            help,
            own_paste: false,
        }
    }

    /// The host answers a paste of several lines itself, when `on`.
    pub fn own_paste(mut self, on: bool) -> Self {
        self.own_paste = on;
        self
    }
}

impl<'a> From<&'a mut crate::line_input::LineInput> for TextField<'a> {
    fn from(input: &'a mut crate::line_input::LineInput) -> Self {
        Self::new(input, help::LINE)
    }
}

/// The help line of each kind of field (at most 90 cells: one line of the
/// enlarged editor at 100 columns, two at 80).
pub mod help {
    /// Any other field.
    pub const LINE: &str = "One line of text · a pasted line break is shown to you first";
    /// A literal search.
    pub const FIND: &str = "Found exactly as written · Aa in the bar matches case";
    /// A regex.
    pub const REGEX: &str =
        r"Regex: . any  \d digit  \w word  [ab] one of  * + ? repeat  ( ) group  \. a dot";
    /// Escapes, in the find or the replace field.
    pub const ESCAPE: &str = r"Escapes: \r \n \t \0  \\ a backslash  \xNN one byte in hex";
    /// A literal replacement.
    pub const REPLACE: &str = "Written exactly as it is in place of each match";
    /// A regex replacement.
    pub const REPLACE_REGEX: &str =
        "${1} is the first group  ${name} a named one  $$ a dollar sign";
    /// A Traffic-like filter.
    pub const FILTER: &str =
        "Words and fields narrow the list: status:404,500 host:a.b  -status:404 leaves out";
    /// A plain list filter or search.
    pub const SEARCH: &str = "Rows that hold this text stay";
    /// A request's target.
    pub const TARGET: &str = "https://host:port or host:port · a path after it is ignored";
    /// A file or folder.
    pub const PATH: &str =
        "A file or folder path, ~ is your home · Tab in the small field completes it";
    /// Several words on a command line.
    pub const ARGS: &str =
        "As on a command line, without a shell · quote an argument that holds spaces";
    /// A shell command.
    pub const SHELL: &str =
        "A shell command · it reads the selection, else the message, on its input";
    /// Hosts to scan.
    pub const HOSTS: &str = "Hosts or networks, a space between two";
    /// A secret.
    pub const SECRET: &str = "Hidden while you type · only its length shows";
}

/// The shared id of "flip this bool field" (rule 12; **no chord yet** —
/// the key is the user's call, `docs/design/roles/forms.md` §5). Offered
/// next to the tool's own action, which keeps working; both names
/// resolve to the same action.
pub const TOGGLE: &str = "field.toggle";

/// `spec` (a `Field(Bool)` at `id` in a form dialog) also offering its
/// action under [`TOGGLE`]: the one name every bool field answers, so
/// the palette and help reach it everywhere and one chord can be chosen
/// later without touching the views. The tool's own id stays on the node
/// and keeps working; the shared name is appended last and `Secondary`,
/// so a press still runs what it ran before. Agents get `Never` (the
/// `NodeAction` default).
pub fn with_toggle(
    spec: NodeSpec,
    id: NodeId,
    action: &Action,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
) -> NodeSpec {
    resolve.push((id, ActionName::new(TOGGLE), action.clone()));
    spec.action(NodeAction::new(TOGGLE, "Toggle", ActionKind::Secondary))
}

/// How one field is laid out (a layout hint, never in the tree).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Look {
    /// The cue column: `None` for none, `Some(true)` for `▸` (the row has
    /// focus; a row can hold two fields).
    pub cue: Option<bool>,
    /// Drawn instead of the node's label (a label naming target text, cut
    /// to fit).
    pub label: Option<String>,
    /// Blank cells before the label.
    pub indent: u16,
    /// The label is padded to this many cells (the value column).
    pub label_w: u16,
    /// A text value's width in cells.
    pub cells: u16,
    /// A focused choice or switch is underlined.
    pub underline: bool,
    /// Where an `INVALID` field's problem goes (one row).
    pub problem: Option<Rect>,
}

/// True for the kinds edited as one line of text.
fn typed(role: &Role) -> bool {
    matches!(
        role,
        Role::Field(FieldKind::Text { .. } | FieldKind::Path { .. } | FieldKind::Bytes { .. })
    )
}

/// Draws field `node` on the row `rect` and records it (see the module
/// header).
#[allow(clippy::too_many_arguments)] // the role renderer's inputs
pub fn draw(
    node: &Node,
    look: &Look,
    actions: &Actions<'_>,
    paint: &Paint<'_>,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let disabled = node.state.contains(NodeState::DISABLED);
    let focused = node.state.contains(NodeState::FOCUSED) && !disabled;
    let text = if disabled {
        Style::default().fg(theme.text_disabled)
    } else {
        Style::default().fg(theme.text)
    };
    let muted = if disabled { text } else { theme.muted() };
    let mut line: Vec<Span> = look
        .cue
        .map(|on| Cue::focus(on).span(theme))
        .into_iter()
        .collect();
    let label = look.label.as_deref().unwrap_or(&node.label.text);
    if !label.is_empty() || look.indent > 0 || look.label_w > 0 {
        // Padded by characters: labels are HEXE's own text.
        line.push(Span::styled(
            format!(
                "{:i$}{label:<w$}",
                "",
                i = usize::from(look.indent),
                w = usize::from(look.label_w)
            ),
            muted,
        ));
    }
    let value = node.value.as_ref().map(|v| v.text.as_str()).unwrap_or("");
    let typed = typed(&node.role);
    if !typed {
        let choice = matches!(node.role, Role::Field(FieldKind::Choice { .. }));
        let shown = if choice {
            format!("{value} ▾")
        } else {
            value.to_owned()
        };
        let style = if focused && look.underline {
            text.add_modifier(Modifier::UNDERLINED)
        } else {
            text
        };
        line.push(Span::styled(shown, style));
        if let Some(d) = node
            .description
            .as_ref()
            .filter(|_| !node.state.contains(NodeState::INVALID))
        {
            line.push(Span::styled(format!(" ({})", d.text), muted));
        }
    }
    if !line.is_empty() {
        frame.render_widget(Paragraph::new(Line::from(line)), rect);
    }
    if typed {
        let cue = if look.cue.is_some() { 2 } else { 0 };
        let x = rect
            .x
            .saturating_add(cue)
            .saturating_add(look.indent)
            .saturating_add(look.label_w);
        let fr = Rect::new(x, rect.y, look.cells, 1);
        let input = match paint.get(node.id) {
            Some(PaintItem::Input(i)) => Some(i),
            _ => None,
        };
        match input {
            Some(input) if focused => {
                let base = Style::default()
                    .fg(theme.text)
                    .bg(theme.bg)
                    .add_modifier(Modifier::UNDERLINED);
                let (spans, caret) = crate::line_input::spans(input, look.cells, base, theme);
                frame.render_widget(Paragraph::new(Line::from(spans)), fr);
                frame.set_cursor_position(Position::new(fr.x.saturating_add(caret), fr.y));
            }
            _ => {
                let shown = ellipsize(value, look.cells);
                frame.render_widget(Paragraph::new(Span::styled(shown, text)), fr);
            }
        }
    }
    if let (Some(p), Some(d)) = (
        look.problem
            .filter(|_| node.state.contains(NodeState::INVALID)),
        node.description.as_ref(),
    ) {
        let mut problem: Vec<Span> = look
            .cue
            .map(|_| Cue::Blank.span(theme))
            .into_iter()
            .collect();
        problem.push(Span::styled(
            format!("{:i$}{}", "", d.text, i = usize::from(look.indent)),
            Style::default().fg(theme.danger),
        ));
        frame.render_widget(Paragraph::new(Line::from(problem)), p);
        hits.place(p, node.id, Part::Body);
    } else if let (Some(p), Some(d), true) =
        (look.problem, node.description.as_ref(), is_path(&node.role))
    {
        // A path field's note (what the last Tab found), muted.
        let mut note: Vec<Span> = look
            .cue
            .map(|_| Cue::Blank.span(theme))
            .into_iter()
            .collect();
        note.push(Span::styled(
            format!("{:i$}{}", "", d.text, i = usize::from(look.indent)),
            muted,
        ));
        frame.render_widget(Paragraph::new(Line::from(note)), p);
    }
    let gesture = crate::dispatch::gesture(node, *actions, false);
    match gesture {
        Some(g) if !disabled => hits.place_node(rect, node.id, Part::Body, Some(g)),
        _ => hits.place(rect, node.id, Part::Body),
    }
}

#[cfg(test)]
mod tests {
    use hexe_core::field::{FieldChoice, FieldKind};
    use hexe_core::tree::{
        ActionKind, ActionName, AgentExposure, NodeAction, NodeId, NodeKey, NodeSpec, Role,
        TreeText,
    };
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    use super::*;
    use crate::action::Action;
    use crate::hit::HitTarget;
    use crate::line_input::LineInput;
    use crate::tree::TreeBuilder;

    /// The shared toggle name rides along the tool's own action: both
    /// names offered, the alias appended last and `Secondary` with
    /// agent `Never`, and the resolve table maps it to the same action.
    #[test]
    fn toggle_alias_keeps_the_tools_own_action_first() {
        let mut resolve = Vec::new();
        let spec = NodeSpec::new(
            NodeKey::slot("f"),
            Role::Field(FieldKind::Bool { default: false }),
            TreeText::hexe("Literal"),
        )
        .action(NodeAction::new(
            "mouse.x",
            "Focus field",
            ActionKind::Primary,
        ));
        let id = NodeId::root(&NodeKey::slot("root")).child(&NodeKey::slot("f"));
        let spec = with_toggle(spec, id, &Action::Confirm, &mut resolve);
        let tree = TreeBuilder::new().build(spec);
        let Some(n) = tree.root() else {
            panic!("no root");
        };
        let names: Vec<&str> = n.actions.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["mouse.x", TOGGLE], "{names:?}");
        assert_eq!(n.actions[1].kind, ActionKind::Secondary);
        assert_eq!(n.actions[1].agent, AgentExposure::Never);
        assert_eq!(
            resolve.as_slice(),
            &[(id, ActionName::new(TOGGLE), Action::Confirm)]
        );
    }

    fn text_kind() -> FieldKind {
        FieldKind::Text {
            max: 64,
            default: String::new(),
            hint: String::new(),
        }
    }

    /// Draws `spec` (one field) with `look` on row 0 of a 30×2 screen;
    /// returns the rows, the cursor and the hit map.
    fn draw_one(
        spec: NodeSpec,
        look: &Look,
        input: Option<&LineInput>,
    ) -> (
        Vec<String>,
        Option<Position>,
        HitMap,
        Theme,
        Terminal<TestBackend>,
    ) {
        let tree = TreeBuilder::new().build(spec);
        let Some(n) = tree.root() else {
            panic!("no root");
        };
        let table = vec![(n.id, ActionName::new("press"), Action::Confirm)];
        let mut paint = Paint::new();
        if let Some(i) = input {
            paint.put(n.id, PaintItem::Input(i));
        }
        let theme = Theme::dark();
        let mut hits = HitMap::new();
        let mut term = match Terminal::new(TestBackend::new(30, 2)) {
            Ok(t) => t,
            Err(e) => panic!("{e}"),
        };
        if let Err(e) = term.draw(|f| {
            let rect = Rect::new(0, 0, 30, 1);
            draw(
                n,
                look,
                &Actions(&table),
                &paint,
                rect,
                f,
                &mut hits,
                &theme,
            );
        }) {
            panic!("{e}");
        }
        let cursor = term.get_cursor_position().ok();
        let rows = (0..2)
            .map(|y| {
                (0..30)
                    .filter_map(|x| {
                        term.backend()
                            .buffer()
                            .cell((x, y))
                            .map(|c| c.symbol().to_owned())
                    })
                    .collect()
            })
            .collect();
        (rows, cursor, hits, theme, term)
    }

    fn press() -> NodeAction {
        NodeAction::new("press", "Press", ActionKind::Primary)
    }

    /// A focused text field: cue, padded label, the input with its caret
    /// at the terminal cursor; a press runs its action.
    #[test]
    fn a_focused_text_field_edits_in_place() {
        let input = LineInput::new("abc");
        let spec = NodeSpec::new(
            NodeKey::slot("f"),
            Role::Field(text_kind()),
            TreeText::hexe("Name"),
        )
        .value(TreeText::target("abc"))
        .state(NodeState::FOCUSED)
        .action(press());
        let look = Look {
            cue: Some(true),
            label_w: 6,
            cells: 10,
            ..Look::default()
        };
        let (rows, cursor, hits, _, _) = draw_one(spec, &look, Some(&input));
        assert!(rows[0].starts_with("▸ Name  abc"), "{rows:?}");
        assert_eq!(cursor, Some(Position::new(11, 0)));
        assert_eq!(
            hits.hit(1, 0),
            Some(&HitTarget::Button(Box::new(Action::Confirm)))
        );
    }

    /// A choice shows `▾`, underlined while focused when the look says so;
    /// the description follows in parentheses.
    #[test]
    fn a_choice_shows_its_value_and_note() {
        let kind = FieldKind::Choice {
            choices: vec![FieldChoice {
                value: "a".into(),
                label: "a".into(),
            }],
            default: "a".into(),
        };
        let mut spec = NodeSpec::new(
            NodeKey::slot("f"),
            Role::Field(kind),
            TreeText::hexe("Mode"),
        )
        .value(TreeText::hexe("serial"))
        .state(NodeState::FOCUSED);
        spec.description = Some(TreeText::hexe("note"));
        let look = Look {
            label_w: 5,
            underline: true,
            ..Look::default()
        };
        let (rows, _, _, _, term) = draw_one(spec, &look, None);
        assert!(rows[0].starts_with("Mode serial ▾ (note)"), "{rows:?}");
        let cell = term.backend().buffer().cell((5, 0)).cloned();
        assert!(cell.is_some_and(|c| c.modifier.contains(Modifier::UNDERLINED)));
    }

    /// Disabled: label and value in `text_disabled`, no caret, no press.
    /// Invalid: the problem on the row the look gives it, in `danger`.
    #[test]
    fn disabled_and_invalid_fields() {
        let input = LineInput::new("x");
        let spec = NodeSpec::new(
            NodeKey::slot("f"),
            Role::Field(text_kind()),
            TreeText::hexe("Path"),
        )
        .value(TreeText::target("x"))
        .state(NodeState::FOCUSED | NodeState::DISABLED)
        .action(press());
        let look = Look {
            label_w: 5,
            cells: 5,
            ..Look::default()
        };
        let (rows, cursor, hits, theme, term) = draw_one(spec, &look, Some(&input));
        assert!(rows[0].starts_with("Path x"), "{rows:?}");
        assert_ne!(cursor, Some(Position::new(6, 0)), "no caret");
        assert_eq!(hits.hit(1, 0), None, "a disabled field takes no press");
        let fg = term.backend().buffer().cell((5, 0)).map(|c| c.fg);
        assert_eq!(fg, Some(theme.text_disabled));

        let mut spec = NodeSpec::new(
            NodeKey::slot("f"),
            Role::Field(text_kind()),
            TreeText::hexe("Expr"),
        )
        .value(TreeText::target("("))
        .state(NodeState::INVALID);
        spec.description = Some(TreeText::hexe("does not compile"));
        let look = Look {
            indent: 2,
            label_w: 5,
            cells: 5,
            problem: Some(Rect::new(0, 1, 30, 1)),
            ..Look::default()
        };
        let (rows, _, _, theme, term) = draw_one(spec, &look, None);
        assert!(rows[0].starts_with("  Expr ("), "{rows:?}");
        assert!(rows[1].starts_with("  does not compile"), "{rows:?}");
        let fg = term.backend().buffer().cell((2, 1)).map(|c| c.fg);
        assert_eq!(fg, Some(theme.danger));
    }
}
