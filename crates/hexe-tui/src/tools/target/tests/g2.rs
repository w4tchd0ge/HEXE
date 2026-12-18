//! The typed "Edit command" dialog (playtest G2, `docs/ux/map.md` §26):
//! fields from `[[actions.options]]`, the live command, inline problems,
//! Raw arguments read back into fields, keys and mouse, snapshots.

use hexe_core::actions::{OptionValue, RunOptions};
use hexe_core::tools::AlwaysAllow;

use super::l5::{confirm_for, ffuf, rows_with_root};
use super::s3::*;
use super::*;
use crate::testkit::assert_screen;
use crate::tools::target::edit_command::{example, Button, EditCommand, Focus, Outcome};

fn k(e: &EditCommand, id: &str) -> usize {
    e.options().options.iter().position(|o| o.id == id).unwrap()
}

fn typed(e: &mut EditCommand, s: &str) {
    for c in s.chars() {
        e.handle(&key(c));
    }
}

fn command(e: &EditCommand) -> String {
    e.preview.as_ref().unwrap().0.words.join(" ")
}

#[test]
fn the_dialog_reads_the_run_and_previews_the_confirms_command() {
    let e = example("http.ffuf.common", 443, true);
    assert_eq!(e.shown_value(k(&e, "threads")), "40");
    assert_eq!(e.shown_value(k(&e, "rate")), "100");
    assert_eq!(e.shown_value(k(&e, "auto-calibrate")), "x");
    // The wordlist with its size, written with a dot.
    assert_eq!(e.shown_value(k(&e, "wordlist")), "common (4.7k lines)");
    assert!(e.problems.is_empty(), "{:?}", e.problems);
    assert_eq!(
        command(&e),
        "/usr/bin/ffuf -u https://www.example/FUZZ -w \
         /usr/share/seclists/Discovery/Web-Content/common.txt -ac -t 40 -rate 100 -of json \
         -o /tmp/hexe-job-XXXXXX/output -noninteractive"
    );
    // Nothing changed: Save forgets any saved edit (the action's own).
    let mut e = e;
    assert_eq!(e.press(Button::Save), Outcome::Save(None, None));
}

#[test]
fn typing_changes_the_command_live_and_problems_block_save() {
    let mut e = example("http.ffuf.common", 443, true);
    e.set_focus(Focus::Field(k(&e, "hide-sizes")));
    typed(&mut e, "12,abc");
    assert_eq!(e.problems.len(), 1);
    assert_eq!(
        e.problems[0].message,
        "Hide sizes: \"abc\" is not a number or a range a-b"
    );
    // The preview keeps the last good command (`12`, before the comma);
    // Save focuses the problem.
    assert!(command(&e).contains(" -fs 12 "), "{}", command(&e));
    e.set_focus(Focus::Button(Button::Save));
    assert_eq!(e.press(Button::Save), Outcome::Open);
    assert_eq!(e.focus, Focus::Field(k(&e, "hide-sizes")));
    for _ in 0..4 {
        e.handle(&Action::Key(KeyChord::new(Mods::NONE, Key::Backspace)));
    }
    assert!(e.problems.is_empty(), "{:?}", e.problems);
    assert!(command(&e).contains(" -fs 12 "), "{}", command(&e));
    // The ↺ (a field reset) brings the default back.
    e.reset_field(k(&e, "hide-sizes"));
    assert!(!command(&e).contains("-fs"));
}

#[test]
fn raw_arguments_split_without_a_shell_and_known_flags_move_to_fields() {
    let mut e = example("http.ffuf.common", 443, true);
    e.handle(&Action::Target(TargetCmd::EditFocusRaw));
    typed(&mut e, "-t 7 -H \"X-Test: 1\" -x-unknown");
    assert!(
        command(&e).contains("-H 'X-Test: 1' -x-unknown"),
        "{}",
        command(&e)
    );
    // Leaving Raw: `-t 7` is Threads now; the rest stays, verbatim.
    e.handle(&Action::FocusNext);
    assert_eq!(e.shown_value(k(&e, "threads")), "7");
    assert_eq!(e.raw.text(), "-H 'X-Test: 1' -x-unknown");
    // An unclosed quote is a problem of Raw.
    e.handle(&Action::Target(TargetCmd::EditFocusRaw));
    typed(&mut e, " 'open");
    assert_eq!(e.problems[0].at, Some(Focus::Raw));
    assert!(e.problems[0].message.starts_with("Raw arguments: "));
    // The edit rules still apply: a command-running flag is refused at Raw.
    let mut e = example("http.ffuf.common", 443, true);
    e.handle(&Action::Target(TargetCmd::EditFocusRaw));
    typed(&mut e, "-input-cmd id");
    assert_eq!(e.problems[0].at, Some(Focus::Raw));
    assert!(
        e.problems[0].message.contains("runs a shell command"),
        "{:?}",
        e.problems
    );
}

#[test]
fn checkboxes_choices_groups_and_once() {
    let mut e = example("http.ffuf.common", 443, true);
    // Space ticks a checkbox; a click on one toggles it.
    let ac = k(&e, "auto-calibrate");
    e.set_focus(Focus::Field(ac));
    e.handle(&key(' '));
    assert!(!command(&e).contains(" -ac "));
    e.handle(&Action::Target(TargetCmd::EditClick(
        u16::try_from(ac).unwrap(),
    )));
    assert!(command(&e).contains(" -ac "));
    // The wordlist: a click opens the menu, a pick changes the path.
    let wl = k(&e, "wordlist");
    let out = e.handle(&Action::Target(TargetCmd::EditClick(
        u16::try_from(wl).unwrap(),
    )));
    assert_eq!(out, Outcome::Menu(wl));
    assert_eq!(e.choices(wl).len(), 2);
    e.handle(&Action::Target(TargetCmd::EditPick(1)));
    assert!(
        command(&e).contains("raft-small-directories.txt"),
        "{}",
        command(&e)
    );
    // Groups: next group, fold (the focus leaves it), unfold.
    e.set_focus(Focus::Field(wl));
    e.handle(&Action::Target(TargetCmd::EditNextGroup));
    assert_eq!(
        e.focus,
        Focus::Field(ac),
        "Filter starts with Auto-calibrate"
    );
    e.handle(&Action::Target(TargetCmd::EditFoldGroup));
    assert_eq!(e.folded, ["Filter"]);
    assert!(!matches!(e.focus, Focus::Field(i) if i == ac));
    e.handle(&Action::Target(TargetCmd::EditFoldAt(1)));
    assert!(e.folded.is_empty());
    // Once: this run only, with the list picked.
    let Outcome::Once(args, list) = e.handle(&Action::Target(TargetCmd::EditOnce)) else {
        panic!("not once");
    };
    assert_eq!(list.as_deref(), Some("raft-small-directories"));
    assert_eq!(
        args,
        e.action_def().unwrap().args_text(),
        "the fields are the defaults"
    );
}

#[test]
fn nmap_timing_is_a_choice_and_versions_a_checkbox() {
    let mut e = example("ldap.nmap.rootdse", 389, false);
    let timing = k(&e, "timing");
    assert_eq!(e.shown_value(timing), "nmap default");
    e.set_focus(Focus::Field(timing));
    for _ in 0..5 {
        e.handle(&Action::Key(KeyChord::new(Mods::NONE, Key::Right)));
    }
    assert_eq!(e.shown_value(timing), "T4 aggressive");
    let v = k(&e, "versions");
    e.handle(&Action::Target(TargetCmd::EditClick(
        u16::try_from(v).unwrap(),
    )));
    assert_eq!(e.fields[v].value, OptionValue::Bool(true));
    assert!(
        command(&e).starts_with("/usr/bin/nmap -T4 -Pn -sV -p 389 --script ldap-rootdse"),
        "{}",
        command(&e)
    );
    assert!(e.changed(timing) && e.changed(v));
}

#[test]
fn packing_fits_80_columns_and_follows_the_focus() {
    use crate::tools::target::edit_command::Row;
    let e = example("http.ffuf.common", 443, true);
    let rows = e.rows(74);
    let packed: Vec<usize> = rows
        .iter()
        .filter_map(|r| match r {
            Row::Fields(p) => Some(p.len()),
            _ => None,
        })
        .collect();
    // Several fields a row; every field placed once; none past the edge.
    assert!(packed.iter().any(|n| *n >= 3), "{packed:?}");
    assert_eq!(packed.iter().sum::<usize>(), e.fields.len());
    for r in &rows {
        if let Row::Fields(p) = r {
            let last = p.last().unwrap();
            assert!(last.x + last.label + 1 + last.boxed + 2 <= 74, "{p:?}");
        }
    }
    // A short view follows the focus down to Raw.
    let mut e = e;
    e.set_focus(Focus::Raw);
    assert_eq!(e.offset(74, 3), rows.len() - 3);
    e.set_focus(Focus::Field(0));
    assert_eq!(e.offset(74, 3), 0);
    // The wheel scrolls from there, clamped.
    e.set_view(74, 3);
    e.scroll_by(100);
    assert_eq!(e.offset(74, 3), rows.len() - 3);
}

#[test]
fn an_action_without_options_keeps_the_list_editor() {
    let api = Fake::default();
    let mut t = fixture_on(&api, "443/tcp");
    rows_with_root(&mut t, &api);
    let p = ffuf(&t, &AlwaysAllow, &RunOptions::default());
    let d = confirm_for(&mut t, &api, p);
    // A remembered edit whose fixed part changed cannot be read back
    // into fields: the dialog is the list again.
    let mut def = registry().get("http.ffuf.common").unwrap().as_ref().clone();
    let mut short = def.args_text();
    short.retain(|a| a != "-noninteractive");
    def = def.with_args(&short).unwrap();
    assert!(def.options.read_back(&def.args_text()).is_none());
    let mut cx = cx_at(Instant::now());
    t.on_dialog_extra_with(d.id, 0, Some(&api), &mut cx);
    assert!(matches!(t.modal, Some(Modal::Edit(_))));
}

#[test]
fn keys_and_mouse_in_the_app_and_snapshots() {
    for (w, h) in [(80, 24), (120, 40)] {
        let api = Fake::default();
        let mut t = fixture_on(&api, "443/tcp");
        rows_with_root(&mut t, &api);
        let p = ffuf(&t, &AlwaysAllow, &RunOptions::default());
        let d = confirm_for(&mut t, &api, p);
        let mut app = super::app_with(t, w, h);
        app.settle();
        app.request(AppRequest::Confirm(Box::new(d)));
        app.keys("e");
        let screen = app.screen();
        assert!(
            screen.contains("Edit command · ffuf: common paths"),
            "{screen}"
        );
        assert!(screen.contains("Command"), "{screen}");
        assert!(screen.contains("[ Save for project ]"), "{screen}");
        assert!(screen.contains("-noninteractive"), "{screen}");
        assert_screen!(app, "edit_command_typed");
        // A click on the Hide codes field, then typing a bad code.
        let (x, y) = app.find(|h| {
            matches!(h, HitTarget::Button(a) if matches!(**a, Action::Target(TargetCmd::EditClick(n)) if n == 4))
        });
        app.click(x, y);
        app.keys("9 x 9");
        let screen = app.screen();
        assert!(
            screen.contains("✗ Hide codes: \"9x9\" is not a status code"),
            "{screen}"
        );
        assert!(screen.contains("1 problem"), "{screen}");
        assert_screen!(app, "edit_command_problem");
    }
}

#[test]
fn nmap_snapshot() {
    let api = Fake::default();
    let mut t = fixture_on(&api, "443/tcp");
    t.modal = Some(Modal::Edit(Box::new(example("ssh.nmap.enum", 22, false))));
    let mut app = super::app_with(t, 80, 24);
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("Timing [nmap default"), "{screen}");
    assert!(screen.contains("[x] Service versions (-sV)"), "{screen}");
    assert_screen!(app, "edit_command_nmap");
}

#[test]
fn saving_sends_the_wordlist_picked() {
    let api = Fake::default();
    let mut t = fixture_on(&api, "443/tcp");
    rows_with_root(&mut t, &api);
    let p = ffuf(&t, &AlwaysAllow, &RunOptions::default());
    let d = confirm_for(&mut t, &api, p);
    let mut cx = cx_at(Instant::now());
    t.on_dialog_extra_with(d.id, 0, Some(&api), &mut cx);
    let Some(Modal::Edit(e)) = t.modal.as_mut() else {
        panic!("{:?}", t.modal);
    };
    // The fixture's run context has one list: a second one to pick.
    e.wordlists.push(crate::engine::actions::WordlistInfo {
        name: "big".into(),
        path: "/lists/big.txt".into(),
        problem: None,
        lines: Some(1_200_000),
    });
    let wl = k(e.as_ref(), "wordlist");
    e.set_focus(Focus::Field(wl));
    e.pick(wl, e.wordlists.len() - 1);
    assert_eq!(e.shown_value(wl), "big (1.2M lines)");
    api.clear();
    act(&mut t, &api, Action::Target(TargetCmd::EditOnce));
    let calls = api.calls();
    let [Call::ActionsPrepareOpts(_, o)] = calls.as_slice() else {
        panic!("{calls:?}");
    };
    assert_eq!(o.wordlist.as_deref(), Some("big"));
}

/// Real-app run 2026-12-15: after `Once` the confirm said "kept for this
/// project" though nothing was kept. It says "this run only" now; `Save`
/// still says "kept".
#[test]
fn once_is_named_this_run_only_in_the_confirm() {
    use crate::engine::actions::ActionsReply;
    use crate::tools::target::run;
    for (cmd, note) in [
        (TargetCmd::EditOnce, run::ONCE_NOTE),
        (TargetCmd::EditApply, run::EDITED_NOTE),
    ] {
        let api = Fake::default();
        let mut t = fixture_on(&api, "443/tcp");
        rows_with_root(&mut t, &api);
        let p = ffuf(&t, &AlwaysAllow, &RunOptions::default());
        let d = confirm_for(&mut t, &api, p);
        let mut cx = cx_at(Instant::now());
        t.on_dialog_extra_with(d.id, 0, Some(&api), &mut cx);
        let k = match &t.modal {
            Some(Modal::Edit(e)) => k(e, "threads"),
            other => panic!("{other:?}"),
        };
        act(
            &mut t,
            &api,
            Action::Target(TargetCmd::EditClick(u16::try_from(k).unwrap())),
        );
        act(
            &mut t,
            &api,
            Action::Key(KeyChord::new(Mods::NONE, Key::Backspace)),
        );
        type_in(&mut t, &api, "7");
        api.clear();
        act(&mut t, &api, Action::Target(cmd));
        let calls = api.calls();
        let args = match calls.as_slice() {
            [Call::ActionsPrepareOpts(_, o) | Call::ActionsPrepareSaved(_, o, _)] => o.args.clone(),
            other => panic!("{other:?}"),
        };
        let edited = ffuf(
            &t,
            &AlwaysAllow,
            &RunOptions {
                args,
                ..RunOptions::default()
            },
        );
        let request = last_id(&api, |c| {
            matches!(
                c,
                Call::ActionsPrepareOpts(..) | Call::ActionsPrepareSaved(..)
            )
        });
        let reqs = notice(
            &mut t,
            &api,
            EngineNotice::Actions {
                request,
                result: Ok(ActionsReply::Prepared {
                    result: Box::new(Ok(edited)),
                    edit_refused: None,
                }),
            },
        );
        let [AppRequest::Confirm(d)] = reqs.as_slice() else {
            panic!("{reqs:?}");
        };
        assert!(
            d.message.contains(&note.to_owned()),
            "{cmd:?}: {:?}",
            d.message
        );
    }
}

// ---- PT-G2.2: sslscan and nxc ----------------------------------------------------

/// PT-G2.2: sslscan's fields go before the target (sslscan reads it last);
/// a choice cycles by keys, a checkbox ticks by a click, and the preview
/// is the command the run gets.
#[test]
fn g22_sslscan_fields_go_before_the_target() {
    let mut e = example("tls.sslscan", 443, true);
    assert!(e.problems.is_empty(), "{:?}", e.problems);
    assert_eq!(
        command(&e),
        "/usr/bin/sslscan --no-colour --xml=- www.example:443"
    );
    let protocols = k(&e, "protocols");
    assert_eq!(e.shown_value(protocols), "All (sslscan default)");
    e.set_focus(Focus::Field(protocols));
    e.handle(&Action::Key(KeyChord::new(Mods::NONE, Key::Right)));
    assert_eq!(e.shown_value(protocols), "TLS only");
    let cert = k(&e, "show-certificate");
    e.handle(&Action::Target(TargetCmd::EditClick(
        u16::try_from(cert).unwrap(),
    )));
    e.set_focus(Focus::Field(k(&e, "sni-name")));
    typed(&mut e, "vhost.example");
    assert!(e.problems.is_empty(), "{:?}", e.problems);
    assert_eq!(
        command(&e),
        "/usr/bin/sslscan --no-colour --xml=- --tlsall --show-certificate \
         --sni-name=vhost.example www.example:443"
    );
    // Raw words go before the target too.
    e.handle(&Action::Target(TargetCmd::EditFocusRaw));
    typed(&mut e, "--bugs");
    assert!(
        command(&e).ends_with("--bugs www.example:443"),
        "{}",
        command(&e)
    );
    // A typed path is refused by the edit rules, with their reason.
    let mut e = example("tls.sslscan", 443, true);
    e.set_focus(Focus::Field(k(&e, "sni-name")));
    typed(&mut e, "/etc/hosts");
    assert!(
        e.problems.iter().any(|p| p.message.contains("local file")),
        "{:?}",
        e.problems
    );
    // Once hands the argv to the run (rule 9: back to the confirm).
    let mut e = example("tls.sslscan.rdp", 3389, false);
    e.set_focus(Focus::Field(k(&e, "timeout")));
    typed(&mut e, "5");
    let Outcome::Once(args, _) = e.handle(&Action::Target(TargetCmd::EditOnce)) else {
        panic!("not once");
    };
    assert_eq!(
        args,
        [
            "--no-colour",
            "--xml=-",
            "--rdp",
            "--timeout=5",
            "{host}:{port}"
        ]
    );
}

/// PT-G2.2: nxc's fields follow its fixed command; a bad jitter is a
/// problem of its field; `-x` in Raw is refused with the rule's reason.
#[test]
fn g22_nxc_fields_follow_the_fixed_command() {
    let mut e = example("smb.nxc.info", 445, false);
    assert!(e.problems.is_empty(), "{:?}", e.problems);
    assert_eq!(command(&e), "/usr/bin/nxc smb 192.0.2.10 --port 445");
    e.set_focus(Focus::Field(k(&e, "smb-timeout")));
    typed(&mut e, "5");
    let smbv1 = k(&e, "no-smbv1");
    e.set_focus(Focus::Field(smbv1));
    e.handle(&key(' '));
    assert_eq!(
        command(&e),
        "/usr/bin/nxc smb 192.0.2.10 --port 445 --smb-timeout 5 --no-smbv1"
    );
    e.set_focus(Focus::Field(k(&e, "jitter")));
    typed(&mut e, "3-1");
    assert_eq!(e.problems.len(), 1);
    assert!(
        e.problems[0].message.starts_with("Jitter: "),
        "{:?}",
        e.problems
    );
    let mut e = example("smb.nxc.info", 445, false);
    e.handle(&Action::Target(TargetCmd::EditFocusRaw));
    typed(&mut e, "-x whoami");
    assert_eq!(e.problems[0].at, Some(Focus::Raw));
    assert!(
        e.problems[0]
            .message
            .contains("runs a command on the target"),
        "{:?}",
        e.problems
    );
}

#[test]
fn g22_snapshots() {
    for (id, port, tls, name) in [
        ("tls.sslscan", 443, true, "edit_command_sslscan"),
        ("smb.nxc.info", 445, false, "edit_command_nxc"),
    ] {
        for (w, h) in [(80, 24), (120, 40)] {
            let api = Fake::default();
            let mut t = fixture_on(&api, "443/tcp");
            t.modal = Some(Modal::Edit(Box::new(example(id, port, tls))));
            let mut app = super::app_with(t, w, h);
            app.settle();
            let screen = app.screen();
            assert!(screen.contains("Edit command ·"), "{screen}");
            assert!(screen.contains("Raw arguments"), "{screen}");
            assert_screen!(app, name);
        }
    }
}
