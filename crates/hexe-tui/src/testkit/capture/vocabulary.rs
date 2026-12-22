//! The tree vocabulary test (rule 12, behaviour belongs to the role): it
//! walks the whole window tree of every capture scenario, and of the
//! forms with a path field the scenarios do not open, and fails when
//!
//! - a `TextInput` or `Field(Text)` is labelled as a file, path, wordlist
//!   or directory but is not a `Field(Path)` (it would get no completion,
//!   and nothing could notice), or
//! - a `Field(Path)` does not offer the role's completion
//!   ([`crate::ui::roles::field::COMPLETE`]) resolved in the dispatcher, or
//! - a `Field(Bool)` under a modal `Dialog` does not offer the shared
//!   toggle ([`crate::ui::roles::field::TOGGLE`]) resolved in the
//!   dispatcher (roles-forms), or
//! - a request or response pane that shows a message has no bottom bar
//!   (the message role's `SearchBox` offering `find.open`, F5).
//!
//! Each failure names the view (scenario) and the node's key path.

use std::panic::{self, AssertUnwindSafe};
use std::sync::Arc;

use hexe_core::field::FieldKind;
use hexe_core::ops::{OpDef, OpRegistry};
use hexe_core::tree::{NodeState, Role};

use super::{quiet_panics, runtime, scenarios, App};
use crate::action::Action;
use crate::dispatch::View;
use crate::testkit::ops::{PathArgOp, PATH_ARG_OP_ID};
use crate::tools::transmuter::actions::TransmuterCmd;
use crate::tools::transmuter::recipe::cmd::RecipeCmd;
use crate::tools::transmuter::Transmuter;
use crate::tools::ToolId;
use crate::ui::roles::field::{is_path, COMPLETE, TOGGLE};

/// Words in a label that make a text field a path.
const PATH_WORDS: &[&str] = &[
    "file",
    "files",
    "path",
    "paths",
    "wordlist",
    "wordlists",
    "dir",
    "dirs",
    "directory",
    "directories",
];

/// True when `label` names a file, path, wordlist or directory.
fn names_a_path(label: &str) -> bool {
    label
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|w| PATH_WORDS.contains(&w.to_ascii_lowercase().as_str()))
}

/// The node's key path from the root (`root/jobs/tools/form/wordlist`).
fn key_path(view: &View, node: &crate::tree::Node) -> String {
    let mut keys = Vec::new();
    let mut at = Some(node);
    while let Some(n) = at {
        keys.push(n.key.encoded());
        at = view.tree().parent(n);
    }
    keys.reverse();
    keys.join("/")
}

/// True when `node` sits under a modal `Dialog` (a form dialog).
fn in_form_dialog(view: &View, node: &crate::tree::Node) -> bool {
    let mut at = view.tree().parent(node);
    while let Some(p) = at {
        if p.role == Role::Dialog && p.state.contains(NodeState::MODAL) {
            return true;
        }
        at = view.tree().parent(p);
    }
    false
}

/// True when `node` is a request or response pane that shows a message's
/// bytes: its value is the message's summary (the target's text; an empty
/// or failed pane says so in HEXE's words) and the Render view, which
/// shows a page and no bytes, is not the selected one.
fn shows_a_message(view: &View, node: &crate::tree::Node) -> bool {
    if !matches!(node.role, Role::RequestView { .. } | Role::ResponseView) {
        return false;
    }
    let loaded = node
        .value
        .as_ref()
        .is_some_and(|v| v.origin == hexe_core::tree::Origin::Target);
    let rendering = view.tree().children(node).iter().any(|list| {
        list.role == Role::TabList
            && view
                .tree()
                .children(list)
                .iter()
                .any(|t| t.label.text == "render" && t.state.contains(NodeState::SELECTED))
    });
    loaded && !rendering
}

/// True when message node `node` holds the role's bottom bar: a
/// `SearchBox` whose `find.open` resolves in the dispatcher (F5: every
/// message pane offers find).
fn offers_find(view: &View, node: &crate::tree::Node) -> bool {
    view.tree()
        .children(node)
        .iter()
        .any(|c| c.role == Role::SearchBox && view.resolve(c.id, "find.open").is_some())
}

/// The vocabulary problems of `view`'s window tree, each naming `name`.
fn problems(name: &str, view: &View) -> Vec<String> {
    let mut out = Vec::new();
    for n in view.tree().preorder() {
        let text_like = matches!(
            n.role,
            Role::TextInput | Role::Field(FieldKind::Text { .. })
        );
        if text_like && names_a_path(&n.label.text) {
            out.push(format!(
                "{name}: node {} is {} labelled {:?}: a path is a Field(Path)",
                key_path(view, n),
                n.role.name(),
                n.label.text
            ));
        }
        if is_path(&n.role) && view.resolve(n.id, COMPLETE).is_none() {
            out.push(format!(
                "{name}: node {} is a Field(Path) without the `{COMPLETE}` action",
                key_path(view, n)
            ));
        }
        if shows_a_message(view, n) && !offers_find(view, n) {
            out.push(format!(
                "{name}: node {} shows a message without the bottom bar's `SearchBox` offering `find.open`",
                key_path(view, n)
            ));
        }
        if matches!(n.role, Role::Field(FieldKind::Bool { .. }))
            && in_form_dialog(view, n)
            && view.resolve(n.id, TOGGLE).is_none()
        {
            out.push(format!(
                "{name}: node {} is a Field(Bool) in a form dialog without the `{TOGGLE}` action",
                key_path(view, n)
            ));
        }
    }
    out
}

/// The number of `Field(Path)` nodes in `view`.
fn path_fields(view: &View) -> usize {
    view.tree().preorder().filter(|n| is_path(&n.role)).count()
}

/// The number of `Field(Bool)` nodes in `view`.
fn bool_fields(view: &View) -> usize {
    view.tree()
        .preorder()
        .filter(|n| matches!(n.role, Role::Field(FieldKind::Bool { .. })))
        .count()
}

/// Builds a state on a lens app.
type Setup = fn(&mut App);

/// Counts the fields of the kind an extra state must show.
type Count = fn(&View) -> usize;

/// The forms no capture scenario opens: each builds its state on a lens
/// app and must show at least one field of the kind it names (a path
/// field, the subfinder form's bool), so the rules below can see it.
fn extra_states() -> Vec<(&'static str, Setup, Count, &'static str)> {
    vec![
        (
            "jobs/run-form-ffuf",
            |app| {
                app.act(crate::shell::lens::LensView::Tools.action());
                app.state
                    .apply(Action::Jobs(crate::tools::jobs::actions::JobsCmd::New));
                // The tool chips: pick each until the wordlist shows (ffuf).
                for i in 0..16u8 {
                    app.state.apply(Action::Jobs(
                        crate::tools::jobs::actions::JobsCmd::FormTool(i),
                    ));
                    if app.state.window_view().is_some_and(|v| path_fields(&v) > 0) {
                        break;
                    }
                }
            },
            path_fields,
            "Field(Path)",
        ),
        (
            "jobs/run-form-subfinder",
            |app| {
                app.act(crate::shell::lens::LensView::Tools.action());
                app.state
                    .apply(Action::Jobs(crate::tools::jobs::actions::JobsCmd::New));
                // Pick each tool until the `All sources` bool shows (subfinder).
                for i in 0..16u8 {
                    app.state.apply(Action::Jobs(
                        crate::tools::jobs::actions::JobsCmd::FormTool(i),
                    ));
                    if app.state.window_view().is_some_and(|v| bool_fields(&v) > 0) {
                        break;
                    }
                }
            },
            bool_fields,
            "Field(Bool)",
        ),
        (
            "map/import-scan",
            |app| {
                app.state
                    .apply(Action::Target(crate::action::TargetCmd::ServicesImport));
            },
            path_fields,
            "Field(Path)",
        ),
        (
            "shell/save-to-file",
            |app| {
                app.state.overlay = Some(crate::app::Overlay::GoToId(
                    crate::shell::quick_menu::GoToPrompt {
                        input: crate::line_input::LineInput::with_text("/tmp/sav"),
                        kind: crate::shell::quick_menu::PromptKind::SaveFile,
                        ..Default::default()
                    },
                ));
            },
            path_fields,
            "Field(Path)",
        ),
        (
            // QA-3069: the recipe form's path argument. No built-in
            // operation declares a Path argument (only plugin operations
            // can), so a test op's registry is injected (TX-T10's way).
            "transmuter/recipe-path-arg",
            |app| {
                let op: Arc<dyn OpDef> = Arc::new(PathArgOp);
                let registry = OpRegistry::with(vec![op]).expect("the fixture registry");
                app.state
                    .tools
                    .builtin_mut(ToolId::Transmuter)
                    .and_then(|t| t.as_any_mut())
                    .and_then(|a| a.downcast_mut::<Transmuter>())
                    .map(Transmuter::recipe_view_mut)
                    .expect("the transmuter")
                    .set_ops(registry);
                app.act(Action::SelectTab(ToolId::Transmuter.tab()));
                app.act(Action::Transmuter(TransmuterCmd::ShowRecipe));
                app.act(Action::Transmuter(TransmuterCmd::Recipe(RecipeCmd::Add(
                    PATH_ARG_OP_ID,
                ))));
                app.act(Action::Transmuter(TransmuterCmd::Recipe(
                    RecipeCmd::EditArg,
                )));
            },
            path_fields,
            "Field(Path)",
        ),
    ]
}

/// Rule 12's tree vocabulary over every tree the testkit builds.
#[test]
fn path_fields_are_field_path_and_complete() {
    let rt = runtime();
    let _guard = rt.enter();
    let prev = quiet_panics();
    let mut failures = Vec::new();
    let mut walked = 0usize;
    let mut messages = 0usize;
    for s in scenarios() {
        let Some(&(w, h)) = s.sizes.first() else {
            continue;
        };
        let name = format!("{}__{}", s.view, s.state);
        let view = panic::catch_unwind(AssertUnwindSafe(|| {
            let mut app = App::sized(w, h);
            app.lens();
            (s.setup)(&mut app);
            app.resize(w, h).settle();
            app.state.window_view()
        }));
        // A scenario that cannot be built is the capture check's to
        // report, not this test's.
        if let Ok(Some(view)) = view {
            walked += 1;
            messages += view
                .tree()
                .preorder()
                .filter(|n| shows_a_message(&view, n))
                .count();
            failures.extend(problems(&name, &view));
        }
    }
    for (name, setup, count, what) in extra_states() {
        let view = panic::catch_unwind(AssertUnwindSafe(|| {
            let mut app = App::sized(120, 40);
            app.lens();
            setup(&mut app);
            app.settle();
            app.state.window_view()
        }));
        match view {
            Ok(Some(view)) => {
                if count(&view) == 0 {
                    failures.push(format!("{name}: no {what} in the tree"));
                }
                failures.extend(problems(name, &view));
            }
            _ => failures.push(format!("{name}: could not be built")),
        }
    }
    panic::set_hook(prev);
    assert!(walked > 100, "only {walked} scenario trees walked");
    // F5: the find rule saw the message panes of many views.
    assert!(messages > 20, "only {messages} shown messages walked");
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

#[test]
fn path_words_are_whole_words() {
    for yes in [
        "Wordlist",
        "Save to file",
        "Path",
        "Output dir",
        "CA directory",
    ] {
        assert!(names_a_path(yes), "{yes}");
    }
    for no in ["Direction", "Profile", "Filter", "Value", "Target"] {
        assert!(!names_a_path(no), "{no}");
    }
}
