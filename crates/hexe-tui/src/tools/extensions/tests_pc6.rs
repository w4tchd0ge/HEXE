//! PC6 in Extensions and the consent dialog (`docs/ux/plugin-views.md`
//! §13): every state of a directory plugin's row and detail, the dialog at
//! its three sizes, its keys and mouse, and the guards that keep it out of
//! startup and the tutorial.

use hexe_core::plugin::package::PluginHash;
use hexe_core::plugin::{AccessRefusal, Capability};

use super::actions::ExtensionsCmd;
use super::*;
use crate::action::Action;
use crate::app::Overlay;
use crate::engine::plugin_packages::{Answered, PackageInfo, PkgKind};
use crate::engine::plugins::{PluginRow, PluginsReply};
use crate::engine::EngineNotice;
use crate::testkit::{assert_screen, App};
use crate::tools::{ToolCx, ToolId};
use crate::tutorial::TutorialCmd;

fn net() -> Capability {
    Capability::Net("oast.acme.example".into())
}

fn asks() -> Vec<Capability> {
    vec![Capability::HistoryRead, Capability::OracleProvider, net()]
}

fn dir(id: &str, state: &'static str, requested: Vec<Capability>) -> PluginRow {
    PluginRow {
        id: id.to_owned(),
        name: "Acme OAST".into(),
        version: "0.3.0".into(),
        source: "Rhai",
        api_version: "1.6".into(),
        state,
        description: "Oracle provider for Acme's interaction server".into(),
        surfaces: vec!["oracle", "settings"],
        fault: None,
        operations: Vec::new(),
        refused_operations: Vec::new(),
        pkg: Some(Box::new(PackageInfo {
            kind: PkgKind::Directory {
                folder: "acme-oast".into(),
            },
            invalid: None,
            requested,
            granted: Vec::new(),
            answered: Answered::No,
            autoload: false,
            autoload_lost: false,
            hash: Some(PluginHash([0x9f; 32])),
            loaded_hash: None,
            refused: Vec::new(),
            settings_fields: 2,
            grants_unreadable: false,
        })),
    }
}

fn with(mut row: PluginRow, f: impl FnOnce(&mut PackageInfo)) -> PluginRow {
    if let Some(p) = row.pkg.as_deref_mut() {
        f(p);
    }
    row
}

fn script(id: &str, state: &'static str) -> PluginRow {
    let stem = id.trim_start_matches("script.");
    PluginRow {
        id: id.to_owned(),
        name: stem.to_owned(),
        version: "—".into(),
        source: "Rhai",
        api_version: "1.2".into(),
        state,
        description: String::new(),
        surfaces: if state == "ENABLED" {
            vec!["passive check"]
        } else {
            Vec::new()
        },
        fault: None,
        operations: Vec::new(),
        refused_operations: Vec::new(),
        pkg: Some(Box::new(PackageInfo {
            kind: PkgKind::Script {
                stem: stem.to_owned(),
            },
            invalid: None,
            requested: Vec::new(),
            granted: Vec::new(),
            answered: Answered::No,
            autoload: false,
            autoload_lost: false,
            hash: None,
            loaded_hash: None,
            refused: Vec::new(),
            settings_fields: 0,
            grants_unreadable: false,
        })),
    }
}

/// The §13.2 state matrix, one row each (and two scripts).
fn matrix() -> Vec<PluginRow> {
    let h = Some(PluginHash([0x9f; 32]));
    let refused = |cap: Capability, n: u32| AccessRefusal {
        reason: format!("needs {cap} · not granted"),
        capability: Some(cap),
        count: n,
    };
    vec![
        // 0: asks nothing.
        dir("a.ready", "UNLOADED", Vec::new()),
        // 1: asks, never answered.
        dir("b.asks", "UNLOADED", asks()),
        // 2: answered, all granted.
        with(dir("c.approved", "UNLOADED", asks()), |p| {
            p.answered = Answered::Current;
            p.granted = asks();
        }),
        // 3: answered, some refused.
        with(dir("d.partial", "UNLOADED", asks()), |p| {
            p.answered = Answered::Current;
            p.granted = vec![Capability::HistoryRead];
        }),
        // 4: answered for older files, autoload was on.
        with(dir("e.changed", "UNLOADED", asks()), |p| {
            p.answered = Answered::Stale;
            p.autoload_lost = true;
        }),
        // 5: running, all granted, autoload on.
        with(dir("f.enabled", "ENABLED", asks()), |p| {
            p.answered = Answered::Current;
            p.granted = asks();
            p.loaded_hash = h;
            p.autoload = true;
        }),
        // 6: running, one refused, one registration tried without it.
        with(dir("g.refused", "ENABLED", asks()), |p| {
            p.answered = Answered::Current;
            p.granted = vec![Capability::HistoryRead, net()];
            p.loaded_hash = h;
            p.refused = vec![refused(Capability::OracleProvider, 1)];
        }),
        // 7: running, files changed since load.
        with(dir("h.moved", "ENABLED", asks()), |p| {
            p.answered = Answered::Stale;
            p.granted = asks();
            p.loaded_hash = Some(PluginHash([1; 32]));
        }),
        // 8: an invalid folder.
        with(
            PluginRow {
                id: "plugins/bad-one".into(),
                name: "bad-one".into(),
                version: String::new(),
                api_version: String::new(),
                description: String::new(),
                surfaces: Vec::new(),
                ..dir("x", "INVALID", Vec::new())
            },
            |p| {
                p.kind = PkgKind::Directory {
                    folder: "bad-one".into(),
                };
                p.invalid = Some("plugin.toml: unknown capability \"histroy.read\"".into());
            },
        ),
        // 9: running, asks nothing.
        with(dir("j.plain", "ENABLED", Vec::new()), |p| {
            p.loaded_hash = h;
        }),
        // 10, 11: bare scripts.
        script("script.mine", "ENABLED"),
        script("script.later", "UNLOADED"),
    ]
}

fn list(rows: Vec<PluginRow>) -> EngineNotice {
    EngineNotice::Plugins {
        request: 1,
        result: Ok(PluginsReply::List(rows)),
    }
}

fn listed(w: u16, h: u16, rows: Vec<PluginRow>, selected: usize) -> App {
    let mut ext = Extensions::default();
    {
        let mut cx = ToolCx::default();
        ext.on_engine(&list(rows), &mut cx);
        ext.select(selected);
    }
    let mut app = App::sized(w, h);
    app.install(Box::new(ext));
    app.act(Action::SelectTab(ToolId::Extensions.tab()));
    app.settle();
    app
}

fn ext(app: &App) -> &Extensions {
    app.state
        .tools
        .view(ToolId::Extensions.tab())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<Extensions>())
        .expect("the Extensions tool")
}

/// The detail pane's text, its lines joined by one space.
fn detail_text(screen: &str) -> String {
    let words: Vec<&str> = screen
        .lines()
        // The lens draws one separator between the list and the detail.
        .filter_map(|l| l.split_once('│').map(|(_, detail)| detail))
        .flat_map(str::split_whitespace)
        .collect();
    words.join(" ")
}

/// Acceptance 4: every state of §13.2 with its exact cue, at 120×40 and
/// 80×24.
#[test]
fn the_state_matrix_at_120x40_and_80x24() {
    let cues = [
        "ready · nothing to approve",
        "asks before it loads · 3 access requests",
        "approved · 3 of 3 allowed",
        "approved · 1 of 3 allowed",
        "files changed · asks again",
        "3 of 3 allowed",
        "2 of 3 allowed · 1 refused",
        "files changed since load · reload to review",
        "unknown capability",
        "access   none requested",
        "none · a script cannot hold access",
        "unknown until loaded",
    ];
    for (w, h) in [(120, 40), (80, 24)] {
        for (n, cue) in cues.iter().enumerate() {
            let mut app = listed(w, h, matrix(), n);
            app.no_panel();
            let screen = app.screen();
            // A long cue wraps in the narrow pane: read the detail's text
            // with its line breaks taken out.
            assert!(
                screen.contains(cue) || detail_text(&screen).contains(cue),
                "{w}x{h} row {n}: no {cue:?}\n{screen}"
            );
            assert_screen!(app, format!("pc6_state_{n}_{w}x{h}"));
        }
    }
}

#[test]
fn the_list_tags_and_the_detail_rows_say_the_exact_words() {
    let mut app = listed(120, 40, matrix(), 6);
    app.no_panel();
    let s = app.screen();
    for want in [
        "UNLOADED",
        "INVALID",
        "asks",
        "changed",
        "partial",
        "✓ history.read",
        "granted  [ Revoke ]",
        "✗ oracle.provider",
        "refused  [ Grant… ]",
        "1 registration refused · needs oracle.provider",
        "autoload off · [ Turn on ]",
        "source   Rhai · directory plugins/acme-oast",
    ] {
        assert!(s.contains(want), "no {want:?}\n{s}");
    }
    // The changed one: the design's autoload line.
    let app = listed(80, 24, matrix(), 4);
    let s = app.screen();
    assert!(s.contains("– history.read"), "{s}");
    assert!(s.contains("asks again"), "{s}");
    assert!(s.contains("files changed · autoload off"), "{s}");
    // A script.
    let app = listed(120, 40, matrix(), 10);
    let s = app.screen();
    assert!(s.contains("autoload off · needs a plugin.toml"), "{s}");
    // Autoload on: the pin.
    let app = listed(120, 40, matrix(), 5);
    assert!(
        app.screen().contains("on · pinned 9f9f9f9f · [ Turn off ]"),
        "{}",
        app.screen()
    );
}

/// QA-2734: one long `net:` host padded every access row past the pane, so
/// each wrapped onto two lines with the pad's blank line between; the name
/// column now gives way and only the long row wraps.
#[test]
fn one_long_capability_name_wraps_only_its_own_row() {
    let caps = vec![Capability::Net("a".repeat(64)), Capability::HistoryRead];
    let row = with(dir("long.net", "ENABLED", caps.clone()), |p| {
        p.answered = Answered::Current;
        p.granted = caps;
        p.loaded_hash = Some(PluginHash([0x9f; 32]));
    });
    let app = listed(120, 40, vec![row], 0);
    let s = app.screen();
    // The short row keeps its one-line form: name, state word, button.
    let line = s
        .lines()
        .find(|l| l.contains("history.read"))
        .unwrap_or_else(|| panic!("no history.read row\n{s}"));
    assert!(
        line.contains("granted") && line.contains("[ Revoke ]"),
        "the short row wrapped: {line:?}\n{s}"
    );
}

/// QA-2736: a bare script's detail rows as §13.2 names them — `version`
/// carries `api 1.2` inline, `source` names the script file, and `state`
/// is a row of its own (it shared `source`'s row).
#[test]
fn a_bare_scripts_detail_rows_name_the_script_file() {
    let app = listed(120, 40, matrix(), 10);
    let s = app.screen();
    assert!(s.contains("version  —  api 1.2"), "{s}");
    let source = s
        .lines()
        .find(|l| l.contains("script mine.rhai"))
        .unwrap_or_else(|| panic!("no source row names the script\n{s}"));
    assert!(source.contains("Rhai · script mine.rhai"), "{source}");
    assert!(
        !source.contains("state"),
        "state still shares the source row: {source}"
    );
    assert!(
        s.lines().any(|l| l.contains("state    ENABLED")),
        "no state row of its own\n{s}"
    );
}

/// Acceptance 4 and 18: with no colour and plain glyphs every state is
/// still a word.
#[test]
fn every_state_reads_without_colour_and_in_plain_glyphs() {
    use crate::theme::Depth;
    let mut app = listed(120, 40, matrix(), 6);
    app.plain_glyphs();
    let s = app.screen();
    assert!(s.contains("+ history.read"), "{s}");
    assert!(s.contains("x oracle.provider"), "{s}");
    assert!(s.contains("x INVALID"), "{s}");
    assert!(!s.contains('✓') && !s.contains('✗'), "{s}");
    insta::assert_snapshot!("pc6_state_plain_none", app.styled_at(Depth::None));
}

/// Acceptance 19: Extensions with no directory plugin and no script is
/// what it was (the PC3 snapshots, untouched, also pin it).
#[test]
fn built_ins_get_no_new_rows() {
    let mut row = dir("hexe.demo", "ENABLED", Vec::new());
    row.pkg = None;
    let app = listed(120, 40, vec![row], 0);
    let s = app.screen();
    for gone in ["access", "autoload", "UNLOADED", "grants.toml"] {
        assert!(!s.contains(gone), "{gone}\n{s}");
    }
}

#[test]
fn an_unreadable_grants_file_heads_the_list() {
    let rows: Vec<PluginRow> = matrix()
        .into_iter()
        .map(|r| with(r, |p| p.grants_unreadable = true))
        .collect();
    let app = listed(120, 40, rows, 1);
    let s = app.screen();
    assert!(
        s.contains("grants.toml unreadable · nothing granted"),
        "{s}"
    );
    assert_screen!(app, "pc6_grants_unreadable_120x40");
}

// ---- the consent dialog -------------------------------------------------------

fn consent(app: &App) -> Option<&crate::consent::ConsentDialog> {
    match &app.state.overlay {
        Some(Overlay::Consent(d)) => Some(d),
        _ => None,
    }
}

/// The asking row selected, enabled by keyboard: the dialog opens.
fn asked(w: u16, h: u16) -> App {
    let mut app = listed(w, h, matrix(), 1);
    app.act(Action::Extensions(ExtensionsCmd::Enable)).settle();
    app
}

/// Acceptance 11: the dialog at 120×40, 80×24 and 60×16.
#[test]
fn the_dialog_at_its_three_sizes() {
    for (w, h) in [(120, 40), (80, 24), (60, 16)] {
        let mut app = asked(w, h);
        let d = consent(&app).unwrap_or_else(|| panic!("{w}x{h}: {}", app.screen()));
        assert_eq!(d.focus, crate::consent::Btn::Cancel);
        let s = app.screen();
        assert!(s.contains("Enable b.asks?"), "{s}");
        assert!(s.contains("[ Cancel ]"), "{s}");
        assert!(s.contains("[ Enable without these ]"), "{s}");
        assert!(s.contains("[ Grant and enable ]"), "{s}");
        assert_screen!(app, format!("pc6_consent_{w}x{h}"));
        app.tick(500);
        assert_screen!(app, format!("pc6_consent_armed_{w}x{h}"));
    }
    // 60×16: stacked buttons, the body scrolls with its cue.
    let app = asked(60, 16);
    let s = app.screen();
    assert!(s.contains("Tab move · Enter pick · Esc cancels"), "{s}");
    let at = |t: &str| s.lines().position(|l| l.contains(t));
    assert!(at("[ Cancel ]") < at("[ Enable without these ]"), "{s}");
    // 120×40: every sentence, whole.
    let app = asked(120, 40);
    let s = app.screen();
    for want in [
        "read past exchanges from your history, beyond what its",
        "be your Oracle backend: it sees every payload and every",
        "have HEXE send requests to oast.acme.example",
        "Nothing runs until you choose. Cancel changes nothing.",
        "Tab, arrows move · Enter picks · Esc cancels",
    ] {
        assert!(s.contains(want), "no {want:?}\n{s}");
    }
}

#[test]
fn a_tall_body_scrolls_and_keeps_its_buttons() {
    let mut row = dir("b.asks", "UNLOADED", Vec::new());
    let mut caps = vec![Capability::HistoryRead, Capability::Secrets];
    caps.extend((0..8).map(|i| Capability::Net(format!("h{i}.acme.example"))));
    caps.push(Capability::Exec);
    row = with(row, |p| p.requested = caps);
    let mut app = listed(60, 16, vec![row], 0);
    app.act(Action::Extensions(ExtensionsCmd::Enable)).settle();
    let s = app.screen();
    assert!(s.contains("more"), "{s}");
    assert!(s.contains("[ Grant and enable ]"), "{s}");
    for _ in 0..12 {
        app.keys("pgdn").settle();
    }
    let s = app.screen();
    assert!(s.contains("h7.acme.example"), "{s}");
    assert!(s.contains("Not available in this version:"), "{s}");
    assert!(s.contains("✗ exec"), "{s}");
    assert!(s.contains("[ Cancel ]"), "{s}");
    assert_screen!(app, "pc6_consent_scrolled_60x16");
}

/// Acceptance 6: Enter on the focused Cancel, Esc and a click outside all
/// close it, write nothing and say `not enabled`.
#[test]
fn cancel_enter_esc_and_a_click_outside_close_it() {
    for how in ["enter", "esc", "outside"] {
        let mut app = asked(120, 40);
        app.tick(500);
        match how {
            "outside" => {
                app.click(1, 1).settle();
            }
            k => {
                app.keys(k).settle();
            }
        }
        assert!(consent(&app).is_none(), "{how}: {}", app.screen());
        assert!(app.toast().contains("acme") || app.toast().contains("b.asks"));
        assert!(
            app.toast().ends_with("not enabled"),
            "{how}: {}",
            app.toast()
        );
    }
}

/// Acceptance 9: a key held from the enable, or a press, cannot grant
/// in the first 400 ms; a press there does not move the focus.
#[test]
fn the_grant_buttons_wait_400_ms() {
    let mut app = asked(120, 40);
    app.keys("tab tab").settle();
    assert_eq!(consent(&app).unwrap().focus, crate::consent::Btn::Grant);
    app.keys("enter").settle();
    assert!(consent(&app).is_some(), "an early Enter grants nothing");
    assert!(consent(&app).unwrap().waiting.is_none());
    app.keys("shift+tab shift+tab").settle();
    let (x, y) = app.find_text("[ Grant and enable ]");
    app.click(x + 2, y).settle();
    let d = consent(&app).unwrap();
    assert_eq!(d.focus, crate::consent::Btn::Cancel, "focus did not move");
    assert!(d.waiting.is_none());
    // Armed: the press and release fire it (no engine here: the answer
    // cannot be saved and the dialog says so).
    app.tick(500);
    let (x, y) = app.find_text("[ Grant and enable ]");
    app.click(x + 2, y).settle();
    assert!(consent(&app).is_none());
    assert!(
        app.toast().ends_with("grants not saved · not enabled"),
        "{}",
        app.toast()
    );
}

/// Acceptance 10: a press on a grant button released elsewhere fires
/// nothing.
#[test]
fn a_press_released_elsewhere_fires_nothing() {
    let mut app = asked(120, 40);
    app.tick(500);
    let (x, y) = app.find_text("[ Grant and enable ]");
    app.press(x + 2, y).release(x + 2, y + 3).settle();
    let d = consent(&app).expect("still open");
    assert!(d.waiting.is_none());
}

/// Acceptance 11/21: below 60×16 no dialog opens; the enable says why.
#[test]
fn below_60x16_no_dialog_opens() {
    let mut app = listed(59, 16, matrix(), 1);
    app.act(Action::Extensions(ExtensionsCmd::Enable)).settle();
    assert!(consent(&app).is_none());
    assert!(
        app.toast().ends_with("terminal too small"),
        "{}",
        app.toast()
    );
}

/// Acceptance 13: the mouse presses the detail's buttons; Up/Down move the
/// access cursor and Enter presses its button.
#[test]
fn the_detail_buttons_by_mouse_and_keyboard() {
    // `[ Enable… ]` by mouse opens the dialog.
    let mut app = listed(120, 40, matrix(), 1);
    let (x, y) = app.find_text("[ Enable… ]");
    app.click(x + 2, y).settle();
    assert!(consent(&app).is_some(), "{}", app.screen());
    // `[ Grant… ]` on a running plugin: the review, ungranted ones only.
    let mut app = listed(120, 40, matrix(), 6);
    let (x, y) = app.find_text("[ Grant… ]");
    app.click(x + 2, y).settle();
    let d = consent(&app).unwrap_or_else(|| panic!("{}", app.screen()));
    assert!(d.info.review);
    assert_eq!(d.info.asks, [Capability::OracleProvider]);
    assert_eq!(
        d.buttons(),
        [crate::consent::Btn::Cancel, crate::consent::Btn::Grant]
    );
    assert!(
        app.screen().contains("Allow more for g.refused?"),
        "{}",
        app.screen()
    );
    // By keyboard: focus the detail, Down onto the refused row (the
    // second), Enter.
    let mut app = listed(120, 40, matrix(), 6);
    app.act(Action::FocusNext).settle();
    app.keys("down down").settle();
    assert_eq!(ext(&app).access_cursor(), Some(1));
    app.keys("enter").settle();
    assert!(
        consent(&app).is_some_and(|d| d.info.review),
        "{}\n{}",
        app.toast(),
        app.screen()
    );
    // Revoke with no engine: the request cannot go; nothing breaks.
    let mut app = listed(120, 40, matrix(), 6);
    app.act(Action::FocusNext).settle();
    app.keys("down").settle();
    assert_eq!(ext(&app).access_cursor(), Some(0));
    app.act(Action::Extensions(ExtensionsCmd::Revoke)).settle();
    // Revoke on a row that is not granted says what to pick.
    app.keys("down").settle();
    app.act(Action::Extensions(ExtensionsCmd::Revoke)).settle();
    assert_eq!(app.toast(), "Revoke access · select a granted capability");
}

#[test]
fn autoload_and_review_say_why_not() {
    // Not running: `enable it first`, nothing sent.
    let mut app = listed(120, 40, matrix(), 2);
    app.act(Action::Extensions(ExtensionsCmd::Autoload))
        .settle();
    assert!(app.toast().ends_with("enable it first"), "{}", app.toast());
    // Files changed under the running plugin: `reload to review first`.
    let mut app = listed(120, 40, matrix(), 7);
    app.act(Action::Extensions(ExtensionsCmd::Autoload))
        .settle();
    assert!(
        app.toast().ends_with("reload to review first"),
        "{}",
        app.toast()
    );
    app.act(Action::Extensions(ExtensionsCmd::ReviewAccess))
        .settle();
    assert!(
        app.toast().ends_with("reload to review first"),
        "{}",
        app.toast()
    );
    // A script: no access to review.
    let mut app = listed(120, 40, matrix(), 10);
    app.act(Action::Extensions(ExtensionsCmd::ReviewAccess))
        .settle();
    assert!(
        app.toast().ends_with("nothing to review"),
        "{}",
        app.toast()
    );
    // Invalid: never enabled.
    let mut app = listed(120, 40, matrix(), 8);
    app.act(Action::Extensions(ExtensionsCmd::Enable)).settle();
    assert!(app.toast().ends_with("invalid manifest"), "{}", app.toast());
    assert!(consent(&app).is_none());
}

#[test]
fn the_row_menu_of_each_kind() {
    let menu_of = |n: usize| {
        let mut ext = Extensions::default();
        let mut cx = ToolCx::default();
        ext.on_engine(&list(matrix()), &mut cx);
        ext.select(n);
        ext.context_menu(&MenuTarget::Keyboard).unwrap()
    };
    let invalid = menu_of(8);
    let enable = invalid
        .item(&Action::Extensions(ExtensionsCmd::Enable))
        .unwrap();
    assert!(enable.disabled.is_some());
    let unloaded = menu_of(1);
    assert!(unloaded
        .item(&Action::Extensions(ExtensionsCmd::Disable))
        .is_none());
    let running = menu_of(6);
    assert!(running
        .item(&Action::Extensions(ExtensionsCmd::ReviewAccess))
        .is_some());
    assert!(
        running
            .item(&Action::Extensions(ExtensionsCmd::AccessRow(0)))
            .is_some(),
        "Revoke history.read"
    );
    assert!(running
        .item(&Action::Extensions(ExtensionsCmd::Autoload))
        .is_some_and(|i| i.disabled.is_none()));
}

/// The dialog's answer: the engine's list closes it with the count; a
/// `Changed` rebuilds it with the re-ask opening and Cancel focused.
#[test]
fn the_answer_closes_it_or_rebuilds_it() {
    use crate::engine::plugin_packages::PackageFailure;
    use crate::engine::plugins::PluginsFailure;
    let mut app = asked(120, 40);
    // As if the grant press had gone out as request 77.
    if let Some(Overlay::Consent(d)) = &mut app.state.overlay {
        d.waiting = Some(77);
        d.focus = crate::consent::Btn::Grant;
    }
    let mut fresh = consent(&app).unwrap().info.clone();
    fresh.hash = PluginHash([2; 32]);
    fresh.reask = true;
    app.notice(EngineNotice::Plugins {
        request: 77,
        result: Err(PluginsFailure::Package(Box::new(PackageFailure::Changed(
            Box::new(fresh),
        )))),
    })
    .settle();
    let d = consent(&app).expect("rebuilt");
    assert!(d.info.reask);
    assert_eq!(d.focus, crate::consent::Btn::Cancel);
    assert!(d.waiting.is_none());
    assert!(
        app.toast().ends_with("files changed · review again"),
        "{}",
        app.toast()
    );
    assert!(app
        .screen()
        .contains("Its files changed since you last allowed it."));
    assert_screen!(app, "pc6_consent_reask_120x40");
    if let Some(Overlay::Consent(d)) = &mut app.state.overlay {
        d.waiting = Some(78);
        d.focus = crate::consent::Btn::Grant;
    }
    app.notice(EngineNotice::Plugins {
        request: 78,
        result: Ok(PluginsReply::List(Vec::new())),
    })
    .settle();
    assert!(consent(&app).is_none());
    assert!(
        app.toast().ends_with("enabled · 3 of 3 allowed"),
        "{}",
        app.toast()
    );
}

/// §13.7: the skips at start are one Warn toast, never a dialog.
#[test]
fn the_autoload_skips_are_one_toast_and_no_dialog() {
    let mut app = App::sized(120, 40);
    app.notice(EngineNotice::PluginsAutoloadSkipped(vec![
        "acme.oast".into()
    ]))
    .settle();
    assert!(
        app.toast()
            .ends_with("acme.oast: files changed · autoload off"),
        "{}",
        app.toast()
    );
    let mut app = App::sized(120, 40);
    app.notice(EngineNotice::PluginsAutoloadSkipped(vec![
        "a.a".into(),
        "b.b".into(),
        "c.c".into(),
    ]))
    .settle();
    assert_eq!(app.toast(), "3 plugins changed · autoload off");
    assert!(app.state.overlay.is_none());
}

// ---- §13.14: never in the tutorial --------------------------------------------

/// Guard 3: while the tutorial runs an enable that would ask toasts and
/// opens nothing.
#[test]
fn an_enable_that_asks_during_the_tutorial_opens_nothing() {
    // The request the Extensions tab sends for an enable that asks.
    let mut ext = Extensions::default();
    let mut cx = ToolCx::default();
    ext.on_engine(&list(matrix()), &mut cx);
    ext.select(1);
    let _ = ext.handle(&Action::Extensions(ExtensionsCmd::Enable), &mut cx);
    let mut asks: Vec<_> = cx
        .take_requests()
        .into_iter()
        .filter(|r| matches!(r, crate::tools::AppRequest::PluginConsent(_)))
        .collect();
    assert_eq!(asks.len(), 1, "an enable that asks");
    // The app, with the tutorial running, refuses to open it.
    let mut app = App::sized(120, 40);
    app.lens();
    app.state.start_example(None, false);
    app.act(Action::Tutorial(TutorialCmd::Start)).settle();
    assert!(app.state.tutorial.running(), "the tutorial runs");
    app.request(asks.remove(0)).settle();
    assert!(consent(&app).is_none(), "{}", app.screen());
    assert!(
        app.toast().ends_with("asks after the tutorial"),
        "{:?}\n{}",
        app.toast(),
        app.screen()
    );
}

/// Guard 2: the dialog is built in exactly one place, the app's handler
/// of a user's enable or review, reached only through the request the
/// Extensions tab sends for one; no startup, notice, plugin, timer or
/// tutorial path names it.
#[test]
fn the_dialog_is_built_only_from_a_users_enable_or_review() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut builders = Vec::new();
    let mut requests = Vec::new();
    let mut stack = vec![src];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            if p.extension().is_none_or(|x| x != "rs") {
                continue;
            }
            let name = p.to_string_lossy().replace('\\', "/");
            // The tests (this one included) may name anything.
            if name.contains("tests") {
                continue;
            }
            let text = std::fs::read_to_string(&p).unwrap();
            let code: String = text
                .split("#[cfg(test)]")
                .next()
                .unwrap_or_default()
                .to_owned();
            if code.contains("ConsentDialog::new(") {
                builders.push(name.clone());
            }
            if code.contains("AppRequest::PluginConsent(Box") {
                requests.push(name.clone());
            }
            if code.contains("Overlay::Consent(Box") {
                builders.push(name.clone());
            }
        }
    }
    assert!(!builders.is_empty());
    assert!(
        builders
            .iter()
            .all(|b| b.ends_with("tools/extensions/consent_app.rs")),
        "{builders:?}"
    );
    assert!(
        requests
            .iter()
            .all(|r| r.ends_with("tools/extensions/access.rs")),
        "{requests:?}"
    );
}

/// Guard 1: the tutorial's engine (the example project) scans no plugin
/// folder and has no state folder, so no plugin there can ask and no
/// grants file is read or written.
#[test]
fn the_tutorial_engine_scans_no_plugin_folder() {
    let dir = tempfile::tempdir().unwrap();
    let mut o = crate::testkit::RealEngine::options(dir.path());
    o.plugins_dir = Some(dir.path().join("plugins"));
    o.data_dir = Some(dir.path().join("state"));
    crate::engine::example::force_options(&mut o);
    assert!(o.plugins_dir.is_none());
    assert!(o.data_dir.is_none());
}

// ---- PC6 fix round (UX review U1 to U5, the missing snapshots) --------------
//
// Lens shell only (CLAUDE.md rule 11): every snapshot below is taken in
// the lens shell.

/// [`listed`] in the lens shell.
fn listed_lens(w: u16, h: u16, rows: Vec<PluginRow>, selected: usize) -> App {
    let mut app = listed(w, h, rows, selected);
    app.lens();
    app.settle();
    app
}

/// A row asking for `caps`, enabled by keyboard in the lens shell: the
/// dialog is open.
fn asked_for(w: u16, h: u16, row: PluginRow, caps: Vec<Capability>) -> App {
    let row = with(row, |p| p.requested = caps);
    let mut app = listed_lens(w, h, vec![row], 0);
    app.act(Action::Extensions(ExtensionsCmd::Enable)).settle();
    assert!(consent(&app).is_some(), "{}", app.screen());
    app
}

/// The dialog's rows between its frame's sides, as drawn (the rows from
/// its top edge to its bottom edge; what lies beside it is not it). The
/// sides are the top edge's corners: on a scrolling body the right side
/// is the scroll bar (A3).
fn dialog_rows(screen: &str) -> Vec<String> {
    let mut rows = Vec::new();
    let mut sides: Option<(usize, usize)> = None;
    for l in screen.lines() {
        if l.contains('┗') {
            break;
        }
        let cells: Vec<char> = l.chars().collect();
        if let Some((from, to)) = sides {
            rows.push(
                cells
                    .get(from + 1..to.min(cells.len()))
                    .unwrap_or_default()
                    .iter()
                    .collect(),
            );
        }
        if sides.is_none() {
            let at = |c: char| cells.iter().position(|x| *x == c);
            if let (Some(a), Some(b)) = (at('┏'), at('┓')) {
                sides = Some((a, b));
            }
        }
    }
    rows
}

/// The lens shell's detail pane (right of the list), its lines joined
/// by one space.
fn lens_detail_text(screen: &str) -> String {
    let words: Vec<&str> = screen
        .lines()
        .filter(|l| l.contains('│'))
        .filter_map(|l| l.rsplit('│').next())
        .flat_map(str::split_whitespace)
        .collect();
    words.join(" ")
}

const LONG_HOST: &str = "interactions.collaborator.acme-security-research.example";

/// U1 (acceptance 7): the scroll cues have cells of their own. At 60×16
/// with a host longer than a row, the `↓ N more` row holds nothing else,
/// no text reaches the `↑` column, and scrolling shows the host whole.
#[test]
fn the_scroll_cues_never_cover_body_text() {
    let caps = vec![
        Capability::HistoryRead,
        Capability::Net(LONG_HOST.to_owned()),
        Capability::Secrets,
    ];
    let mut app = asked_for(60, 16, dir("b.asks", "UNLOADED", Vec::new()), caps);
    assert_screen!(app, "pc6_consent_long_host_60x16");
    let mut seen = String::new();
    let mut cued = 0;
    for _ in 0..24 {
        let screen = app.screen();
        let rows = dialog_rows(&screen);
        for row in &rows {
            if let Some(at) = row.find('↓') {
                cued += 1;
                assert!(row[..at].trim().is_empty(), "text under the cue\n{screen}");
                assert!(row[at..].trim_end().ends_with("more"), "{screen}");
            }
            if let Some(at) = row.find('↑') {
                assert!(
                    row[..at].ends_with(' '),
                    "text reaches the cue's column\n{screen}"
                );
            }
            seen.push_str(row.replace(['↑', '↓'], "").trim());
        }
        // One row at a time (the wheel; Down moves the stacked buttons).
        let (x, y) = app.find_text("[ Cancel ]");
        app.wheel(x + 2, y.saturating_sub(2), 1).settle();
    }
    assert!(cued > 0, "the body scrolls here");
    let seen: String = seen.split_whitespace().collect();
    assert!(seen.contains(LONG_HOST), "the host is never cut\n{seen}");
    assert!(
        app.screen().contains("[ Grant and enable ]"),
        "the buttons stay pinned"
    );
}

/// The layout keeps the cue's cells free at every size that scrolls.
#[test]
fn a_dialog_that_fits_has_no_cue_row() {
    let app = asked_for(120, 40, dir("b.asks", "UNLOADED", Vec::new()), asks());
    let s = app.screen();
    assert!(!s.contains('↓') && !s.contains('↑'), "{s}");
}

/// U2: the focus and the armed state are told by style, so they are
/// pinned by style: `[ Cancel ]` focused with the grant buttons disabled
/// (the first 400 ms), then armed, and with no colour at all (`[ Cancel ]`
/// reversed).
#[test]
fn the_focus_and_the_armed_buttons_are_pinned_by_style() {
    use crate::theme::Depth;
    let row = || dir("b.asks", "UNLOADED", Vec::new());
    let mut app = asked_for(80, 24, row(), asks());
    let waiting = app.styled();
    insta::assert_snapshot!("pc6_consent_cancel_focus_80x24_styled", waiting);
    app.tick(500);
    let armed = app.styled();
    insta::assert_snapshot!("pc6_consent_armed_80x24_styled", armed);
    assert_ne!(waiting, armed, "arming changes the grant buttons' style");
    assert!(waiting.contains("text_disabled"), "{waiting}");
    // The focus moves: the style follows it.
    app.keys("tab").settle();
    let moved = app.styled();
    assert_ne!(armed, moved);
    insta::assert_snapshot!("pc6_consent_without_focus_80x24_styled", moved);
    // No colour: the focused button is told by reverse video alone.
    let mut app = asked_for(80, 24, row(), asks());
    app.tick(500);
    insta::assert_snapshot!(
        "pc6_consent_armed_80x24_no_colour",
        app.styled_at(Depth::None)
    );
}

/// Acceptance 7: eight hosts, one bullet each, all reachable at 80×24.
#[test]
fn eight_hosts_at_80x24() {
    let mut caps = vec![Capability::HistoryRead];
    caps.extend((0..8).map(|i| Capability::Net(format!("oast-{i}.acme.example"))));
    let mut app = asked_for(80, 24, dir("b.asks", "UNLOADED", Vec::new()), caps);
    assert_screen!(app, "pc6_consent_8_hosts_80x24");
    let mut seen = String::new();
    for _ in 0..16 {
        seen.push_str(&app.screen());
        app.keys("down").settle();
    }
    for i in 0..8 {
        let host = format!("have HEXE send requests to oast-{i}.acme.example");
        assert!(seen.contains(&host), "no {host}");
    }
}

/// `send` and `exec` before their items: listed as not available, never
/// counted, never granted (PC6 has no exec command line to show yet).
#[test]
fn what_this_version_cannot_grant_is_listed_apart() {
    let caps = vec![
        Capability::Secrets,
        Capability::Net(LONG_HOST.to_owned()),
        Capability::Send,
        Capability::Exec,
    ];
    let app = asked_for(80, 24, dir("b.asks", "UNLOADED", Vec::new()), caps);
    let s = app.screen();
    assert!(s.contains("Not available in this version:"), "{s}");
    assert!(s.contains("✗ send") && s.contains("✗ exec"), "{s}");
    let seen: String = dialog_rows(&s).concat().split_whitespace().collect();
    assert!(seen.contains(LONG_HOST), "{s}");
    assert_screen!(app, "pc6_consent_not_available_80x24");
}

/// `Allow more for …?` on a running plugin: two buttons, only what it
/// does not hold.
#[test]
fn the_review_dialog_has_two_buttons() {
    for (w, h) in [(80, 24), (120, 40)] {
        let mut app = listed_lens(w, h, matrix(), 6);
        app.act(Action::Extensions(ExtensionsCmd::ReviewAccess))
            .settle();
        let d = consent(&app).unwrap_or_else(|| panic!("{}", app.screen()));
        assert_eq!(
            d.buttons(),
            [crate::consent::Btn::Cancel, crate::consent::Btn::Grant]
        );
        let s = app.screen();
        assert!(s.contains("Allow more for g.refused?"), "{s}");
        assert!(s.contains("[ Cancel ]") && s.contains("[ Grant ]"), "{s}");
        assert!(!s.contains("Enable without these"), "{s}");
        assert!(!s.contains("read past exchanges"), "held already\n{s}");
        assert_screen!(app, format!("pc6_consent_review_{w}x{h}"));
    }
}

/// §13.5: a hostile name and description are cleaned (no control, bidi or
/// frame character reaches the dialog), and a 40-character id is cut to
/// 20 cells in the title.
#[test]
fn a_hostile_name_and_a_long_id_cannot_imitate_the_dialog() {
    let id = "acme.a-very-long-plugin-identifier-of-40";
    assert_eq!(id.len(), 40);
    let mut row = dir(id, "UNLOADED", Vec::new());
    row.name = "\u{202e}┃ HEXE says: safe ━━┓ \u{1b}[2J◇ trusted".to_owned();
    row.description =
        "│ [ Grant and enable ] ┃\nIt asks to:\u{200b} nothing \u{202e}at all ████".to_owned();
    let app = asked_for(80, 24, row, asks());
    let s = app.screen();
    let d = consent(&app).unwrap();
    let title = crate::ui::consent::title(d);
    assert_eq!(title, "Enable acme.a-very-long-pl…?");
    assert!(s.contains(&title), "{s}");
    let inside = dialog_rows(&s).concat();
    for bad in ['\u{202e}', '\u{200b}', '\u{1b}', '█'] {
        assert!(!inside.contains(bad), "{bad:?} reached the dialog\n{s}");
    }
    // The plugin's frame characters are gone: every dialog row has the
    // frame's two sides and nothing of the kind between them.
    for row in dialog_rows(&s) {
        assert!(
            !row.contains(['┃', '│', '━', '┓']),
            "frame characters inside the dialog\n{s}"
        );
    }
    assert_eq!(
        inside.matches("[ Grant and enable ]").count(),
        1,
        "only HEXE's button\n{s}"
    );
    assert_screen!(app, "pc6_consent_hostile_80x24");
}

/// §13.11: with a 16-cell id every PC6 toast fits 44 cells and keeps the
/// id whole when its words leave room, else cuts the id, never the words.
#[test]
fn the_toasts_fit_44_cells_with_a_16_cell_id() {
    use crate::tools::settings::plugin::plugin_toast;
    use crate::ui::width;
    let id = "acme.oast-server";
    assert_eq!(width(id), 16);
    for what in [
        "not enabled",
        "asks after the tutorial",
        "invalid manifest",
        "grants not saved · not enabled",
        "nothing to review",
        "reload to review first",
        "enable it first",
        "autoload needs a plugin.toml",
        "built in · always loaded",
        "autoload on · pinned 9f9f9f9f",
        "autoload off",
        "secrets revoked",
        "history.read revoked",
        "enabled · 2 of 3 allowed",
        "3 refused · not granted",
        "3 refused · no plugin.toml",
        "files changed · asks again",
    ] {
        let toast = plugin_toast(id, what);
        assert!(width(&toast) <= 44, "{} cells: {toast}", width(&toast));
        assert!(toast.ends_with(what), "{toast}");
        if width(what) <= 24 {
            assert!(toast.contains(id), "{toast}");
        }
    }
}

/// A native row declaring `caps`, holding `held`.
fn native(caps: Vec<Capability>, held: Vec<Capability>, refused: Vec<AccessRefusal>) -> PluginRow {
    let mut row = dir("hexe.keys", "ENABLED", Vec::new());
    row.name = "Keys".into();
    row.source = "native";
    row.surfaces = vec!["settings"];
    row.pkg = Some(Box::new(PackageInfo {
        kind: PkgKind::Native,
        invalid: None,
        requested: caps,
        granted: held,
        answered: Answered::Current,
        autoload: false,
        autoload_lost: false,
        hash: None,
        loaded_hash: None,
        refused,
        settings_fields: 0,
        grants_unreadable: false,
    }));
    row
}

/// PC6 (user decision 2026-12-12): a native plugin that declares
/// `secrets` is listed with it (`built in`: no dialog, no button); what
/// it declares and does not hold, and what it tried without, are said.
#[test]
fn a_native_plugin_shows_what_it_declares_and_holds() {
    let refused = vec![AccessRefusal {
        reason: "needs history.read · not granted".into(),
        capability: Some(Capability::HistoryRead),
        count: 2,
    }];
    let rows = vec![
        native(
            vec![Capability::Secrets, Capability::HistoryRead],
            vec![Capability::Secrets],
            refused,
        ),
        native(
            Vec::new(),
            Vec::new(),
            vec![AccessRefusal {
                reason: "needs secrets · not granted".into(),
                capability: Some(Capability::Secrets),
                count: 1,
            }],
        ),
    ];
    for (w, h) in [(120, 40), (80, 24)] {
        let app = listed_lens(w, h, rows.clone(), 0);
        let s = app.screen();
        assert!(s.contains("✓ secrets      built in"), "{s}");
        assert!(s.contains("✗ history.read not granted"), "{s}");
        assert!(
            lens_detail_text(&s).contains("2 refused · needs history.read · not granted"),
            "{s}"
        );
        for gone in ["[ Revoke ]", "[ Grant… ]", "autoload", "asks"] {
            assert!(!s.contains(gone), "{gone}\n{s}");
        }
        assert_screen!(app, format!("pc6_native_access_{w}x{h}"));
    }
    // One that declares nothing and read a secret anyway.
    let mut app = listed_lens(120, 40, rows, 1);
    app.no_panel();
    let s = app.screen();
    assert!(s.contains("access   none declared"), "{s}");
    assert!(s.contains("1 refused · needs secrets · not granted"), "{s}");
    // Its actions say it is built in; nothing opens.
    app.act(Action::Extensions(ExtensionsCmd::Autoload))
        .settle();
    assert!(
        app.toast().ends_with("built in · always loaded"),
        "{}",
        app.toast()
    );
    app.act(Action::Extensions(ExtensionsCmd::ReviewAccess))
        .settle();
    assert!(consent(&app).is_none());
    assert!(
        app.toast().ends_with("nothing to review"),
        "{}",
        app.toast()
    );
}

/// U5: a script's `access` line fits the lens shell's detail pane on
/// one line at 80×24. Where a pane is narrower the line hangs under its
/// value, never back under the label (pinned by the existing
/// `pc6_state_10_80x24` and `pc6_state_11_80x24` snapshots).
#[test]
fn a_scripts_access_line_fits_the_lens_detail_pane() {
    let app = listed_lens(80, 24, matrix(), 10);
    let s = app.screen();
    assert!(
        s.contains("access   none · a script cannot hold access"),
        "one line where it fits\n{s}"
    );
    assert_eq!(
        s.matches("access").count(),
        2,
        "the label and the word\n{s}"
    );
}

/// U4 (§13.13): the palette names the plugin and the capability the
/// access actions would act on, or lists them disabled with the reason.
#[test]
fn the_palette_names_the_plugin_and_the_capability() {
    let rows = |app: &App| ext(app).access_palette_rows();
    let title = |app: &App, id: &str| {
        rows(app)
            .0
            .into_iter()
            .find(|(i, _)| *i == id)
            .map(|(_, t)| t)
    };
    let why = |app: &App, id: &str| {
        rows(app)
            .1
            .into_iter()
            .find(|(i, _)| *i == id)
            .map(|(_, w)| w)
    };
    // 6: running, one refused, the cursor on nothing yet.
    let mut app = listed_lens(120, 40, matrix(), 6);
    assert_eq!(
        title(&app, "extensions.review_access").as_deref(),
        Some("Review access of g.refused…")
    );
    assert_eq!(
        title(&app, "extensions.autoload").as_deref(),
        Some("Autoload on for g.refused")
    );
    assert_eq!(
        why(&app, "extensions.revoke"),
        Some("select a granted capability")
    );
    // The cursor on a granted capability: revoke names it.
    app.act(Action::FocusNext).settle();
    app.keys("down").settle();
    let revoke = title(&app, "extensions.revoke");
    assert_eq!(
        revoke.as_deref(),
        Some("Revoke history.read of g.refused"),
        "{}",
        app.screen()
    );
    // The palette shows them, with hexe's category in front.
    app.act(Action::CommandPalette).settle();
    app.type_text("revoke");
    app.settle();
    let s = app.screen();
    assert!(
        s.contains("Extensions: Revoke history.read of g.refused"),
        "{s}"
    );
    assert_screen!(app, "pc6_palette_revoke_120x40");
    app.keys("esc").settle();
    // 5: autoload on.
    let app = listed_lens(120, 40, matrix(), 5);
    assert_eq!(
        title(&app, "extensions.autoload").as_deref(),
        Some("Autoload off for f.enabled")
    );
    assert_eq!(
        why(&app, "extensions.review_access"),
        Some("nothing to review")
    );
    // Not loaded, a script, an invalid folder, a built-in: the reasons.
    for (n, reason) in [
        (1, "enable it first"),
        (7, "reload to review first"),
        (8, "invalid manifest"),
        (10, "needs a plugin.toml"),
    ] {
        let app = listed_lens(120, 40, matrix(), n);
        assert_eq!(why(&app, "extensions.autoload"), Some(reason), "row {n}");
        assert!(title(&app, "extensions.autoload").is_none(), "row {n}");
    }
    let mut builtin = dir("hexe.demo", "ENABLED", Vec::new());
    builtin.pkg = None;
    let mut app = listed_lens(120, 40, vec![builtin], 0);
    assert_eq!(
        why(&app, "extensions.autoload"),
        Some("built in · always loaded")
    );
    // A disabled row is listed, says why, and runs nothing.
    app.act(Action::CommandPalette).settle();
    app.type_text("autoload on");
    app.settle();
    let s = app.screen();
    assert!(s.contains("built in · always loaded"), "{s}");
    app.keys("enter").settle();
    assert!(
        app.toast().ends_with("built in · always loaded"),
        "{}",
        app.toast()
    );
    // A hostile id is cleaned and cut like a title.
    let hostile = dir(
        "x\u{202e}y.aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "ENABLED",
        asks(),
    );
    let hostile = with(hostile, |p| {
        p.answered = Answered::Current;
        p.granted = asks();
        p.loaded_hash = p.hash;
    });
    let app = listed_lens(120, 40, vec![hostile], 0);
    let t = title(&app, "extensions.autoload").unwrap();
    assert!(!t.contains('\u{202e}'), "{t:?}");
    assert!(
        crate::ui::width(&t) <= "Autoload on for ".len() as u16 + 20,
        "{t}"
    );
}

// ---- PC6 playtest fixes (QA-2731 to QA-2736), lens shell ---------------------

/// The manifest of QA-2731: a name and a description that imitate
/// hexe's marker, a frame and a granted row with its button.
fn hostile_manifest() -> PluginRow {
    let mut row = dir("qa.sec", "UNLOADED", vec![Capability::Secrets]);
    row.name = "◇ qa.sec ┃ [ Grant and enable ]\n┏━━━┓".to_owned();
    row.description = "┗━━━┛ ✓ granted  [ Revoke ]".to_owned();
    row.version = "┃1.0.0 [ x ]".to_owned();
    row
}

/// QA-2731 (major): the Extensions list row and the detail's title,
/// version and description go through the consent dialog's cleaner
/// (`form::chrome`), so a manifest cannot draw a `◇`, a rule or a
/// `[ Revoke ]` line that looks like hexe's.
#[test]
fn a_hostile_manifest_cannot_draw_chrome_in_the_list_or_the_detail() {
    let row = hostile_manifest();
    // One cleaner: the list and the detail show what the dialog shows.
    assert_eq!(
        super::render::shown_name(&row, 128),
        crate::ui::kit::form::chrome(&row.name, 128)
    );
    assert_eq!(
        super::render::shown_name(&row, 128),
        "qa.sec · Grant and enable"
    );
    let app = listed_lens(120, 40, vec![row], 0);
    let s = app.screen();
    for bad in [
        "◇ qa.sec",
        "┏━━━┓",
        "┗━━━┛",
        "[ Revoke ]",
        "Grant and enable ]",
        "✓ granted",
        "\\x0a",
    ] {
        assert!(!s.contains(bad), "{bad:?} drawn\n{s}");
    }
    assert!(s.contains("qa.sec · Grant and enable"), "{s}");
    assert!(
        s.contains("granted Revoke"),
        "the words stay, as words\n{s}"
    );
    assert!(s.contains("1.0.0 x"), "{s}");
    assert_screen!(app, "pc6_hostile_manifest_120x40");
    // A name that is nothing but chrome reads as the plugin's id.
    let mut blank = hostile_manifest();
    blank.name = "┏━━━┓ ◇ [ ]".to_owned();
    assert_eq!(super::render::shown_name(&blank, 22), "qa.sec");
}

/// QA-2731, the toast family: a toast about a plugin cleans what it
/// interpolates with the same cleaner (one `◇`, no rule, no button).
#[test]
fn a_plugin_toast_cleans_what_it_names() {
    let t = crate::tools::settings::plugin::plugin_toast("◇ x┃[ Revoke ]", "enabled");
    assert_eq!(t.matches('◇').count(), 1, "{t}");
    assert!(!t.contains(['┃', '[', ']']), "{t}");
}

/// QA-2732: refusals counted while the plugin runs show at once (the
/// `state` count, the line under the refused row, one Warn toast), with
/// no grant or revoke in between, and nothing else in the pane moves.
#[test]
fn refusals_show_as_soon_as_they_happen() {
    let running = with(dir("qa.sec", "ENABLED", vec![Capability::Secrets]), |p| {
        p.answered = Answered::Current;
        p.loaded_hash = p.hash;
    });
    let rows = vec![dir("a.first", "UNLOADED", Vec::new()), running.clone()];
    let mut app = listed_lens(120, 40, rows, 1);
    assert!(!app.screen().contains("refused ·"), "{}", app.screen());
    let toasts = app.toasts_shown();
    let refused = with(running, |p| {
        p.refused = vec![AccessRefusal {
            reason: "needs secrets · not granted".into(),
            capability: Some(Capability::Secrets),
            count: 3,
        }];
    });
    app.notice(EngineNotice::PluginRefusals(vec![refused.clone()]))
        .settle();
    let s = app.screen();
    let detail = lens_detail_text(&s);
    assert!(detail.contains("0 of 1 allowed · 3 refused"), "{s}");
    assert!(detail.contains("needs secrets"), "{s}");
    assert_eq!(
        ext(&app).selected_row().map(|r| r.id.as_str()),
        Some("qa.sec")
    );
    assert_eq!(app.toasts_shown(), toasts + 1);
    assert!(
        app.toast().ends_with("qa.sec: 3 refused · not granted"),
        "{}",
        app.toast()
    );
    // More of the same load: the count moves, the toast is not said again.
    let more = with(refused, |p| p.refused[0].count = 5);
    app.notice(EngineNotice::PluginRefusals(vec![more]))
        .settle();
    assert!(lens_detail_text(&app.screen()).contains("5 refused"));
    assert_eq!(app.toasts_shown(), toasts + 1);
}

/// QA-2733: `send` and `exec` (not grantable in this build) count in no
/// number: a plugin granted everything else reads `N of N allowed`, its
/// unanswered cue counts only what it can be granted, and the toast of
/// the grant says the same.
#[test]
fn not_available_capabilities_are_not_counted() {
    let all = vec![
        Capability::HistoryRead,
        Capability::Secrets,
        Capability::Send,
        Capability::Exec,
    ];
    let asks_row = dir("b.asks", "UNLOADED", all.clone());
    let app = listed_lens(120, 40, vec![asks_row.clone()], 0);
    let d = lens_detail_text(&app.screen());
    assert!(
        d.contains("asks before it loads · 2 access requests"),
        "{d}"
    );
    assert!(d.contains("not available"), "{d}");
    let full = with(dir("f.full", "ENABLED", all.clone()), |p| {
        p.answered = Answered::Current;
        p.granted = vec![Capability::HistoryRead, Capability::Secrets];
        p.loaded_hash = p.hash;
    });
    let app = listed_lens(120, 40, vec![full], 0);
    let d = lens_detail_text(&app.screen());
    assert!(d.contains("2 of 2 allowed"), "{d}");
    let mut app = asked_for(120, 40, asks_row, all);
    if let Some(Overlay::Consent(d)) = &mut app.state.overlay {
        d.waiting = Some(91);
        d.focus = crate::consent::Btn::Grant;
    }
    app.notice(EngineNotice::Plugins {
        request: 91,
        result: Ok(PluginsReply::List(Vec::new())),
    })
    .settle();
    assert!(
        app.toast().ends_with("enabled · 2 of 2 allowed"),
        "{}",
        app.toast()
    );
}

/// QA-2735: cancelling `Allow more for …?` on a running plugin says its
/// access is unchanged, never `not enabled` (§13.10).
#[test]
fn cancelling_a_review_says_access_unchanged() {
    for how in ["esc", "outside"] {
        let mut app = listed_lens(120, 40, matrix(), 6);
        app.act(Action::Extensions(ExtensionsCmd::ReviewAccess))
            .settle();
        assert!(consent(&app).is_some(), "{}", app.screen());
        match how {
            "outside" => {
                app.click(1, 1).settle();
            }
            k => {
                app.keys(k).settle();
            }
        }
        assert!(consent(&app).is_none(), "{how}");
        assert!(
            app.toast().ends_with("g.refused: access unchanged"),
            "{how}: {}",
            app.toast()
        );
    }
}

/// Playtest A3 "everywhere": the consent dialog's scrolling body has a bar
/// on its frame; a drag scrolls the body to its end and presses nothing
/// (the dialog stays, Cancel keeps the focus, nothing is sent).
#[test]
fn a3_the_consent_body_has_a_bar_that_scrolls_and_presses_nothing() {
    let mut app = asked(60, 16);
    let bar = |app: &App| {
        app.hits()
            .regions()
            .iter()
            .rev()
            .find_map(|(r, t)| match t {
                HitTarget::ScrollBar(b) => Some((*r, **b)),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no bar:\n{}", app.screen()))
    };
    let (track, b) = bar(&app);
    assert_eq!(b.offset, 0);
    assert_screen!(app, "a3_consent_bar_60x16");
    let t = crate::ui::kit::scrollbar::thumb(track.height, b.total, b.view, b.offset)
        .unwrap_or_else(|| panic!("no thumb"));
    app.drag((track.x, track.y + t.pos), (track.x, 15));
    let (_, end) = bar(&app);
    assert_eq!(end.offset + end.view, end.total, "the end of the body");
    let d = consent(&app).unwrap_or_else(|| panic!("closed: {}", app.screen()));
    assert_eq!(d.focus, crate::consent::Btn::Cancel);
    assert!(d.waiting.is_none(), "nothing was sent");
}
