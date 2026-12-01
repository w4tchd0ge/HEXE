//! QA J5 review: the four UX fix-nows (`docs/ux/settings.md` §16.8), the
//! guard on undo and on raw text, and secrets in `Debug` of the write path.

use super::*;

/// UX §16.8 #1: with the settings list focused, the status bar reads
/// `Settings › <section>`, not `Settings › Settings`.
#[test]
fn the_breadcrumb_names_the_section() {
    let dir = dir_with(None);
    let (mut app, _f) = app_on(dir.path(), 200, 60);
    open(&mut app, SectionId::Mouse);
    select(&mut app, "Scroll lines");
    app.tick(10_000);
    let screen = app.screen();
    let status = screen.lines().last().unwrap_or_default();
    assert!(status.starts_with(" Settings › Mouse"), "{status}");
    assert_eq!(
        app.state.tools[ToolId::Settings.index()].focused_title(),
        "Mouse"
    );
}

/// UX §16.8 #2: rows hidden below get a `↓ N more` cue on the Settings
/// pane; scrolled to the end, the cue is gone.
#[test]
fn the_settings_pane_shows_how_many_rows_are_hidden() {
    let dir = dir_with(None);
    let (mut app, _f) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Render);
    app.keys("right");
    let cue = |screen: &str| {
        // Right of the Sections pane (its own cue sits at the left).
        screen
            .lines()
            .filter(|l| l.contains('┗') || l.contains('┃'))
            .any(|l| l.chars().skip(22).collect::<String>().contains(" more "))
    };
    assert!(cue(&app.screen()), "{}", app.screen());
    let last = schema::settings_in(SectionId::Render)
        .last()
        .map(|s| s.label)
        .unwrap();
    select(&mut app, last);
    assert_screen!(app, "settings_render_end");
    assert!(!cue(&app.screen()), "{}", app.screen());
}

/// UX §16.8 #4: a selected problem shows its whole message and what Enter
/// does; the hint says `go to`, not `run`.
#[test]
fn the_problems_footer_shows_the_whole_message() {
    let dir = dir_with(Some("[ui]\ntheme = \"sepia\"\n"));
    let (mut app, _f) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Problems);
    app.keys("right");
    app.tick(10_000);
    let screen = app.screen();
    assert!(screen.contains("Enter goes to Display › Theme"), "{screen}");
    assert!(screen.contains("using auto"), "{screen}");
    let status = screen.lines().last().unwrap_or_default();
    assert!(status.contains("go to"), "{status}");
    assert!(!status.contains("Enter run"), "{status}");
    assert_screen!(app, "settings_problem_footer");
}

/// §5.4/§6.5: undoing back onto an unsafe value asks again; a trailing
/// comment in raw text cannot hide the unsafe value from the guard.
#[test]
fn undo_onto_an_unsafe_value_asks_again() {
    let dir = dir_with(None);
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Proxy);
    select(&mut app, "Verify upstream TLS");
    app.keys("space tab enter");
    fake.run(&mut app);
    assert!(file(dir.path()).contains("upstream_tls_verify = false"));
    // Reset to the (safe) default never asks.
    app.act(Action::Settings(SettingsCmd::Reset));
    app.settle();
    assert!(app.state.overlay.is_none());
    fake.run(&mut app);
    assert!(!file(dir.path()).contains("upstream_tls_verify"));
    // Undo of the reset lands on `false` again: it asks; Esc writes nothing.
    app.keys("ctrl+z");
    let Some(Overlay::Dialog(d)) = &app.state.overlay else {
        panic!("undo did not ask: {:?}", app.state.overlay);
    };
    assert_eq!(d.title, "Stop verifying upstream certificates?");
    app.keys("esc");
    fake.run(&mut app);
    assert!(!file(dir.path()).contains("upstream_tls_verify"));
    // QA-170: the cancelled undo stays on the stack: Ctrl+Z asks again,
    // and confirming applies it (no "changed meanwhile").
    app.keys("ctrl+z");
    let Some(Overlay::Dialog(d)) = &app.state.overlay else {
        panic!(
            "undo did not ask again: {:?} {}",
            app.state.overlay,
            app.toast()
        );
    };
    assert_eq!(d.title, "Stop verifying upstream certificates?");
    app.keys("tab enter");
    fake.run(&mut app);
    assert!(file(dir.path()).contains("upstream_tls_verify = false"));
    assert!(!app.toast().contains("meanwhile"), "{}", app.toast());

    let s = schema::find(&["proxy"], "upstream_tls_verify").unwrap();
    let v = Val::landing(&EditValue::Raw("false # still false".into()));
    assert_eq!(v, Val::Bool(false));
    assert!(guard_trips(s, &v).is_some());
}

/// Secrets never reach `Debug` through the write path: the typed text, the
/// expected raw value, the conflict value and the input's text.
#[test]
fn the_write_path_debug_hides_secrets() {
    let t = schema::find(&["oracle"], "token").unwrap();
    let w = Write {
        target: Target::of(t),
        op: EditOp::Set(EditValue::Str("n3w-t0ken".into())),
        origin: Origin::Input("n3w-t0ken".into()),
        expect: Some("\"old-s3cr3t\"".into()),
        also: Vec::new(),
        say: None,
    };
    let undo = Undo {
        target: Target::of(t),
        before: Some("\"old-s3cr3t\"".into()),
        after: Some("\"n3w-t0ken\"".into()),
        also: Vec::new(),
        restore: None,
    };
    let shown = format!(
        "{w:?} {:?}",
        Pending::Write(Box::new(w.clone()), Some(Box::new(undo)))
    );
    assert!(
        !shown.contains("t0ken") && !shown.contains("s3cr3t"),
        "{shown}"
    );
    let i = Input {
        target: Target::of(t),
        line: LineInput::new("n3w-t0ken"),
        expect: Some("\"old-s3cr3t\"".into()),
        error: None,
        conflict: Some(Some("\"other-s3cr3t\"".into())),
        adding: None,
    };
    let shown = format!("{i:?}");
    assert!(
        !shown.contains("t0ken") && !shown.contains("s3cr3t"),
        "{shown}"
    );
}

/// Playtest B10 (QA-2328): during the tutorial's preview the footer never
/// names a line of `config.toml` (nothing is written there); outside it,
/// it does.
#[test]
fn the_preview_footer_never_claims_a_config_line() {
    let dir = dir_with(Some("[mouse]\nscroll_lines = 5\n"));
    let (mut app, _f) = app_on(dir.path(), 200, 60);
    open(&mut app, SectionId::Mouse);
    select(&mut app, "Scroll lines");
    assert!(
        app.screen().contains("set in config.toml:2"),
        "{}",
        app.screen()
    );
    if let Some(t) = app
        .state
        .tools
        .get_mut(ToolId::Settings.index())
        .and_then(|t| t.tutorial_mut())
    {
        t.tutorial_preview(true);
    }
    app.state.dirty = true;
    app.settle();
    let screen = app.screen();
    assert!(!screen.contains("set in config.toml"), "{screen}");
    assert!(
        screen.contains("previewed · config.toml is not written"),
        "{screen}"
    );
}
