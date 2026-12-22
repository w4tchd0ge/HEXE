//! QA S3 and the S3 UX fix-now requests (target.md §15.11): a letter never
//! runs a `Run ▸` row (interaction.md §8 #10), disabled rows explain
//! themselves in a dialog with Copy, `! intrusive` in the right column,
//! Run rows follow config reloads, the hand-off toast and its key, the
//! command block in both confirmations, and the snapshots over
//! Target › Services.

use hexe_core::actions::BlockReason;
use hexe_core::tools::{AlwaysAllow, AlwaysConfirm};

use super::s3::row;
use super::s3::*;
use super::*;
use crate::dialog::Button;
use crate::engine::actions::ActionsReply;
use crate::menu::{Entry, Menu, Outcome as MenuOutcome};
use crate::testkit::assert_screen;
use crate::tools::jobs::actions::JobsCmd;
use crate::tools::target::run;

fn key(c: char) -> Action {
    Action::Key(crate::keymap::KeyChord::new(
        crate::keymap::Mods::NONE,
        crate::keymap::chord::Key::Char(c),
    ))
}

/// The service menu of `t` with `Run ▸` open (keyboard: first row, →).
fn open_run(t: &mut Target, api: &Fake) -> Menu {
    let mut m = super::s3::r_menu(t, Some(api));
    m.select_first();
    assert_eq!(m.handle(&Action::Confirm), MenuOutcome::Open);
    assert_eq!(m.levels().len(), 2, "Run ▸ opened");
    m
}

// ---- #6: a letter never runs a tool ----------------------------------------------

#[test]
fn a_letter_never_runs_a_run_row_even_when_it_is_the_only_match() {
    let api = Fake::default();
    let mut t = fixture_on(&api, "443/tcp");
    answer_rows(&mut t, &api, &AlwaysAllow);
    let mut m = open_run(&mut t, &api);
    // `s`: the only enabled row starting with s is the trusted sslscan.
    let starts_s = m.levels()[1]
        .entries
        .iter()
        .filter(|e| e.enabled() && e.label().to_lowercase().starts_with('s'))
        .count();
    assert_eq!(starts_s, 1, "the regression needs a lone match");
    for c in ['s', 'S', 'b', 'n', 'f'] {
        let out = m.handle(&key(c));
        assert!(
            !matches!(out, MenuOutcome::Run(_)),
            "{c:?} ran a tool: {out:?}"
        );
    }
    // `s` highlighted it; Enter is what runs it.
    m.handle(&key('s'));
    let sel = m.levels()[1].selected.unwrap();
    assert!(m.levels()[1].entries[sel].label().starts_with("sslscan"));
    assert!(matches!(
        m.handle(&Action::Confirm),
        MenuOutcome::Run(Action::Target(TargetCmd::RunEntry(_)))
    ));
}

#[test]
fn a_lone_mnemonic_still_runs_ordinary_rows() {
    let mut m = Menu::new(vec![crate::menu::Item::new(Action::Help).into()]);
    let first = Action::Help.title().chars().next().unwrap();
    assert_eq!(
        m.handle(&key(first.to_ascii_lowercase())),
        MenuOutcome::Run(Action::Help)
    );
}

// ---- #1: disabled rows explain themselves -----------------------------------------

#[test]
fn disabled_rows_show_the_short_reason_and_open_an_info_dialog() {
    let api = Fake::default();
    let mut t = fixture_on(&api, "443/tcp");
    answer_rows(&mut t, &api, &AlwaysAllow);
    let rows = run_menu(&mut t, &api);
    let ffuf = row(&rows, "ffuf: common paths");
    assert_eq!(ffuf.reason(), Some("not installed"));
    assert!(ffuf.selectable(), "reachable by keyboard");
    for e in &rows {
        if let Some(r) = e.reason() {
            assert!(crate::ui::width(r) <= 19, "{r}");
        }
    }
    // Activating it (Enter on the highlighted row) runs RunEntry, which
    // opens the dialog: no toast, nothing prepared.
    let mut m = open_run(&mut t, &api);
    let level = &m.levels()[1];
    let at = level
        .entries
        .iter()
        .position(|e| e.label().starts_with("ffuf: common"))
        .unwrap();
    let out = m.handle(&Action::ActivateMenuRow { level: 1, row: at });
    let MenuOutcome::Run(Action::Target(TargetCmd::RunEntry(n))) = out else {
        panic!("{out:?}");
    };
    api.clear();
    let reqs = cmd(&mut t, &api, TargetCmd::RunEntry(n));
    assert!(api.calls().is_empty(), "nothing prepared");
    assert!(toasts(&reqs).is_empty(), "{:?}", toasts(&reqs));
    let [AppRequest::Confirm(d)] = reqs.as_slice() else {
        panic!("{reqs:?}");
    };
    assert_eq!(d.title, "ffuf is not installed");
    assert_eq!(d.confirm, "Copy command");
    assert_eq!(d.cancel, "Close");
    assert_eq!(d.selected, Button::Confirm, "Copy is the default");
    assert!(!d.destructive);
    assert_eq!(
        d.command(),
        Some("go install github.com/ffuf/ffuf/v2@latest")
    );
    // Copy puts the install command on the clipboard.
    let id = d.id;
    let mut cx = cx_at(Instant::now());
    t.on_dialog_with_checked(id, true, false, Some(&api), &mut cx);
    let reqs = cx.take_requests();
    assert!(
        matches!(reqs.as_slice(), [AppRequest::Copy { text, .. }] if text == "go install github.com/ffuf/ffuf/v2@latest"),
        "{reqs:?}"
    );
}

#[test]
fn info_dialogs_name_the_fix() {
    let (d, (copy, _)) = run::info_dialog(
        "ffuf: common paths",
        "ffuf",
        &BlockReason::WordlistMissing {
            name: "common".into(),
        },
        ToolId::Target,
    );
    assert_eq!(d.title, "ffuf: common paths needs a wordlist");
    assert_eq!(copy, "common = \"/path/to/common.txt\"");
    assert_eq!(d.command(), Some(copy.as_str()));
    assert_eq!(d.code.as_ref().map(|c| c.prompt), Some(""));
    // L3 (QA-189): no `{config.dir}` (it read "the config directory/
    // config.toml" without one); Settings › Wordlists is named.
    assert!(!d.fill, "nothing to fill");
    assert!(
        d.message[0].contains("Settings › Wordlists"),
        "{:?}",
        d.message
    );
    assert!(d.message[0].contains("under [wordlists] in config.toml"));
    assert!(!d.message[0].contains("config directory"));
    assert!(d.code.as_ref().unwrap().after[0].contains("docs/CONFIG.md"));
    assert_eq!(d.confirm, "Copy line");

    let (d, (copy, _)) = run::info_dialog(
        "nxc: host info",
        "nxc",
        &BlockReason::ScopeDenied {
            target: "192.0.2.10".into(),
        },
        ToolId::Target,
    );
    assert_eq!(d.title, "Can't run nxc: host info");
    assert_eq!(copy, "192.0.2.10 is excluded from scope");
    assert_eq!(d.confirm, "Copy reason");
    // A hostile value in the reason is escaped, never raw.
    let (d, (copy, _)) = run::info_dialog(
        "x",
        "x",
        &BlockReason::UnsafeValue {
            placeholder: hexe_core::actions::Placeholder::Host,
            value: "a\u{1b}]52;c;x\u{7}".into(),
            why: hexe_core::assets::validate::ValueError::Control,
        },
        ToolId::Target,
    );
    assert!(!copy.chars().any(char::is_control), "{copy:?}");
    assert!(!d.message.concat().chars().any(char::is_control));
}

/// UX §15.12: a scanned host name that looks like a placeholder
/// (`{config.dir}`, an action id) is shown byte for byte, never expanded:
/// only the wordlist dialog, whose text is ours, asks the app to fill keys.
#[test]
fn placeholder_lookalikes_in_untrusted_reasons_are_never_filled() {
    for value in ["{config.dir}", "{proxy.toggle_intercept}", "{jobs.show}"] {
        let (d, (copy, _)) = run::info_dialog(
            "x",
            "x",
            &BlockReason::UnsafeValue {
                placeholder: hexe_core::actions::Placeholder::Host,
                value: value.into(),
                why: hexe_core::assets::validate::ValueError::Control,
            },
            ToolId::Target,
        );
        assert!(!d.fill, "{value}: untrusted text must not be filled");
        assert!(d.message.concat().contains(value), "{:?}", d.message);
        assert!(copy.contains(value), "{copy:?}");
    }
    for why in [
        BlockReason::ScopeDenied {
            target: "{config.dir}".into(),
        },
        BlockReason::NoAddress,
    ] {
        let (d, _) = run::info_dialog("x", "x", &why, ToolId::Target);
        assert!(!d.fill, "{why:?}");
    }
}

// ---- #2: the intrusive mark ---------------------------------------------------------

#[test]
fn intrusive_rows_carry_the_mark_in_the_right_column() {
    let api = Fake::default();
    let mut t = fixture_on(&api, "443/tcp");
    answer_rows(&mut t, &api, &AlwaysAllow);
    let rows = run_menu(&mut t, &api);
    let spray = row(&rows, "nxc: spray");
    let Entry::Item(i) = spray else {
        panic!("{spray:?}");
    };
    assert_eq!(i.tag, Some(run::INTRUSIVE_TAG));
    assert!(!i.label.contains("intrusive"), "{}", i.label);
    assert!(rows
        .iter()
        .all(|e| matches!(e, Entry::Item(i) if i.starts_tool) || *e == Entry::Separator));
}

// ---- #3: config reloads -------------------------------------------------------------

#[test]
fn run_rows_are_asked_again_after_a_config_reload() {
    let api = Fake::default();
    let mut t = fixture_on(&api, "443/tcp");
    answer_rows(&mut t, &api, &AlwaysAllow);
    let asked = |api: &Fake| {
        api.calls()
            .iter()
            .filter(|c| matches!(c, Call::ActionsFor(_)))
            .count()
    };
    assert_eq!(asked(&api), 1);
    // `[wordlists] common` added and saved: the selection does not move,
    // yet the rows are asked for again at once.
    t.on_actions_config(Some(&api));
    assert_eq!(asked(&api), 2);
    let m = super::s3::r_menu(&mut t, Some(&api));
    assert_eq!(m.entries()[0].reason(), Some(run::CHECKING));
    answer_rows(&mut t, &api, &AlwaysAllow);
    assert!(run_menu(&mut t, &api).len() > 3);
}

#[test]
fn the_app_tells_target_when_the_actions_config_changes() {
    let (t, _) = services_with_rows(&AlwaysAllow);
    let mut app = super::app_with(t, 80, 24);
    app.settle();
    select_443(&mut app);
    app.settle();
    app.keys("alt+m");
    assert!(app.screen().contains("Run"), "{}", app.screen());
    assert!(
        !app.screen().contains("for a scanned service"),
        "{}",
        app.screen()
    );
    assert!(!app.screen().contains(run::NO_ENGINE), "{}", app.screen());
    app.keys("esc");
    let config = crate::config::from_sources(
        std::path::Path::new("/nonexistent/hexe-test"),
        &crate::config::Sources {
            config: Some("[wordlists]\ncommon = \"/lists/common.txt\"\n".to_owned()),
            keymap: None,
            theme: None,
        },
    )
    .unwrap();
    app.state
        .handle_config_event(crate::config::ConfigEvent::Reloaded(std::sync::Arc::new(
            config,
        )));
    assert_eq!(
        app.state.action_setup.wordlists.get("common"),
        Some(&std::path::PathBuf::from("/lists/common.txt"))
    );
    // The rows were dropped (here, with no engine, Run says so; with one,
    // they are asked for again at once). In the Map's surface tree Run
    // reads them on a service row: 443/tcp, selected there.
    app.settle();
    select_443(&mut app);
    app.settle();
    app.keys("alt+m");
    assert!(app.screen().contains(run::NO_ENGINE), "{}", app.screen());
}

/// Selects 443/tcp in the Map's surface tree (the lens's Services rows).
fn select_443(app: &mut crate::testkit::App) {
    app.act(Action::Target(TargetCmd::ExpandAll)).settle();
    let Some(t) = app.state.tools[ToolId::Target.index()]
        .as_any_mut()
        .and_then(|a| a.downcast_mut::<Target>())
    else {
        panic!("no Target");
    };
    let Some(i) = t.surface.rows().iter().position(|r| {
        matches!(r.kind, crate::tools::target::surface::RowKind::Service(..))
            && r.label.starts_with("443")
    }) else {
        panic!("no 443 row");
    };
    t.surface.select(i);
    t.sync_pins();
}

// ---- #4: the hand-off toast and its key -----------------------------------------------

#[test]
fn the_hand_off_toast_fits_and_names_jobs_show() {
    // UX should-fix 11 (L2): a long label falls back to the tool's name,
    // so the run is still named and the key kept.
    for (label, tool, key, want) in [
        (
            "nxc: info",
            "nxc",
            "Alt+Shift+J",
            "Queued nxc: info · Alt+Shift+J shows it",
        ),
        (
            "sslscan: protocols, ciphers, certificate",
            "sslscan",
            "Alt+Shift+J",
            "Queued sslscan · Alt+Shift+J shows it",
        ),
        (
            "ffuf: common paths",
            "ffuf",
            "M-Sh-J",
            "Queued ffuf · M-Sh-J shows it",
        ),
        ("", "", "Alt+Shift+J", "Job queued · Alt+Shift+J shows it"),
    ] {
        let AppRequest::ToastFit {
            texts,
            level,
            action,
            verb,
            quiet_on,
            background,
        } = run::queued_toast(label, tool)
        else {
            panic!("not a key toast");
        };
        assert_eq!(*action, Action::Jobs(JobsCmd::Show));
        assert_eq!(quiet_on, None);
        assert!(!background, "the user just asked for it");
        let shown = crate::toast::first_fit(&texts, level, Some(key), verb);
        assert_eq!(shown, want);
        assert!(level.glyph().chars().count() + shown.chars().count() <= crate::toast::BUDGET);
    }
}

#[test]
fn jobs_show_goes_to_tools_and_is_in_the_palette() {
    let mut app = crate::testkit::App::sized(80, 24);
    app.keys("alt+shift+j");
    assert_eq!(app.active(), ToolId::Tools);
    let (id, title, cat) = JobsCmd::Show.meta();
    assert_eq!((id, title), ("jobs.show", "Go to Tools"));
    assert_eq!(cat, crate::action::Category::Navigation);
    assert!(Action::all().contains(&Action::Jobs(JobsCmd::Show)));
}

#[test]
fn not_run_and_not_queued_toasts_fit_the_budget() {
    let api = Fake::default();
    let mut t = fixture_on(&api, "443/tcp");
    answer_rows(&mut t, &api, &AlwaysAllow);
    let i = registry_index(&t, "tls.sslscan");
    cmd(&mut t, &api, TargetCmd::RunEntry(i));
    let request = last_id(&api, |c| matches!(c, Call::ActionsPrepare(_)));
    let reqs = notice(
        &mut t,
        &api,
        EngineNotice::Actions {
            request,
            result: Ok(ActionsReply::Prepared {
                result: Box::new(Err(hexe_core::actions::Blocked {
                    action_id: "tls.sslscan".into(),
                    reason: BlockReason::ScopeDenied {
                        target: "192.0.2.10".into(),
                    },
                })),
                edit_refused: None,
            }),
        },
    );
    assert_eq!(toasts(&reqs), ["Not run · 192.0.2.10 excluded from scope"]);
    // A refused submission: the verb stays, the reason is cut.
    cmd(&mut t, &api, TargetCmd::RunEntry(i));
    let p = prepared(&AlwaysAllow, true, "tls.sslscan", &t);
    deliver_prepared(&mut t, &api, p);
    let request = last_id(&api, |c| matches!(c, Call::JobsSubmit(..)));
    let reqs = notice(
        &mut t,
        &api,
        EngineNotice::Jobs {
            request,
            result: Err("the scope changed since you confirmed · run it again".repeat(3)),
        },
    );
    let text = &toasts(&reqs)[0];
    assert!(text.starts_with("Not queued · the scope changed"), "{text}");
    assert!(2 + text.chars().count() <= crate::toast::BUDGET, "{text}");
}

// ---- #5: the command block ---------------------------------------------------------------

#[test]
fn both_confirmations_show_the_command_as_a_block_and_name_the_class() {
    let api = Fake::default();
    let mut t = fixture_on(&api, "443/tcp");
    answer_rows(&mut t, &api, &AlwaysAllow);
    let i = registry_index(&t, "u.spray");
    cmd(&mut t, &api, TargetCmd::RunEntry(i));
    // Intrusive and out of scope: one dialog, and it says "Intrusive".
    let p = prepared(&AlwaysConfirm, false, "u.spray", &t);
    let cmdline = p.display_command().to_owned();
    let reqs = deliver_prepared(&mut t, &api, p);
    let [AppRequest::Confirm(d)] = reqs.as_slice() else {
        panic!("{reqs:?}");
    };
    assert!(d.title.starts_with("Out of scope · run "), "{}", d.title);
    assert!(
        d.message[0].starts_with("Intrusive action on "),
        "{:?}",
        d.message
    );
    assert_eq!(
        d.message.last().map(String::as_str),
        Some("This exact command runs:")
    );
    assert_eq!(d.command(), Some(cmdline.as_str()));
    assert!(
        !d.message.contains(&cmdline),
        "the command is the block only"
    );
    assert!(d.check.is_none());
}

#[test]
fn command_rows_keep_every_character_and_escape_hidden_ones() {
    let rows = crate::ui::overlay::command_rows("a  b\u{202e}c", "$ ", 40);
    assert_eq!(rows, ["$ a  b\\u{202e}c"]);
    let long = "x".repeat(50);
    let rows = crate::ui::overlay::command_rows(&long, "$ ", 22);
    assert_eq!(rows[0], format!("$ {}", "x".repeat(20)));
    assert_eq!(rows[1], format!("  {}", "x".repeat(20)));
    assert_eq!(rows.concat().replace(['$', ' '], ""), long);
}

/// QA-1776: a token longer than a row breaks after its `=` as well as its
/// `/`s, so `--user-data-dir=` stays whole and the path follows it on a
/// row hanging 2 cells; every character is kept.
#[test]
fn command_rows_break_after_equals_too() {
    let dir = format!("/{}/profile-1", "p".repeat(34));
    let cmd = format!("chromium --user-data-dir={dir} --no-first-run");
    let cmd = cmd.as_str();
    let rows = crate::ui::overlay::command_rows(cmd, "$ ", 40);
    assert_eq!(rows[0], "$ chromium --user-data-dir=", "{rows:?}");
    assert!(
        rows[1].starts_with(&format!("  /{}/", "p".repeat(34))),
        "{rows:?}"
    );
    assert!(
        rows.iter()
            .skip(1)
            .all(|r| r.starts_with("  ") && crate::ui::width(r) <= 40),
        "{rows:?}"
    );
    let body: String = rows
        .iter()
        .enumerate()
        .map(|(i, r)| {
            if i == 0 {
                r.trim_start_matches("$ ").to_owned()
            } else {
                r.get(2..).unwrap_or_default().to_owned()
            }
        })
        .collect();
    assert_eq!(body, cmd);
}

/// UX §15.17 #11: rows break at spaces; a token is split only when it is
/// longer than a row, so `--shares` never reads as `--` + `shares`.
#[test]
fn command_rows_wrap_at_spaces() {
    let cmd = "nxc smb 192.0.2.20 -p '«cred-file:lab admin»' --shares";
    let rows = crate::ui::overlay::command_rows(cmd, "$ ", 30);
    assert!(
        rows.iter().any(|r| r.trim_start().starts_with("--shares")),
        "{rows:?}"
    );
    for r in &rows {
        assert!(crate::ui::width(r) <= 30, "{r:?}");
    }
    let body: String = rows
        .iter()
        .enumerate()
        .map(|(i, r)| {
            r.get(2..)
                .filter(|_| i > 0)
                .unwrap_or(r.trim_start_matches("$ "))
        })
        .collect();
    assert_eq!(body, cmd, "every character kept");
}

/// QA-2965: a continuation row whose content starts with a space (the
/// separator before a group's expanded flags) takes that space as its
/// prefix's second cell, so the flags align with the argv indent instead
/// of sitting one cell right; every character is still drawn.
#[test]
fn command_rows_align_a_row_that_starts_with_a_space() {
    // "aaaa" fills the row, so the space before "b" would start the next.
    let rows = crate::ui::overlay::command_rows("aaaa b", "$ ", 6);
    assert_eq!(rows[0], "$ aaaa", "{rows:?}");
    assert_eq!(rows[1], "  b", "{rows:?}");

    // The Hexglass case: the atom ends exactly at the row's edge, so the
    // separator space before the expanded flags starts the next row.
    let text = "chromium --user-data-dir=/tmp/p".to_owned();
    let code = crate::dialog::CommandBlock {
        text: text.clone(),
        prompt: "$ ",
        after: Vec::new(),
        optional: 0,
        group: Some(crate::dialog::CommandGroup {
            label: "Hexglass 0.1".to_owned(),
            flags: vec![
                "--disable-extensions-except=abc".to_owned(),
                "--no-experiments".to_owned(),
            ],
            at: text.len(),
            expanded: true,
        }),
    };
    let (rows, _) = crate::ui::overlay::code_rows(&code, 48);
    assert!(
        rows[1].starts_with("  --disable-extensions-except=abc"),
        "the flags sit one cell right of the argv indent: {rows:?}"
    );
    let drawn: String = rows.concat();
    assert!(
        drawn.contains("--disable-extensions-except=abc") && drawn.contains("--no-experiments"),
        "every character kept: {rows:?}"
    );
}

// ---- snapshots over Target › Services ----------------------------------------------------

/// Target › Services with 443/tcp selected and its Run rows answered.
fn services_with_rows(policy: &dyn hexe_core::tools::TargetPolicy) -> (Target, Fake) {
    let api = Fake::default();
    let mut t = fixture_on(&api, "443/tcp");
    answer_rows(&mut t, &api, policy);
    (t, api)
}

#[test]
fn snapshots_run_dialogs_over_services() {
    let long = run_confirm_dialog(&AlwaysAllow, "http.ffuf.common");
    for (w, h, name) in [(60, 16, "run_long_command"), (80, 24, "run_long_command")] {
        let (t, _) = services_with_rows(&AlwaysAllow);
        let mut app = super::app_with(t, w, h);
        app.settle();
        app.request(AppRequest::Confirm(Box::new(long.clone())));
        let screen = app.screen();
        if w < 80 {
            // QA-500/QA-531: the live-recording toggle costs a row, so this
            // long command no longer fits 60×16 — instead of refusing it
            // scrolls, with the command start and both buttons on screen
            // (never a silently cut command, buttons or keys).
            assert!(
                !screen.contains(crate::ui::overlay::TOO_SMALL_TO_REVIEW),
                "{screen}"
            );
            assert!(screen.contains("[ Run ]"), "{screen}");
            assert!(screen.contains("[ Cancel ]"), "{screen}");
        } else {
            // Buttons, checkbox and key line never get cut.
            assert!(screen.contains("[ Run ]"), "{screen}");
            assert!(screen.contains("[ ] Don't ask"), "{screen}");
            assert!(screen.contains("Space ticks"), "{screen}");
        }
        assert_screen!(app, name);
    }
    let over = run_confirm_dialog(&AlwaysConfirm, "u.spray");
    let (t, _) = services_with_rows(&AlwaysAllow);
    let mut app = super::app_with(t, 80, 24);
    app.settle();
    app.request(AppRequest::Confirm(Box::new(over)));
    assert_screen!(app, "run_scope_override_services");
    let (d, _) = run::info_dialog(
        "ffuf: common paths",
        "ffuf",
        &BlockReason::WordlistMissing {
            name: "common".into(),
        },
        ToolId::Target,
    );
    let (t, _) = services_with_rows(&AlwaysAllow);
    let mut app = super::app_with(t, 80, 24);
    app.settle();
    app.request(AppRequest::Confirm(Box::new(d)));
    assert!(!app.screen().contains("{config.dir}"), "{}", app.screen());
    assert_screen!(app, "run_info_wordlist");
}

/// QA-500/QA-531 (supersedes the QA-154 dead-end): a command too long for
/// the terminal is reviewable by scrolling, not refused — the command and
/// the buttons are both on screen and the body scrolls under them.
#[test]
fn a_command_too_long_for_the_terminal_scrolls_and_stays_reviewable() {
    let long = run_confirm_dialog(&AlwaysAllow, "http.ffuf.common");
    let mut d = long.clone();
    d.code.as_mut().unwrap().text = format!("/usr/bin/ffuf {}", "-H X-A:b ".repeat(60));
    let (t, _) = services_with_rows(&AlwaysAllow);
    let mut app = super::app_with(t, 60, 16);
    app.settle();
    app.request(AppRequest::Confirm(Box::new(d)));
    let screen = app.screen();
    // Not a dead-end: the command start and both buttons are on screen.
    assert!(
        !screen.contains("Terminal too small to review this command"),
        "{screen}"
    );
    assert!(screen.contains("$ /usr/bin/ffuf"), "{screen}");
    assert!(screen.contains("[ Run ]"), "{screen}");
    assert!(screen.contains("[ Cancel ]"), "{screen}");
    // The scroll bar shows there is more below (it replaced the old ▼/▲
    // cues, batch 3 fix round): its thumb starts at the top.
    let thumb_top = |s: &str| s.lines().position(|l| l.trim_end().ends_with('█'));
    let before = thumb_top(&screen);
    assert!(before.is_some(), "{screen}");
    assert!(!screen.contains('▼'), "{screen}");
    // Paging down scrolls the body; the buttons stay reachable and the
    // thumb moves down.
    app.keys("pagedown");
    let scrolled = app.screen();
    assert!(scrolled.contains("[ Run ]"), "{scrolled}");
    assert!(thumb_top(&scrolled) > before, "{scrolled}");
    // Wide enough to show it all: the normal confirm, buttons and all.
    app.resize(200, 60);
    assert!(app.screen().contains("[ Run ]"), "{}", app.screen());
}

/// The confirmation `id` asks on 443/tcp under `policy` (untrusted), with
/// a long wordlist path so the command wraps.
fn run_confirm_dialog(
    policy: &dyn hexe_core::tools::TargetPolicy,
    id: &str,
) -> crate::dialog::Dialog {
    let (t, _) = services_with_rows(policy);
    let (h, s) = (
        t.services.selection().0.unwrap().clone(),
        t.services.selection().1.unwrap().clone(),
    );
    let mut tools = std::collections::BTreeMap::new();
    for tool in ["ffuf", "nxc"] {
        tools.insert(
            tool.to_owned(),
            hexe_core::actions::Availability::Present {
                path: std::path::PathBuf::from(format!("/usr/bin/{tool}")),
                version: None,
            },
        );
    }
    let mut wordlists = std::collections::BTreeMap::new();
    wordlists.insert(
        "common".to_owned(),
        std::path::PathBuf::from(
            "/home/tester/wordlists/seclists/Discovery/Web-Content/common.txt",
        ),
    );
    let trusted = hexe_core::actions::TrustedActions::new();
    let env = hexe_core::actions::PrepareEnv {
        session: None,
        policy,
        tools: &tools,
        wordlists: &wordlists,
        wordlist_problems: &std::collections::BTreeMap::new(),
        trusted: &trusted,
        creds: hexe_core::actions::CredEnv::NONE,
    };
    let p = registry().prepare(id, &h, &s, &env).unwrap();
    match run::RunConfirm::start(p, ToolId::Target) {
        run::RunStart::Ask { dialog, .. } => *dialog,
        run::RunStart::Approved(a) => panic!("approved: {a:?}"),
    }
}
