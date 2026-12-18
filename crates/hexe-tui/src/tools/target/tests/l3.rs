//! Wordlists that just work (L3): the `needs a wordlist` dialog offers a
//! list found on this system (`Use this list`, saved through the J5
//! writer) and `Choose file…` (a path prompt checked off the UI thread),
//! a missing file or a directory disables the row (QA-144), the confirm
//! offers the other configured lists, and reopening the menu asks for the
//! rows again (QA-145).

use std::collections::BTreeMap;
use std::path::PathBuf;

use hexe_core::actions::{
    ActionEntry, Availability, CredEnv, PrepareEnv, PreparedAction, RunOptions, TrustedActions,
};
use hexe_core::tools::{AlwaysAllow, TargetPolicy};

use super::s3::row;
use super::s3::*;
use super::*;
use crate::app::Overlay;
use crate::dialog::{Button, Dialog};
use crate::engine::actions::{ActionsReply, RunContext, WordlistInfo};
use crate::menu::Entry;
use crate::testkit::assert_screen;
use crate::tools::target::run;

const FOUND: &str = "/usr/share/seclists/Discovery/Web-Content/common.txt";

/// ffuf installed; `lists` configured, `problems` with them.
fn env_rows(
    t: &Target,
    lists: &[(&str, &str)],
    problems: &[(&str, &'static str)],
    policy: &dyn TargetPolicy,
) -> Vec<ActionEntry> {
    let (h, s) = selected(t);
    let mut tools = BTreeMap::new();
    tools.insert(
        "ffuf".to_owned(),
        Availability::Present {
            path: PathBuf::from("/usr/bin/ffuf"),
            version: None,
        },
    );
    let wordlists: BTreeMap<String, PathBuf> = lists
        .iter()
        .map(|(n, p)| ((*n).to_owned(), PathBuf::from(p)))
        .collect();
    let problems: BTreeMap<String, &'static str> = problems
        .iter()
        .map(|(n, w)| ((*n).to_owned(), *w))
        .collect();
    let trusted = TrustedActions::new();
    let env = PrepareEnv {
        session: None,
        policy,
        tools: &tools,
        wordlists: &wordlists,
        wordlist_problems: &problems,
        trusted: &trusted,
        creds: CredEnv::NONE,
    };
    registry().actions_for(&s, &h, &env)
}

fn prepared_with(t: &Target, lists: &[(&str, &str)], options: &RunOptions) -> PreparedAction {
    let (h, s) = selected(t);
    let mut tools = BTreeMap::new();
    tools.insert(
        "ffuf".to_owned(),
        Availability::Present {
            path: PathBuf::from("/usr/bin/ffuf"),
            version: None,
        },
    );
    let wordlists: BTreeMap<String, PathBuf> = lists
        .iter()
        .map(|(n, p)| ((*n).to_owned(), PathBuf::from(p)))
        .collect();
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
    registry()
        .prepare_with("http.ffuf.common", &h, &s, &env, options)
        .unwrap()
}

/// Answers the rows request with `entries` and `run`.
fn deliver_rows(t: &mut Target, api: &Fake, entries: Vec<ActionEntry>, run: RunContext) {
    let (h, s) = selected(t);
    let request = last_id(api, |c| matches!(c, Call::ActionsFor(_)));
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

/// The index of `label`'s row among the rows.
fn row_index(t: &mut Target, api: &Fake, label: &str) -> u16 {
    let rows: Vec<Entry> = run_menu(t, api)
        .into_iter()
        .filter(|e| !matches!(e, Entry::Separator))
        .collect();
    let i = rows
        .iter()
        .position(|e| e.label().starts_with(label))
        .unwrap();
    u16::try_from(i).unwrap()
}

fn the_dialog(reqs: &[AppRequest]) -> Dialog {
    match reqs {
        [AppRequest::Confirm(d)] => (**d).clone(),
        other => panic!("{other:?}"),
    }
}

fn found(name: &str) -> RunContext {
    let mut run = RunContext::default();
    run.found.insert(name.to_owned(), PathBuf::from(FOUND));
    run
}

#[test]
fn a_missing_wordlist_offers_the_list_found_and_saves_it() {
    let api = Fake::default();
    let mut t = fixture_on(&api, "443/tcp");
    let entries = env_rows(&t, &[], &[], &AlwaysAllow);
    deliver_rows(&mut t, &api, entries, found("common"));
    let ffuf = row(&run_menu(&mut t, &api), "ffuf: common paths").clone();
    assert_eq!(ffuf.reason(), Some("no wordlist"));
    let n = row_index(&mut t, &api, "ffuf: common paths");
    api.clear();
    let d = the_dialog(&cmd(&mut t, &api, TargetCmd::RunEntry(n)));
    assert!(api.calls().is_empty(), "nothing prepared");
    assert_eq!(d.title, "ffuf: common paths needs a wordlist");
    assert_eq!(d.confirm, "Use this list");
    assert_eq!(d.selected, Button::Confirm);
    assert_eq!(d.command(), Some(FOUND));
    assert_eq!(
        d.buttons().iter().map(|(_, l)| *l).collect::<Vec<_>>(),
        ["Use this list", "Choose file…", "Close"]
    );
    let text = d.message.join(" ") + d.code.as_ref().unwrap().after.join(" ").as_str();
    assert!(text.contains("Settings › Wordlists"), "{text}");
    assert!(text.contains("[wordlists] common in config.toml"), "{text}");
    assert!(!text.contains("config directory"), "{text}");
    // Enter on Use: one write of `[wordlists] common`, nothing else.
    let mut cx = cx_at(Instant::now());
    t.on_dialog_with(d.id, true, Some(&api), &mut cx);
    let reqs = cx.take_requests();
    assert!(
        matches!(reqs.as_slice(), [AppRequest::SaveWordlist { name, path, replace: false }]
            if name == "common" && path == FOUND),
        "{reqs:?}"
    );
}

#[test]
fn choose_file_asks_for_a_path_and_checks_it_off_the_ui_thread() {
    let api = Fake::default();
    let mut t = fixture_on(&api, "443/tcp");
    let entries = env_rows(&t, &[], &[], &AlwaysAllow);
    deliver_rows(&mut t, &api, entries, found("common"));
    let n = row_index(&mut t, &api, "ffuf: common paths");
    let d = the_dialog(&cmd(&mut t, &api, TargetCmd::RunEntry(n)));
    // The extra button: the path prompt.
    let mut cx = cx_at(Instant::now());
    t.on_dialog_extra_with(d.id, 0, Some(&api), &mut cx);
    assert!(cx.take_requests().is_empty());
    let Some(Modal::Path(p)) = &t.modal else {
        panic!("no prompt: {:?}", t.modal);
    };
    assert_eq!(p.title(), "Choose a wordlist");
    api.clear();
    type_in(&mut t, &api, "~/lists/dir");
    act(&mut t, &api, Action::Confirm);
    assert_eq!(api.calls(), [Call::CheckWordlist("~/lists/dir".into())]);
    // QA-144: a directory is refused with the reason; the prompt stays.
    let request = last_id(&api, |c| matches!(c, Call::CheckWordlist(_)));
    let reqs = notice(
        &mut t,
        &api,
        EngineNotice::Actions {
            request,
            result: Ok(ActionsReply::WordlistChecked {
                typed: "~/lists/dir".into(),
                result: Err("it is a directory, not a file"),
            }),
        },
    );
    assert!(reqs.is_empty(), "{reqs:?}");
    let Some(Modal::Path(p)) = &t.modal else {
        panic!("prompt closed");
    };
    assert_eq!(
        p.error.as_deref(),
        Some("Not a wordlist · it is a directory, not a file")
    );
    act(&mut t, &api, Action::Confirm);
    let request = last_id(&api, |c| matches!(c, Call::CheckWordlist(_)));
    let reqs = notice(
        &mut t,
        &api,
        EngineNotice::Actions {
            request,
            result: Ok(ActionsReply::WordlistChecked {
                typed: "~/lists/dir".into(),
                result: Ok(PathBuf::from("/home/u/lists/common.txt")),
            }),
        },
    );
    assert!(t.modal.is_none(), "closed once saved");
    assert!(
        matches!(reqs.as_slice(), [AppRequest::SaveWordlist { name, path, replace: false }]
            if name == "common" && path == "/home/u/lists/common.txt"),
        "{reqs:?}"
    );
}

#[test]
fn nothing_found_makes_choose_file_the_default() {
    let api = Fake::default();
    let mut t = fixture_on(&api, "443/tcp");
    let entries = env_rows(&t, &[], &[], &AlwaysAllow);
    deliver_rows(&mut t, &api, entries, RunContext::default());
    let n = row_index(&mut t, &api, "ffuf: common paths");
    let d = the_dialog(&cmd(&mut t, &api, TargetCmd::RunEntry(n)));
    assert_eq!(d.confirm, "Choose file…");
    assert!(d.extras.is_empty());
    assert!(d.message.join(" ").contains("SecLists, dirb"));
    let mut cx = cx_at(Instant::now());
    t.on_dialog_with(d.id, true, Some(&api), &mut cx);
    assert!(matches!(&t.modal, Some(Modal::Path(p)) if p.title() == "Choose a wordlist"));
}

/// QA-144: a configured wordlist whose file is missing (or a directory)
/// disables the row with the reason, and the dialog replaces the entry.
#[test]
fn a_missing_file_or_a_directory_disables_the_row() {
    let api = Fake::default();
    let mut t = fixture_on(&api, "443/tcp");
    let entries = env_rows(
        &t,
        &[("common", "/nope/common.txt")],
        &[("common", "no file at that path")],
        &AlwaysAllow,
    );
    deliver_rows(&mut t, &api, entries, found("common"));
    let ffuf = row(&run_menu(&mut t, &api), "ffuf: common paths").clone();
    assert_eq!(ffuf.reason(), Some("no wordlist"));
    let n = row_index(&mut t, &api, "ffuf: common paths");
    let d = the_dialog(&cmd(&mut t, &api, TargetCmd::RunEntry(n)));
    assert!(
        d.message[0].contains("[wordlists] entry common cannot be used: no file at that path"),
        "{:?}",
        d.message
    );
    let mut cx = cx_at(Instant::now());
    t.on_dialog_with(d.id, true, Some(&api), &mut cx);
    assert!(
        matches!(
            cx.take_requests().as_slice(),
            [AppRequest::SaveWordlist { replace: true, .. }]
        ),
        "an unusable entry is replaced"
    );
}

/// L3: with two usable lists the confirm says which one and offers
/// `Wordlist…`; a pick prepares the run again with it.
#[test]
fn the_confirm_offers_the_other_configured_wordlists() {
    let api = Fake::default();
    let mut t = fixture_on(&api, "443/tcp");
    let lists = [("big", "/lists/big.txt"), ("common", "/lists/common.txt")];
    let entries = env_rows(&t, &lists, &[], &AlwaysAllow);
    let run = RunContext {
        wordlists: lists
            .iter()
            .map(|(n, p)| WordlistInfo {
                lines: None,
                name: (*n).into(),
                path: PathBuf::from(p),
                problem: None,
            })
            .collect(),
        ..RunContext::default()
    };
    deliver_rows(&mut t, &api, entries, run);
    let n = row_index(&mut t, &api, "ffuf: common paths");
    cmd(&mut t, &api, TargetCmd::RunEntry(n));
    let p = prepared_with(&t, &lists, &RunOptions::default());
    let d = the_dialog(&deliver_prepared(&mut t, &api, p));
    assert!(
        d.message
            .contains(&"Wordlist: common · W picks another".to_owned()),
        "{:?}",
        d.message
    );
    // L5 puts Edit command… first; L11b adds the live-recording toggle.
    assert_eq!(d.extras.len(), 3);
    assert_eq!(d.extras[1].label, "Wordlist…");
    assert!(d.extras[2]
        .label
        .contains(crate::tools::target::run::RECORD_LIVE));
    let mut cx = cx_at(Instant::now());
    t.on_dialog_extra_with(d.id, 1, Some(&api), &mut cx);
    let reqs = cx.take_requests();
    let [AppRequest::OpenOverlay(o)] = reqs.as_slice() else {
        panic!("{reqs:?}");
    };
    let Overlay::Menu(m) = &**o else {
        panic!("not a menu");
    };
    let labels: Vec<&str> = m.entries().iter().map(Entry::label).collect();
    assert!(labels[0].starts_with("big · /lists/big.txt"), "{labels:?}");
    // Review should-fix 1: Esc in the menu runs RunResume, which shows the
    // same confirm again.
    assert_eq!(
        m.on_close.as_deref(),
        Some(&Action::Target(TargetCmd::RunResume))
    );
    let again = cmd(&mut t, &api, TargetCmd::RunResume);
    let [AppRequest::Confirm(back)] = again.as_slice() else {
        panic!("{again:?}");
    };
    assert_eq!(back.title, d.title);
    assert_eq!(back.command(), d.command());
    let mut cx = cx_at(Instant::now());
    t.on_dialog_extra_with(back.id, 1, Some(&api), &mut cx);
    api.clear();
    cmd(&mut t, &api, TargetCmd::RunWordlist(0));
    assert_eq!(
        api.calls(),
        [Call::ActionsPrepareOpts(
            "http.ffuf.common".into(),
            RunOptions {
                wordlist: Some("big".into()),
                ..RunOptions::default()
            }
        )]
    );
}

/// QA-145: opening the menu again asks for the rows again (the engine
/// looks for missing tools anew), keeping the old rows until the answer;
/// a second open while one is in flight asks nothing more.
#[test]
fn reopening_the_menu_asks_for_the_rows_again() {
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
    t.menu_refresh(Some(&api));
    assert_eq!(asked(&api), 2);
    t.menu_refresh(Some(&api));
    assert_eq!(asked(&api), 2, "one request at a time");
    // The held rows stay meanwhile: no `checking…` flash.
    let m = super::s3::r_menu(&mut t, Some(&api));
    assert_ne!(m.entries()[0].reason(), Some(run::CHECKING));
    // ffuf installed since: the answer enables its rows.
    let mut tools_present = env_rows(&t, &[("common", "/lists/common.txt")], &[], &AlwaysAllow);
    tools_present.retain(|e| e.def.tool == "ffuf");
    deliver_rows(&mut t, &api, tools_present, RunContext::default());
    let ffuf = row(&run_menu(&mut t, &api), "ffuf: common paths").clone();
    assert!(ffuf.enabled(), "{ffuf:?}");
}

#[test]
fn snapshots_wordlist_dialogs() {
    for (w, h) in [(80, 24), (200, 60)] {
        let api = Fake::default();
        let mut t = fixture_on(&api, "443/tcp");
        let entries = env_rows(&t, &[], &[], &AlwaysAllow);
        deliver_rows(&mut t, &api, entries, found("common"));
        let n = row_index(&mut t, &api, "ffuf: common paths");
        let d = the_dialog(&cmd(&mut t, &api, TargetCmd::RunEntry(n)));
        let mut app = super::app_with(t, w, h);
        app.settle();
        app.request(AppRequest::Confirm(Box::new(d)));
        assert!(
            app.screen().contains("[ Choose file… ]"),
            "{}",
            app.screen()
        );
        assert_screen!(app, "wordlist_found");
        // `c` presses Choose file…: the prompt opens over Services.
        app.keys("c");
        assert!(
            app.screen().contains("Choose a wordlist"),
            "{}",
            app.screen()
        );
        assert_screen!(app, "wordlist_prompt");
    }
}

/// The app writes `[wordlists]` through the J5 queue; without an engine
/// (or a config) it says so instead of dropping the choice.
#[test]
fn saving_a_wordlist_before_the_engine_is_up_says_so() {
    let mut app = crate::testkit::App::sized(80, 24);
    app.request(AppRequest::SaveWordlist {
        name: "common".into(),
        path: FOUND.into(),
        replace: false,
    });
    assert_eq!(app.toast(), "Not saved · hexe is still starting");
}
