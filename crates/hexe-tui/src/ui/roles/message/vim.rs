//! Vim mode on an editable message's node (rule 12, `docs/ux/editor-vim.md`
//! §8): its keymap contexts, the mode in its description, the switch and the
//! sub-mode verbs. The hosts (Recast, the held message, Ritual's template)
//! hand their node and editor over and get the same thing.

use hexe_core::tree::{
    ActionKind, ActionName, AgentExposure, ContextName, NodeAction, NodeId, NodeSpec, TreeText,
};

use crate::action::Action;
use crate::editor::Editor;
use crate::keymap::Context;

/// The keymap contexts of a focused editor, innermost first.
pub fn contexts(editor: &Editor) -> &'static [Context] {
    if editor.modal() {
        &[Context::EditorVim, Context::Editor]
    } else {
        &[Context::Editor]
    }
}

/// The contexts a node's own one stands for: a node names one, and vim's is
/// a layer over the editor's.
pub fn expand(context: Context) -> &'static [Context] {
    match context {
        Context::EditorVim => &[Context::EditorVim, Context::Editor],
        _ => &[],
    }
}

/// `spec` with `editor`'s mode on it. `keys`: the node's keys are the
/// editor's (no field of its bottom bar is typed in). No agent gets the verbs:
/// the switch would change what the user's next key does, and is saved.
pub fn mode(
    mut spec: NodeSpec,
    editor: &Editor,
    keys: bool,
    id: NodeId,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
) -> NodeSpec {
    if keys {
        if let Some(c) = contexts(editor).first() {
            spec = spec.context(ContextName::new(c.name()));
        }
    }
    if let Some(chip) = editor.mode_chip() {
        let mode = format!("mode: {}", chip.text);
        // A warning about the message comes first.
        let text = match spec.description.take() {
            Some(d) => format!("{} · {mode}", d.text),
            None => mode,
        };
        spec = spec.description(TreeText::hexe(text));
    }
    if editor.options().read_only {
        return spec;
    }
    let verbs: &[Action] = if editor.modal() {
        &[
            Action::EditorModeToggle,
            Action::VimInsert,
            Action::VimNormal,
        ]
    } else {
        &[Action::EditorModeToggle]
    };
    for action in verbs {
        let name = action.id();
        spec = spec.action(
            NodeAction::new(name, action.title(), ActionKind::Secondary)
                .agent(AgentExposure::Never),
        );
        resolve.push((id, ActionName::new(name), action.clone()));
    }
    spec
}
