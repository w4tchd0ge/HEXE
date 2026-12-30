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
//!   (the message role's `SearchBox` offering `find.open`, F5), or
//! - the focus is in a one-line text field the view does not hand over
//!   for the larger editor ([`crate::tools::ToolView::text_field`],
//!   PT042-A), or one that is drawn nowhere as its node, so a double click
//!   could not open it, or
//! - a field answers a double click with anything but `field.expand`, once
//!   (one gesture, one resolver: `docs/ux/search-menu.md` §6). Each scenario is asked as it is and again after
//!   `find.open`, which opens most views' filter.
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
use crate::tools::settings::Settings;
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
        // One gesture, one resolver: a field offers `field.expand` once,
        // and never the search menu beside it (`docs/ux/search-menu.md` §6).
        let offers = |name: &str| n.actions.iter().filter(|a| a.name.as_str() == name).count();
        let field = crate::ui::roles::field::larger(&n.role).is_some()
            && !n.state.contains(NodeState::DISABLED);
        if offers(crate::ui::roles::field::EXPAND) != usize::from(field) {
            out.push(format!(
                "{name}: node {} ({}) offers `field.expand` {} times",
                key_path(view, n),
                n.role.name(),
                offers(crate::ui::roles::field::EXPAND)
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

/// Why the focused one-line text field of `app` cannot be enlarged, if the
/// focus is in one: by the action (the view holds it) and by a double
/// click (its node is on screen). `None` also when no field has the focus.
fn unenlarged(app: &mut App) -> Option<String> {
    use crate::ui::roles::field::{larger, EXPAND};
    if app.state.overlay.is_some() || app.state.scry.is_some() || app.state.rail_focused() {
        return None;
    }
    let view = app.state.ui_view()?;
    let node = view.focus().last().copied()?.clone();
    larger(&node.role)?;
    let path = key_path(&view, &node);
    if view.resolve(node.id, EXPAND).is_none() {
        return Some(format!("{path} does not offer `{EXPAND}`"));
    }
    if app.state.text_field().is_none() {
        return Some(format!("{path}: the view's `text_field` does not name it"));
    }
    let spot = app
        .hits()
        .layout()
        .iter()
        .find(|(r, id, _)| *id == node.id && app.state.field_at(app.hits(), r.x, r.y))
        .map(|(r, _, _)| *r)
        .or_else(|| app.hits().text_field_rects().first().copied())
        .filter(|r| r.area() > 0)
        .map(|r| (r.x, r.y));
    let Some((x, y)) = spot else {
        return Some(format!(
            "{path} is drawn, but not recorded (no double click)"
        ));
    };
    double_click_problem(app, x, y).map(|p| format!("{path}: {p}"))
}

/// Why a double click on the text field at a cell is not one thing: its
/// second press must dispatch `field.expand` and nothing else, open one
/// box, and a double click in that box must open no other. Leaves `app`
/// with the box closed.
fn double_click_problem(app: &mut App, x: u16, y: u16) -> Option<String> {
    use crate::app::Overlay;
    app.tick(2_000);
    let before = app.state.applied.len();
    app.dbl(x, y);
    // The first press focuses (or says nothing); the second is the one.
    let ran = app.state.applied.get(before..).unwrap_or_default().to_vec();
    let expands = ran.iter().filter(|a| **a == Action::FieldExpand).count();
    if ran.len() > 2 || expands != 1 || ran.last() != Some(&Action::FieldExpand) {
        return Some(format!(
            "a double click ran {ran:?}, not `field.expand` once"
        ));
    }
    let nested = |app: &App| match &app.state.overlay {
        Some(Overlay::Field(ed)) => Some(ed.beneath.is_some()),
        _ => None,
    };
    if nested(app) != Some(false) {
        return Some("a double click did not open the one box".to_owned());
    }
    let (w, h) = app.size();
    app.tick(2_000).dbl(w / 2, h / 2);
    let after = nested(app);
    app.keys("esc").settle();
    (after != Some(false)).then(|| "a double click in the box opened another".to_owned())
}

/// [`unenlarged`] as `app` is and after `find.open`; `fields` counts the
/// fields seen.
fn text_field_problems(name: &str, app: &mut App, fields: &mut usize) -> Vec<String> {
    let mut out = Vec::new();
    for step in ["", " + find.open"] {
        if !step.is_empty() {
            app.keys("ctrl+f").settle();
        }
        *fields += usize::from(app.state.text_field().is_some());
        out.extend(unenlarged(app).map(|p| format!("{name}{step}: {p}")));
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

/// 1 if the focus is in a one-line text field.
fn text_focused(view: &View) -> usize {
    use crate::ui::roles::field::larger;
    let last = view.focus().last().copied();
    usize::from(last.is_some_and(|n| larger(&n.role).is_some()))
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
            "map/import-api",
            |app| {
                app.state
                    .apply(Action::Target(crate::action::TargetCmd::ImportApi));
            },
            path_fields,
            "Field(Path)",
        ),
        (
            // Drawn masked by hand: only `text_field` says it is a secret.
            "settings/upstream-password",
            |app| {
                let tool = Settings::typing_upstream_password("SENTINEL");
                if let Some(slot) = app.state.tools.get_mut(ToolId::Settings.index()) {
                    *slot = Box::new(tool);
                }
                app.act(Action::SelectTab(ToolId::Settings.tab()));
            },
            text_focused,
            "focused text field",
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
        (
            // The export dialog's path row (rule 12): a `Field(Path)` that
            // completes on Tab, like every other path input. No capture
            // scenario opens it, so the rule would be invisible without this.
            "findings/export-dialog",
            |app| {
                app.act(Action::SelectTab(ToolId::Findings.tab()));
                app.act(Action::Findings(
                    crate::tools::findings::actions::FindingsCmd::Export,
                ));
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
    let mut fields = 0usize;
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
            let view = app.state.window_view();
            let mut n = 0;
            let bad = text_field_problems(&name, &mut app, &mut n);
            view.map(|v| (v, bad, n))
        }));
        // A scenario that cannot be built is the capture check's to
        // report, not this test's.
        if let Ok(Some((view, bad, n))) = view {
            walked += 1;
            fields += n;
            failures.extend(bad);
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
            let view = app.state.window_view();
            let mut n = 0;
            let bad = text_field_problems(name, &mut app, &mut n);
            view.map(|v| (v, bad))
        }));
        match view {
            Ok(Some((view, bad))) => {
                failures.extend(bad);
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
    assert!(fields > 40, "only {fields} text fields with the keys seen");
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
