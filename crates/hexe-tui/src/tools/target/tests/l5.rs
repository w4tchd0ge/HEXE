//! The ffuf command a tester expects (L5): the confirm shows the real
//! output path (QA-192) and offers `Edit command…`; the editor's list goes
//! back through prepare (remembered or forgotten for the project); one
//! spelling of the target; a named host's scope reads the name tools
//! target, and `a` takes that name in (QA-142).

use std::collections::BTreeMap;
use std::path::PathBuf;

use hexe_core::actions::{
    Availability, CredEnv, PrepareEnv, PreparedAction, RunOptions, TrustedActions,
};
use hexe_core::scope::{Scope, ScopeRule};
use hexe_core::tools::{AlwaysAllow, TargetPolicy};

use super::s3::*;
use super::*;
use crate::dialog::Dialog;
use crate::engine::actions::{ActionsReply, RunContext, SavedArgs};
use crate::testkit::assert_screen;
use crate::tools::target::run;

/// ffuf prepared on the selected service with `options`.
pub(super) fn ffuf(t: &Target, policy: &dyn TargetPolicy, options: &RunOptions) -> PreparedAction {
    let (h, s) = selected(t);
    let mut tools = BTreeMap::new();
    tools.insert(
        "ffuf".to_owned(),
        Availability::Present {
            path: PathBuf::from("/usr/bin/ffuf"),
            version: None,
        },
    );
    let mut wordlists = BTreeMap::new();
    wordlists.insert(
        "common".to_owned(),
        PathBuf::from("/usr/share/seclists/Discovery/Web-Content/common.txt"),
    );
    let trusted = TrustedActions::new();
    let env = PrepareEnv {
        session: None,
        policy,
        tools: &tools,
        wordlists: &wordlists,
        wordlist_problems: &BTreeMap::new(),
        trusted: &trusted,
        creds: CredEnv::NONE,
    };
    registry()
        .prepare_with("http.ffuf.common", &h, &s, &env, options)
        .unwrap()
}

/// The rows (built-ins, ffuf installed) with a job root, answered.
pub(super) fn rows_with_root(t: &mut Target, api: &Fake) {
    let (h, s) = selected(t);
    let request = last_id(api, |c| matches!(c, Call::ActionsFor(_)));
    let mut tools = BTreeMap::new();
    tools.insert(
        "ffuf".to_owned(),
        Availability::Present {
            path: PathBuf::from("/usr/bin/ffuf"),
            version: None,
        },
    );
    let mut wordlists = BTreeMap::new();
    wordlists.insert("common".to_owned(), PathBuf::from("/lists/common.txt"));
    let trusted = TrustedActions::new();
    let env = PrepareEnv {
        session: None,
        policy: &AlwaysAllow,
        tools: &tools,
        wordlists: &wordlists,
        wordlist_problems: &BTreeMap::new(),
        trusted: &trusted,
        creds: CredEnv::NONE,
    };
    let entries = registry().actions_for(&s, &h, &env);
    let run = RunContext {
        job_root: PathBuf::from("/tmp"),
        ..RunContext::default()
    };
    notice(
        t,
        api,
        EngineNotice::Actions {
            request,
            result: Ok(ActionsReply::Entries {
                host: h.id,
                service: s.id,
                entries,
                run: Box::new(run),
            }),
        },
    );
}

/// Runs ffuf's row and answers the prepare with `p`: the confirm.
pub(super) fn confirm_for(t: &mut Target, api: &Fake, p: PreparedAction) -> Dialog {
    let rows: Vec<crate::menu::Entry> = run_menu(t, api)
        .into_iter()
        .filter(|e| !matches!(e, crate::menu::Entry::Separator))
        .collect();
    let n = rows
        .iter()
        .position(|e| e.label().starts_with("ffuf: common paths"))
        .unwrap();
    cmd(t, api, TargetCmd::RunEntry(u16::try_from(n).unwrap()));
    let reqs = deliver_prepared(t, api, p);
    match reqs.as_slice() {
        [AppRequest::Confirm(d)] => (**d).clone(),
        other => panic!("{other:?}"),
    }
}

/// QA-2997: the definition's note describes its own args, so an edited
/// command's confirm leaves it out; the unedited confirm keeps it.
#[test]
fn qa2997_an_edited_confirm_leaves_the_definitions_note_out() {
    let has_note = |d: &Dialog| {
        d.code
            .as_ref()
            .is_some_and(|c| c.after.iter().any(|l| l.contains("filters soft 404s")))
    };
    // Unedited: the note shows.
    let api = Fake::default();
    let mut t = fixture_on(&api, "443/tcp");
    rows_with_root(&mut t, &api);
    let p = ffuf(&t, &AlwaysAllow, &RunOptions::default());
    let d = confirm_for(&mut t, &api, p.clone());
    assert!(
        has_note(&d),
        "the unedited confirm keeps the definition's note: {:?}",
        d.code.as_ref().map(|c| &c.after)
    );
    // Edited: the note is left out.
    let api = Fake::default();
    let mut t = fixture_on(&api, "443/tcp");
    rows_with_root(&mut t, &api);
    let p = ffuf(&t, &AlwaysAllow, &RunOptions::default());
    let edited = ffuf(
        &t,
        &AlwaysAllow,
        &RunOptions {
            args: Some(p.args_text().to_vec()),
            ..RunOptions::default()
        },
    );
    let d = confirm_for(&mut t, &api, edited);
    assert!(
        !has_note(&d),
        "the edited confirm leaves the definition's note out: {:?}",
        d.code.as_ref().map(|c| &c.after)
    );
}

#[test]
fn the_confirm_shows_the_output_path_the_origin_and_edit_command() {
    let api = Fake::default();
    let mut t = fixture_on(&api, "443/tcp");
    rows_with_root(&mut t, &api);
    let p = ffuf(&t, &AlwaysAllow, &RunOptions::default());
    let d = confirm_for(&mut t, &api, p);
    let command = d.command().unwrap();
    // QA-192: the real path but for the random part; {origin} has no :443.
    assert!(
        command.contains("-o /tmp/hexe-job-XXXXXX/output "),
        "{command}"
    );
    assert!(!command.contains("output_file"), "{command}");
    assert!(
        command.contains("-u https://www.example/FUZZ "),
        "{command}"
    );
    assert!(command.contains(" -ac -t 40 -rate 100 "), "{command}");
    // The definition's note, then where the output goes.
    assert_eq!(
        d.code.as_ref().unwrap().after,
        [
            "-ac filters soft 404s · 40 threads · ≤ 100 req/s".to_owned(),
            run::OUTPUT_NOTE.to_owned()
        ]
    );
    // One spelling: the lead names the target as the command does.
    assert_eq!(d.message[0], "Active action on www.example:443/tcp.");
    assert_eq!(
        d.buttons().iter().map(|(_, l)| *l).collect::<Vec<_>>(),
        ["Run", run::EDIT_COMMAND, "Cancel"]
    );
    // L11b: an ffuf confirm's keys hint the live-recording toggle; the
    // droppable `Esc cancels` gives way to keep it within 56 cells.
    assert_eq!(
        d.keys,
        "Enter runs · E edits · L records live · Space ticks"
    );
}

#[test]
fn edit_command_applies_through_prepare_and_is_remembered() {
    let api = Fake::default();
    let mut t = fixture_on(&api, "443/tcp");
    rows_with_root(&mut t, &api);
    let p = ffuf(&t, &AlwaysAllow, &RunOptions::default());
    let d = confirm_for(&mut t, &api, p.clone());
    let mut cx = cx_at(Instant::now());
    t.on_dialog_extra_with(d.id, 0, Some(&api), &mut cx);
    // G2: ffuf declares options, so the typed dialog opens.
    let Some(Modal::Edit(e)) = &t.modal else {
        panic!("no editor: {:?}", t.modal);
    };
    assert_eq!(e.args(), p.args_text());
    // Add `-fc 404` in Hide codes (Raw arguments: `-H 'X: 1'`).
    let k = e
        .options()
        .options
        .iter()
        .position(|o| o.id == "hide-codes")
        .unwrap();
    act(
        &mut t,
        &api,
        Action::Target(TargetCmd::EditClick(u16::try_from(k).unwrap())),
    );
    type_in(&mut t, &api, "404");
    act(&mut t, &api, Action::Target(TargetCmd::EditFocusRaw));
    type_in(&mut t, &api, "-H 'X: 1'");
    api.clear();
    act(&mut t, &api, Action::Target(TargetCmd::EditApply));
    assert!(t.modal.is_none(), "applied");
    let mut want = p.args_text().to_vec();
    want.splice(5..5, ["-fc".to_owned(), "404".to_owned()]);
    let tail = want.len() - 5;
    want.splice(tail..tail, ["-H".to_owned(), "X: 1".to_owned()]);
    assert_eq!(
        api.calls(),
        [Call::ActionsPrepareSaved(
            "http.ffuf.common".into(),
            RunOptions {
                args: Some(want.clone()),
                ..RunOptions::default()
            },
            SavedArgs::Save
        )]
    );
    // The answer: the edited confirm says so and offers no "don't ask".
    let edited = ffuf(
        &t,
        &AlwaysAllow,
        &RunOptions {
            args: Some(want),
            ..RunOptions::default()
        },
    );
    let request = last_id(&api, |c| matches!(c, Call::ActionsPrepareSaved(..)));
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
        d.message.contains(&run::EDITED_NOTE.to_owned()),
        "{:?}",
        d.message
    );
    assert!(d.check.is_none(), "never don't ask again for an edit");
    assert!(d.command().unwrap().contains(" -fc 404"));
    // The saved edit reads back into the fields.
    let mut cx = cx_at(Instant::now());
    t.on_dialog_extra_with(d.id, 0, Some(&api), &mut cx);
    let Some(Modal::Edit(e)) = &t.modal else {
        panic!("no editor: {:?}", t.modal);
    };
    assert_eq!(e.shown_value(k), "404");
    assert_eq!(e.raw.text(), "-H 'X: 1'");
    // Reset: the action's own command, the remembered edit forgotten.
    api.clear();
    act(&mut t, &api, Action::Target(TargetCmd::EditResetAll));
    assert!(t.modal.is_none());
    assert!(
        matches!(api.calls().as_slice(), [Call::ActionsPrepareSaved(_, o, SavedArgs::Forget)] if o.args.is_none()),
        "{:?}",
        api.calls()
    );
}

#[test]
fn a_bad_edit_stays_in_the_editor_and_a_click_resets() {
    let api = Fake::default();
    let mut t = fixture_on(&api, "443/tcp");
    rows_with_root(&mut t, &api);
    let p = ffuf(&t, &AlwaysAllow, &RunOptions::default());
    let d = confirm_for(&mut t, &api, p);
    let mut cx = cx_at(Instant::now());
    t.on_dialog_extra_with(d.id, 0, Some(&api), &mut cx);
    // Threads: `4x` is not a number; Save and Once stay in the dialog.
    let k = match &t.modal {
        Some(Modal::Edit(e)) => e
            .options()
            .options
            .iter()
            .position(|o| o.id == "threads")
            .unwrap(),
        other => panic!("{other:?}"),
    };
    act(
        &mut t,
        &api,
        Action::Target(TargetCmd::EditClick(u16::try_from(k).unwrap())),
    );
    type_in(&mut t, &api, "x");
    api.clear();
    act(&mut t, &api, Action::Target(TargetCmd::EditApply));
    act(&mut t, &api, Action::Target(TargetCmd::EditOnce));
    let Some(Modal::Edit(e)) = &t.modal else {
        panic!("closed on a bad edit");
    };
    assert!(
        e.problems[0]
            .message
            .starts_with("Threads: \"40x\" is not a whole number"),
        "{:?}",
        e.problems
    );
    assert!(api.calls().is_empty(), "nothing prepared");
    // The field's ↺ by the mouse puts 40 back.
    act(
        &mut t,
        &api,
        Action::Target(TargetCmd::EditResetAt(u16::try_from(k).unwrap())),
    );
    let Some(Modal::Edit(e)) = &t.modal else {
        panic!("closed");
    };
    assert!(e.problems.is_empty(), "{:?}", e.problems);
    // Esc cancels without a call.
    act(&mut t, &api, Action::Cancel);
    assert!(t.modal.is_none());
    assert!(api.calls().is_empty());
}

/// QA-142: `a` on a host named by the tester takes that name in with its
/// address, so the detail says `● in scope` and the run does not ask.
#[test]
fn add_host_to_scope_covers_the_name_tools_target() {
    let api = Fake::default();
    let mut t = fixture_on(&api, "192.0.2.10");
    // The first include asks once; confirm it.
    let reqs = cmd(&mut t, &api, TargetCmd::IncludeHost);
    if let [AppRequest::Confirm(d)] = reqs.as_slice() {
        let mut cx = cx_at(Instant::now());
        t.on_dialog_with(d.id, true, Some(&api), &mut cx);
    }
    let scope = api.last_scope();
    let hosts: Vec<String> = scope.include.iter().map(|r| r.host.to_string()).collect();
    assert!(hosts.iter().any(|h| h.contains("192.0.2.10")), "{hosts:?}");
    assert!(hosts.iter().any(|h| h.contains("www.example")), "{hosts:?}");
    // The run's scope check agrees with the detail.
    let mut t = fixture_on(&api, "443/tcp");
    let p = ffuf(&t, &scope, &RunOptions::default());
    assert!(!p.needs_scope_override(), "{:?}", p.scope());
    notice(&mut t, &api, EngineNotice::ScopeChanged);
    let (h, _) = selected(&t);
    assert_eq!(
        t.services.host_scope(&h),
        hexe_core::scope::ScopeStatus::InScope
    );
    // Only the address in scope: the detail names the name, Run asks.
    let only = Scope::new().include(ScopeRule::host("192.0.2.10").unwrap());
    *api.scope.borrow_mut() = only.clone();
    notice(&mut t, &api, EngineNotice::ScopeChanged);
    assert_eq!(t.services.scope_gap(&h).as_deref(), Some("www.example"));
    assert!(ffuf(&t, &only, &RunOptions::default()).needs_scope_override());
}

#[test]
fn snapshots_l5() {
    for (w, h) in [(80, 24), (200, 60)] {
        let api = Fake::default();
        let mut t = fixture_on(&api, "443/tcp");
        rows_with_root(&mut t, &api);
        let p = ffuf(&t, &AlwaysAllow, &RunOptions::default());
        let d = confirm_for(&mut t, &api, p);
        let mut app = super::app_with(t, w, h);
        app.settle();
        app.request(AppRequest::Confirm(Box::new(d)));
        let screen = app.screen();
        assert!(screen.contains("[ Run ]"), "{screen}");
        assert!(screen.contains("[ Edit command… ]"), "{screen}");
        assert_screen!(app, "run_ffuf_confirm");
        // `e` opens the editor.
        app.keys("e");
        assert!(
            app.screen().contains("Edit command · ffuf"),
            "{}",
            app.screen()
        );
        assert_screen!(app, "edit_command");
    }
}
