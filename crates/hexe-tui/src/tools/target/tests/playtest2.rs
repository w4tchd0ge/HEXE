//! Second playtest (2026-11-20 run 2) regressions in Target's forms.

use super::*;
use crate::action::JobsCmd;
use crate::testkit::App;

fn target_mut(app: &mut App) -> &mut Target {
    match app
        .state
        .tools
        .get_mut(ToolId::Target.index())
        .and_then(|t| t.as_any_mut())
        .and_then(|a| a.downcast_mut::<Target>())
    {
        Some(t) => t,
        None => panic!("no Target"),
    }
}

/// Which field a Target form has focus on, as an index of its own order.
fn form_focus(app: &mut App) -> usize {
    match &target_mut(app).modal {
        Some(Modal::Cred(f)) => creds::CredField::ALL
            .iter()
            .position(|x| *x == f.focus)
            .unwrap_or(usize::MAX),
        Some(Modal::Rule(f)) => scope::Field::ALL
            .iter()
            .position(|x| *x == f.focus)
            .unwrap_or(usize::MAX),
        _ => usize::MAX,
    }
}

/// QA-2358: in every multi-field form, `Tab` / `Shift+Tab` cycle all the
/// fields and never hand focus to the lens rail (which let the next keys
/// type into the visible Label field while the user believed they were in
/// the Password field). Both shells, the rail shown (160 cells).
#[test]
fn tab_and_shift_tab_cycle_every_field_of_every_form() {
    for lens in [true, false] {
        for form in ["cred", "rule"] {
            let mut app = App::sized(160, 45);
            if lens {
                app.lens();
            } else {
                app.classic();
            }
            app.state.active = ToolId::Target.tab();
            let n = {
                let t = target_mut(&mut app);
                // The last pane focused: the place where Tab used to leave
                // the tool for the rail.
                let last = t.panes().specs().len().saturating_sub(1);
                let _ = t.focus_pane(last);
                match form {
                    "cred" => {
                        t.view = View::Credentials;
                        t.modal = Some(Modal::Cred(Box::default()));
                        creds::CredField::ALL.len()
                    }
                    _ => {
                        t.view = View::Scope;
                        t.modal = Some(Modal::Rule(Box::new(scope::RuleForm::new(
                            scope::RuleKind::Include,
                        ))));
                        scope::Field::ALL.len()
                    }
                }
            };
            app.state.dirty = true;
            app.settle();
            let start = form_focus(&mut app);
            let mut seen = vec![start];
            for _ in 0..n {
                app.keys("tab").settle();
                assert!(!app.state.rail.focused, "{form} lens={lens}: rail took Tab");
                assert!(target_mut(&mut app).modal.is_some(), "{form}: form closed");
                seen.push(form_focus(&mut app));
            }
            // The form's own order (a kind may hide a field): Tab visits
            // distinct fields, then wraps to where it started.
            let cycle = seen
                .iter()
                .skip(1)
                .position(|f| *f == start)
                .map(|i| i + 1)
                .unwrap_or_else(|| panic!("{form} lens={lens}: no wrap in {seen:?}"));
            let mut distinct: Vec<usize> = seen.iter().take(cycle).copied().collect();
            distinct.sort_unstable();
            distinct.dedup();
            assert_eq!(distinct.len(), cycle, "{form} lens={lens}: {seen:?}");
            assert!(cycle >= 4, "{form}: {seen:?}");
            let before = *seen.get(n - 1).unwrap_or(&usize::MAX);
            app.keys("shift+tab").settle();
            assert!(!app.state.rail.focused);
            assert_eq!(form_focus(&mut app), before, "{form}: Shift+Tab goes back");
        }
    }
}

/// QA-2358: the Run a tool form keeps Tab too (lens shell, rail shown).
#[test]
fn the_run_a_tool_form_keeps_tab() {
    let mut app = App::sized(160, 45);
    app.lens();
    app.state.active = ToolId::Tools.tab();
    app.act(Action::Jobs(JobsCmd::New)).settle();
    for _ in 0..4 {
        app.keys("tab").settle();
        assert!(!app.state.rail.focused, "{}", app.screen());
    }
}

/// QA-2358: the credential's secret field is masked on screen; the label
/// field shows what is typed (a secret typed there would be visible, so
/// the field order above is what keeps it out).
#[test]
fn the_secret_field_is_masked() {
    let mut app = App::sized(160, 45);
    app.state.active = ToolId::Target.tab();
    {
        let t = target_mut(&mut app);
        t.view = View::Credentials;
        let mut f = creds::CredForm::new();
        f.focus = creds::CredField::Secret;
        t.modal = Some(Modal::Cred(Box::new(f)));
    }
    app.state.dirty = true;
    app.settle();
    app.keys("s 3 c r 3 t").settle();
    let screen = app.screen();
    assert!(!screen.contains("s3cr3t"), "{screen}");
    assert!(screen.contains("••••••"), "{screen}");
}
