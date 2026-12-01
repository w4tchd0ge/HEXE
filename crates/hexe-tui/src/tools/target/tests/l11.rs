//! ffuf with your session (L11): the run confirm offers `[ ] Send my
//! session (Cookie/Authorization) with each request` when history has a template for the service's origin
//! (hidden otherwise), names the template, and `S` or a click prepares
//! the run again with the `-request «session template #N»` command.

use std::collections::BTreeMap;
use std::path::PathBuf;

use hexe_core::actions::{
    ActionEntry, Availability, CredEnv, PrepareEnv, PreparedAction, RunOptions, SessionSource,
    TrustedActions,
};
use hexe_core::history::HistoryId;
use hexe_core::tools::AlwaysAllow;

use super::s3::*;
use super::*;
use crate::dialog::Dialog;
use crate::engine::actions::{ActionsReply, RunContext};
use crate::testkit::assert_screen;
use crate::tools::target::run;

fn source() -> SessionSource {
    SessionSource {
        id: HistoryId(1234),
        method: "GET".into(),
        path: "/account".into(),
        carried: vec!["Cookie".into(), "Authorization".into()],
    }
}

fn tools() -> BTreeMap<String, Availability> {
    let mut tools = BTreeMap::new();
    tools.insert(
        "ffuf".to_owned(),
        Availability::Present {
            path: PathBuf::from("/usr/bin/ffuf"),
            version: None,
        },
    );
    tools
}

fn lists() -> BTreeMap<String, PathBuf> {
    [("common", "/lists/common.txt")]
        .iter()
        .map(|(n, p)| ((*n).to_owned(), PathBuf::from(p)))
        .collect()
}

fn rows(t: &Target) -> Vec<ActionEntry> {
    let (h, s) = selected(t);
    let (tools, lists, trusted) = (tools(), lists(), TrustedActions::new());
    let env = PrepareEnv {
        session: None,
        policy: &AlwaysAllow,
        tools: &tools,
        wordlists: &lists,
        wordlist_problems: &BTreeMap::new(),
        trusted: &trusted,
        creds: CredEnv::NONE,
    };
    registry().actions_for(&s, &h, &env)
}

fn prepared_with(t: &Target, src: Option<&SessionSource>, session: bool) -> PreparedAction {
    prepared_opts(t, src, session, false)
}

fn prepared_opts(
    t: &Target,
    src: Option<&SessionSource>,
    session: bool,
    record_live: bool,
) -> PreparedAction {
    let (h, s) = selected(t);
    let (tools, lists, trusted) = (tools(), lists(), TrustedActions::new());
    let env = PrepareEnv {
        session: src,
        policy: &AlwaysAllow,
        tools: &tools,
        wordlists: &lists,
        wordlist_problems: &BTreeMap::new(),
        trusted: &trusted,
        creds: CredEnv::NONE,
    };
    let options = RunOptions {
        session,
        record_live,
        ..RunOptions::default()
    };
    registry()
        .prepare_with("http.ffuf.common", &h, &s, &env, &options)
        .unwrap()
}

/// The live-recording note among the command's `after` notes, if present.
fn live_note(d: &Dialog) -> Option<String> {
    d.code
        .as_ref()?
        .after
        .iter()
        .find(|m| m.starts_with("Live:"))
        .cloned()
}

fn the_dialog(reqs: &[AppRequest]) -> Dialog {
    match reqs {
        [AppRequest::Confirm(d)] => (**d).clone(),
        other => panic!("{other:?}"),
    }
}

/// Target on the https service with the rows answered and ffuf's row run:
/// the prepare is in flight.
fn running(api: &Fake) -> Target {
    let mut t = fixture_on(api, "443/tcp");
    let (h, s) = selected(&t);
    let entries = rows(&t);
    let request = last_id(api, |c| matches!(c, Call::ActionsFor(_)));
    notice(
        &mut t,
        api,
        EngineNotice::Actions {
            request,
            result: Ok(ActionsReply::Entries {
                host: h.id,
                service: s.id,
                entries,
                run: Box::new(RunContext::default()),
            }),
        },
    );
    let n = registry_index(&t, "http.ffuf.common");
    cmd(&mut t, api, TargetCmd::RunEntry(n));
    t
}

/// The confirm for `p`, answering the newest prepare (`opts`: the toggle's).
fn confirm(t: &mut Target, api: &Fake, p: PreparedAction, opts: bool) -> Dialog {
    let request = last_id(api, |c| {
        if opts {
            matches!(c, Call::ActionsPrepareOpts(..))
        } else {
            matches!(c, Call::ActionsPrepare(_))
        }
    });
    the_dialog(&notice(
        t,
        api,
        EngineNotice::Actions {
            request,
            result: Ok(ActionsReply::Prepared {
                result: Box::new(Ok(p)),
                edit_refused: None,
            }),
        },
    ))
}

#[test]
fn no_template_no_option() {
    let api = Fake::default();
    let mut t = running(&api);
    let p = prepared_with(&t, None, false);
    let d = confirm(&mut t, &api, p, false);
    // No session toggle; L11b's live-recording toggle is still offered on
    // an ffuf run (its own row, off by default).
    assert_eq!(
        d.toggles(),
        [(1, format!("[ ] {} · L", run::RECORD_LIVE))],
        "{:?}",
        d.extras
    );
    assert!(!d.message.iter().any(|m| m.contains("Session")));
}

#[test]
fn the_option_is_off_names_the_template_and_s_turns_it_on() {
    let api = Fake::default();
    let mut t = running(&api);
    let src = source();
    let p = prepared_with(&t, Some(&src), false);
    let d = confirm(&mut t, &api, p, false);
    assert_eq!(
        d.toggles(),
        [
            (1, format!("[ ] {} · S", run::USE_SESSION)),
            (2, format!("[ ] {} · L", run::RECORD_LIVE)),
        ],
        "the session toggle, then L11b's live-recording toggle"
    );
    assert!(!d.buttons().iter().any(|(_, l)| l.contains("session")));
    assert!(
        d.message
            .contains(&"Session in history: #1234 GET /account · not sent".to_owned()),
        "{:?}",
        d.message
    );
    assert!(d.command().unwrap().contains(" -u https://"));
    // UX §15.31 #3 / §15.33 #3: the keys say S and L; the droppable tail
    // (Space ticks) gives way to keep both toggle hints within 56 cells.
    assert_eq!(
        d.keys,
        "Enter runs · E edits · S sends session · L records live"
    );
    assert!(d.check.as_ref().is_some_and(|c| c.disabled.is_none()));
    assert_eq!(d.warn, None);
    assert!(d.anchor_top);
    // `S` (the toggle's extra) prepares again with the session.
    api.clear();
    let mut cx = cx_at(Instant::now());
    t.on_dialog_extra_with(d.id, 1, Some(&api), &mut cx);
    assert_eq!(
        api.calls(),
        [Call::ActionsPrepareOpts(
            "http.ffuf.common".into(),
            RunOptions {
                session: true,
                record_live: false,
                ..RunOptions::default()
            }
        )]
    );
    // The confirm comes back ticked, with the command that runs.
    let p = prepared_with(&t, Some(&src), true);
    let on = confirm(&mut t, &api, p, true);
    assert_eq!(
        on.toggles(),
        [
            (1, format!("[x] {} · S", run::USE_SESSION)),
            (2, format!("[ ] {} · L", run::RECORD_LIVE)),
        ]
    );
    // UX §15.31 #2: the host that receives them, in `warn`.
    let at = on
        .message
        .iter()
        .position(|m| m == "Session: #1234 GET /account")
        .unwrap_or_else(|| panic!("{:?}", on.message));
    assert_eq!(
        on.message[at + 1],
        "Cookie, Authorization sent to www.example with every request"
    );
    assert_eq!(on.warn, u16::try_from(at + 1).ok());
    assert_eq!(
        on.keys,
        "Enter runs · E edits · S sends session · L records live"
    );
    let command = on.command().unwrap();
    assert!(
        command.contains("-request '«session template #1234»'"),
        "{command}"
    );
    assert!(!command.contains(" -u "), "{command}");
    // UX §15.31 #4: never offered, but shown greyed, and Space is inert.
    let check = on.check.as_ref().unwrap();
    assert_eq!(check.disabled.as_deref(), Some(run::NOT_WITH_SESSION));
    let mut pressed = on.clone();
    let _ = pressed.handle(&crate::dialog::check_toggle());
    assert!(!pressed.checked(), "a greyed box never ticks");
    // `S` again turns it off.
    api.clear();
    let mut cx = cx_at(Instant::now());
    t.on_dialog_extra_with(on.id, 1, Some(&api), &mut cx);
    assert_eq!(
        api.calls(),
        [Call::ActionsPrepare("http.ffuf.common".into())]
    );
}

#[test]
fn a_template_asks_even_when_the_action_is_trusted() {
    let p = {
        let api = Fake::default();
        let t = fixture_on(&api, "443/tcp");
        let (h, s) = selected(&t);
        let (tools, lists) = (tools(), lists());
        let mut trusted = TrustedActions::new();
        let plain = prepared_with(&t, None, false);
        trusted.trust("http.ffuf.common", plain.trust_key(), plain.class());
        let src = source();
        let env = PrepareEnv {
            session: Some(&src),
            policy: &AlwaysAllow,
            tools: &tools,
            wordlists: &lists,
            wordlist_problems: &BTreeMap::new(),
            trusted: &trusted,
            creds: CredEnv::NONE,
        };
        registry()
            .prepare_with("http.ffuf.common", &h, &s, &env, &RunOptions::default())
            .unwrap()
    };
    assert!(!p.needs_command_confirmation(), "trusted");
    assert!(matches!(
        run::RunConfirm::start(p, crate::tools::ToolId::Target),
        run::RunStart::Ask { .. }
    ));
}

#[test]
fn snapshots_session_confirm_and_mouse() {
    let mut tops = Vec::new();
    for on in [false, true] {
        let api = Fake::default();
        let mut t = running(&api);
        let p = prepared_with(&t, Some(&source()), on);
        let d = confirm(&mut t, &api, p, false);
        let mut app = super::app_with(t, 80, 24);
        app.settle();
        app.request(AppRequest::Confirm(Box::new(d)));
        let screen = app.screen();
        assert!(screen.contains("Send my session"), "{screen}");
        assert!(screen.contains("request · S"), "wrapped, whole: {screen}");
        assert!(screen.contains("[ Run ]"), "fits 80×24: {screen}");
        assert!(
            screen.contains("not offered with a session") == on,
            "{screen}"
        );
        tops.push(screen.lines().position(|l| l.contains("┏ Run ffuf")));
        if on {
            assert_screen!(app, "l11_session_on");
        } else {
            assert_screen!(app, "l11_session_off");
        }
        // The row is a mouse target firing `s`.
        let (x, y) = {
            let lines: Vec<&str> = screen.lines().collect();
            let y = lines
                .iter()
                .position(|l| l.contains("Send my session"))
                .unwrap();
            let x = lines[y].find('[').unwrap();
            (
                u16::try_from(lines[y][..x].chars().count()).unwrap(),
                u16::try_from(y).unwrap(),
            )
        };
        let hit = app.hits().hit(x + 1, y).cloned();
        assert!(
            matches!(&hit, Some(crate::hit::HitTarget::ReleaseButton(a))
                if **a == crate::dialog::extra_key('s')),
            "{hit:?}"
        );
        app.click(x + 1, y);
        assert!(
            !app.screen().contains("Send my session"),
            "the click answered the dialog: {}",
            app.screen()
        );
    }
    // UX §15.31 #4: the top row stays put when the session is toggled.
    assert!(tops[0].is_some());
    assert_eq!(tops[0], tops[1]);
}

/// L11b UX §15.33: the live toggle, ticked, shows `[x]`, adds the honest
/// body line, puts `«live recorder»` in the command, and the row is a
/// mouse target firing `l`.
#[test]
fn the_live_option_ticks_shows_what_it_does_and_l_is_a_mouse_target() {
    let api = Fake::default();
    let mut t = running(&api);
    // No session template: the only toggle is live. Off first.
    let off = prepared_opts(&t, None, false, false);
    let d = confirm(&mut t, &api, off, false);
    assert_eq!(d.toggles(), [(1, format!("[ ] {} · L", run::RECORD_LIVE))],);
    assert!(live_note(&d).is_none());
    // `L` (extra 1) prepares again with live recording on.
    api.clear();
    let mut cx = cx_at(Instant::now());
    t.on_dialog_extra_with(d.id, 1, Some(&api), &mut cx);
    assert_eq!(
        api.calls(),
        [Call::ActionsPrepareOpts(
            "http.ffuf.common".into(),
            RunOptions {
                record_live: true,
                ..RunOptions::default()
            }
        )]
    );
    // The confirm comes back ticked.
    let on = prepared_opts(&t, None, false, true);
    let d = confirm(&mut t, &api, on, true);
    assert_eq!(
        d.toggles(),
        [(1, format!("[x] {} · L", run::RECORD_LIVE))],
        "the ticked row"
    );
    // The honest note: live out, only this origin + in-scope kept.
    let live = live_note(&d).unwrap_or_else(|| panic!("{:?}", d.code));
    assert!(live.contains("www.example:443"), "{live}");
    assert!(live.contains("recorded as ffuf sends them"), "{live}");
    assert!(
        live.contains("off-origin/out-of-scope dropped, never forwarded"),
        "{live}"
    );
    assert!(
        !live.contains("safe") && !live.contains("nothing leaves"),
        "{live}"
    );
    // The command names the recorder, never a URL or the raw marker.
    let command = d.command().unwrap();
    assert!(
        command.contains("-replay-proxy '«live recorder»'"),
        "{command}"
    );
    assert!(
        !command.contains("127.0.0.1") && !command.contains("{recorder}"),
        "{command}"
    );
    // The keys line hints L.
    assert!(d.keys.contains("L records live"), "{}", d.keys);

    // The row is a mouse target firing `l`.
    let mut app = super::app_with(t, 80, 24);
    app.settle();
    app.request(AppRequest::Confirm(Box::new(d)));
    let screen = app.screen();
    let (x, y) = {
        let lines: Vec<&str> = screen.lines().collect();
        let y = lines
            .iter()
            .position(|l| l.contains("Record hits live"))
            .unwrap();
        let x = lines[y].find('[').unwrap();
        (
            u16::try_from(lines[y][..x].chars().count()).unwrap(),
            u16::try_from(y).unwrap(),
        )
    };
    let hit = app.hits().hit(x + 1, y).cloned();
    assert!(
        matches!(&hit, Some(crate::hit::HitTarget::ReleaseButton(a))
            if **a == crate::dialog::extra_key('l')),
        "{hit:?}"
    );
    app.click(x + 1, y);
    assert!(
        !app.screen().contains("Record hits live"),
        "the click answered the dialog: {}",
        app.screen()
    );
}

/// L11b UX §15.33: snapshots of the ticked state, session + live combined,
/// with the `«live recorder»` marker in the command and the two toggles
/// visually separated, at 80×24 and 200×60.
#[test]
fn snapshots_session_and_live_ticked() {
    for (w, h) in [(80, 24), (200, 60)] {
        let api = Fake::default();
        let mut t = running(&api);
        let p = prepared_opts(&t, Some(&source()), true, true);
        let d = confirm(&mut t, &api, p, false);
        // The honest note exists; it is droppable on a small terminal.
        assert!(live_note(&d).is_some());
        // The command names the recorder (it may wrap on screen).
        assert!(
            d.command()
                .unwrap()
                .contains("-replay-proxy '«live recorder»'"),
            "{:?}",
            d.command()
        );
        let mut app = super::app_with(t, w, h);
        app.settle();
        app.request(AppRequest::Confirm(Box::new(d)));
        let screen = app.screen();
        // Both toggles, visually separated (§15.33 #4).
        assert!(screen.contains("Send my session"), "{screen}");
        assert!(screen.contains("Record hits live"), "{screen}");
        assert!(screen.contains("[ Run ]"), "fits {w}×{h}: {screen}");
        // Roomy terminals show the honest note too (§15.33 #1).
        if h >= 40 {
            assert!(
                screen.contains("off-origin/out-of-scope dropped, never forwarded"),
                "{screen}"
            );
        }
        assert_screen!(app, "l11b_session_live");
    }
}
