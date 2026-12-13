//! UX §16.1 fix-nows 1–6 for Target › Credentials and `Run ▸` with a
//! credential, plus the QA S6 round's form fixes.

use super::super::s3;
use super::*;

fn no_bus() -> CredStatus {
    CredStatus::Unavailable(hexe_core::creds::NO_SESSION_BUS_HELP.into())
}

/// Whether the screen cell at `(x, y)` is a button for `cmd`.
fn button_at(app: &App, x: u16, y: u16, cmd: TargetCmd) -> bool {
    matches!(
        app.hits().hit(x, y),
        Some(crate::hit::HitTarget::Button(a)) if **a == Action::Target(cmd)
    )
}

/// Fix-now 1: unavailable → `+ Add` greyed with no `a add` hint, `Check
/// again` (`r`, button, menu) re-lists, and a Ready reply makes Add live
/// again. QA-2403 (third playtest): the greyed `+ Add` still takes the
/// click and says why and what is needed — never a dead button.
#[test]
fn an_unavailable_keychain_offers_check_again_and_no_add() {
    let api = Fake::default();
    let t = listed(&api, Vec::new(), no_bus());
    let mut app = app_with(t, 80, 24);
    let screen = app.screen();
    let (x, y) = app.find_text("+ Add");
    assert!(
        button_at(&app, x, y, TargetCmd::CredAdd),
        "the greyed Add still has a hit region"
    );
    assert_eq!(
        app.buffer()[(x, y)].fg,
        app.state.theme.text_disabled,
        "and reads as unavailable"
    );
    app.click(x, y);
    let toast = app.toast();
    assert!(toast.contains("Can't add a credential"), "{toast}");
    assert!(toast.contains("no D-Bus session bus"), "{toast}");
    assert!(toast.contains("gnome-keyring"), "{toast}");
    assert!(toast.contains("checks again"), "{toast}");
    assert!(!toast.contains('{'), "placeholder resolved: {toast}");
    assert!(app.screen().contains(creds::ADD_OFF), "{}", app.screen());
    let (bx, by) = app.find_text("Check again");
    assert!(button_at(&app, bx, by, TargetCmd::CredRecheck), "{screen}");
    assert!(!screen.contains("a add"), "{screen}");
    assert!(screen.contains("r check again"), "{screen}");
    // The teaching empty state, live key included.
    for line in &creds::NO_BUS_LINES[..4] {
        assert!(screen.contains(line), "{line}: {screen}");
    }
    assert!(screen.contains("r checks again"), "{screen}");
    assert!(!screen.contains("a adds one"), "{screen}");
    // `r` by keyboard reaches the command (no engine here: it says so).
    app.keys("r");
    assert!(app.toast().contains("engine"), "{}", app.toast());

    // `r` asks the engine again; a Ready reply brings Add back.
    let api = Fake::default();
    let mut t = listed(&api, Vec::new(), no_bus());
    api.clear();
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::CredRecheck));
    assert_eq!(api.calls(), [Call::CredsList]);
    assert_eq!(toasts(&reqs), ["Checking the keychain…"]);
    let req = api.next.get();
    notice(
        &mut t,
        &api,
        EngineNotice::Creds {
            request: req,
            result: Ok(reply(Vec::new(), ready(), CredsDone::Listed)),
        },
    );
    assert!(!t.creds.unavailable());
    let app = app_with(t, 80, 24);
    let (x, y) = app.find_text("+ Add");
    assert!(
        button_at(&app, x, y, TargetCmd::CredAdd),
        "Add is live again"
    );
    assert!(!app.screen().contains("Check again"), "{}", app.screen());

    // With rows: Test unlock is refused (no keychain call), the menu
    // offers Check again and a greyed Add.
    let api = Fake::default();
    let mut t = listed(&api, refs(), no_bus());
    api.clear();
    cmd(&mut t, &api, TargetCmd::CredTest);
    assert!(api.calls().is_empty());
    let m = t.creds_menu();
    let items: Vec<&crate::menu::Item> = m
        .entries()
        .iter()
        .filter_map(|e| match e {
            Entry::Item(i) => Some(i),
            _ => None,
        })
        .collect();
    assert_eq!(items[0].label, "Check again");
    assert!(items[1].disabled.is_some(), "Add greyed");
}

/// Fix-nows 2 and 3: short status lines; the ready tail only when it fits
/// whole; the locked copy; every teaching line ≤ 56 cells.
#[test]
fn status_lines_fit_and_teaching_lines_stay_narrow() {
    let (s, danger) = creds::status_line(Some(&no_bus()), 76);
    assert_eq!(s, "! Keychain unavailable · no D-Bus session bus");
    assert!(danger);
    for why in [
        crate::engine::creds::NOT_ANSWERING,
        crate::engine::creds::LOCKED,
        "The keychain did not answer · unlock it and try again",
    ] {
        let st = CredStatus::Unavailable(why.into());
        assert_eq!(
            creds::status_line(Some(&st), 76).0,
            "! Keychain locked or not answering"
        );
        assert_eq!(creds::unavailable_lines(Some(&st)), creds::LOCKED_LINES);
    }
    let ss = CredStatus::Ready("Secret Service");
    assert_eq!(
        creds::status_line(Some(&ss), 56).0,
        "Keychain: Secret Service · the project stores no secrets"
    );
    let wcm = CredStatus::Ready("Windows Credential Manager");
    assert_eq!(
        creds::status_line(Some(&wcm), 56).0,
        "Keychain: Windows Credential Manager",
        "the tail drops whole, never cut"
    );
    assert!(creds::unavailable_lines(Some(&ss)).is_empty());
    for line in creds::NO_BUS_LINES
        .iter()
        .chain(creds::LOCKED_LINES)
        .chain(creds::OTHER_LINES)
    {
        let shown = line.replace("{target.creds.recheck}", "r");
        assert!(crate::ui::width(&shown) <= 56, "{shown}");
    }
    // Locked, at 60×16: line 1 and the body.
    let api = Fake::default();
    let app = app_with(
        listed(
            &api,
            Vec::new(),
            CredStatus::Unavailable(crate::engine::creds::NOT_ANSWERING.into()),
        ),
        60,
        16,
    );
    let screen = app.screen();
    assert!(
        screen.contains("! Keychain locked or not answering"),
        "{screen}"
    );
    assert!(screen.contains(creds::LOCKED_LINES[0]), "{screen}");
}

/// Fix-now 4: one credential line ending `· passed on the command line`,
/// one `! ` warning paragraph in the `warn` token right above the
/// command, and `in its arguments` gone.
#[test]
fn the_argv_warning_is_one_warn_line() {
    let d = argv_confirm();
    let text = d.message.join("\n");
    assert!(
        text.contains("Credential: lab admin (CORP\\admin) · passed on the command line"),
        "{text}"
    );
    assert_eq!(text.matches("on the command line").count(), 1, "{text}");
    assert!(!text.contains("in its arguments"), "{text}");
    let w = usize::from(d.warn.unwrap_or(u16::MAX));
    assert_eq!(
        d.message.get(w).map(String::as_str),
        Some(run::argv_warning("lab admin").as_str())
    );
    assert!(d.message[w].starts_with("! "));
    assert!(d.message[w].ends_with("· the log shows «cred:lab admin»"));
    assert_eq!(
        d.message.get(w + 1).map(String::as_str),
        Some("This exact command runs:")
    );
    // Drawn in the warn token.
    let (t, _) = cred_rows();
    let mut app = app_with(t, 80, 24);
    app.settle();
    app.request(AppRequest::Confirm(Box::new(d)));
    let styled = app.styled();
    let mut lines = styled.lines();
    let mut warned = false;
    while let Some(l) = lines.next() {
        if l.contains("! Other local users") {
            let runs = lines.next().unwrap_or_default();
            assert!(runs.contains("warn"), "{l}\n{runs}");
            warned = true;
        }
    }
    assert!(warned, "{styled}");
}

/// The argv-login confirm dialog with `lab admin`.
fn argv_confirm() -> crate::dialog::Dialog {
    use hexe_core::actions::{CredEnv, PrepareEnv, TrustedActions};
    use hexe_core::tools::AlwaysAllow;
    let reg = ActionRegistry::load(
        Some(
            r#"
            [[actions]]
            id = "u.argv"
            label = "argv login"
            tool = "nxc"
            class = "active"
            match = { any = true }
            args = ["smb", "{ip}", "-u", "{creds.user}", "-p", "{creds.password}"]
            secret_in_argv = true
            "#,
        ),
        &std::collections::BTreeMap::new(),
    )
    .unwrap();
    let tools = std::collections::BTreeMap::from([(
        "nxc".to_owned(),
        Availability::Present {
            path: "/opt/bin/nxc".into(),
            version: None,
        },
    )]);
    let wordlists = std::collections::BTreeMap::new();
    let trusted = TrustedActions::new();
    let refs = refs();
    let env = PrepareEnv {
        session: None,
        policy: &AlwaysAllow,
        tools: &tools,
        wordlists: &wordlists,
        wordlist_problems: &std::collections::BTreeMap::new(),
        trusted: &trusted,
        creds: CredEnv {
            unavailable: None,
            refs: &refs,
            picked: Some(refs[0].id),
        },
    };
    let (hosts, svcs) = fixture::data();
    let svc = svcs.iter().find(|s| s.port == 443).unwrap();
    let host = hosts.iter().find(|h| h.id == svc.host_id).unwrap();
    let p = reg.prepare("u.argv", host, svc, &env).unwrap();
    let run::RunStart::Ask { dialog, .. } = run::RunConfirm::start(p, ToolId::Target) else {
        panic!("a first run asks");
    };
    *dialog
}

/// An nxc row whose credentials are: hinted and usable, plain and usable,
/// hinted and unusable (with a long label, cut first).
fn cred_entry(blocked: Option<hexe_core::actions::BlockReason>) -> ActionEntry {
    let mut e = nxc_entry();
    e.blocked_reason = blocked;
    e.credentials = vec![
        CredChoice {
            id: CredentialId::from_bytes([1; 16]),
            label: "lab admin".into(),
            who: "CORP\\admin".into(),
            kind: CredKind::Password,
            for_host: true,
            blocked_reason: None,
        },
        CredChoice {
            id: CredentialId::from_bytes([4; 16]),
            label: "spare".into(),
            who: "backup".into(),
            kind: CredKind::Password,
            for_host: false,
            blocked_reason: None,
        },
        CredChoice {
            id: CredentialId::from_bytes([2; 16]),
            label: "a rather long credential label here".into(),
            who: "EXAMPLE-DOMAIN\\svc-account-x".into(),
            kind: CredKind::Token,
            for_host: true,
            blocked_reason: Some(hexe_core::actions::BlockReason::CredentialUnusable {
                label: "a rather long credential label here".into(),
                why: "it has no user name",
            }),
        },
    ];
    e
}

/// Target › Services on 443/tcp with `entries` as its Run rows.
fn rows_with(entries: Vec<ActionEntry>) -> (Target, Fake) {
    let api = Fake::default();
    let mut t = s3::fixture_on(&api, "443/tcp");
    let (h, s) = s3::selected(&t);
    let request = s3::last_id(&api, |c| matches!(c, Call::ActionsFor(_)));
    notice(
        &mut t,
        &api,
        EngineNotice::Actions {
            request,
            result: Ok(ActionsReply::Entries {
                host: h.id,
                service: s.id,
                entries,
                run: Box::default(),
            }),
        },
    );
    (t, api)
}

fn cred_rows() -> (Target, Fake) {
    rows_with(vec![cred_entry(None)])
}

/// Fix-now 6: the credential submenu at 80×24 and 60×16 (the reason wins
/// over the `for this host` tag, the label gives way first), the
/// no-credentials info dialog and the argv confirm.
#[test]
fn snapshots_run_creds() {
    // ST0.b: classic-only, delete with the classic shell (Services view; the lens draws Map › surface, map.md §1)
    for (w, h) in [(80, 24), (60, 16)] {
        let (t, _) = cred_rows();
        let mut app = classic_app_with(t, w, h);
        app.settle();
        app.keys("alt+m");
        app.keys("enter");
        app.keys("enter");
        let screen = app.screen();
        assert!(screen.contains("lab admin · CORP\\admin"), "{screen}");
        assert!(screen.contains("credential unusable"), "{screen}");
        assert!(screen.contains(run::FOR_HOST_TAG), "{screen}");
        assert_screen!(app, "run_creds_submenu");
    }
    let (t, _) = rows_with(vec![cred_entry(Some(
        hexe_core::actions::BlockReason::NoCredentials,
    ))]);
    let (h, _) = s3::selected(&t);
    let (d, _) = run::blocked_dialog(
        "nxc: smb login",
        "nxc",
        &hexe_core::actions::BlockReason::NoCredentials,
        &h,
        None,
    );
    let mut app = classic_app_with(t, 80, 24);
    app.settle();
    app.request(AppRequest::Confirm(Box::new(d)));
    assert!(
        app.screen().contains(run::ADD_CREDENTIAL),
        "{}",
        app.screen()
    );
    assert_screen!(app, "run_creds_none_info");

    let (t, _) = cred_rows();
    let mut app = classic_app_with(t, 80, 24);
    app.settle();
    app.request(AppRequest::Confirm(Box::new(argv_confirm())));
    assert_screen!(app, "run_creds_argv_confirm");
}

/// Fix-now 5: each credential info dialog's button leads somewhere.
#[test]
fn credential_info_dialogs_lead_to_the_fix() {
    use hexe_core::actions::BlockReason;
    // needs credentials → Credentials, Add form with Hosts prefilled.
    let (mut t, api) = rows_with(vec![cred_entry(Some(BlockReason::NoCredentials))]);
    let (h, _) = s3::selected(&t);
    let addr = h.addresses[0].to_string();
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::RunEntry(0)));
    let d = dialog(&reqs).clone();
    assert_eq!(d.confirm, run::ADD_CREDENTIAL);
    assert_eq!(d.selected, crate::dialog::Button::Confirm, "the default");
    answer(&mut t, &api, d.id, true);
    assert_eq!(t.view, View::Credentials);
    let Some(Modal::Cred(f)) = &t.modal else {
        panic!("no Add form");
    };
    assert!(f.editing.is_none());
    assert_eq!(
        f.input(creds::CredField::Hosts).map(|i| i.text()),
        Some(addr.as_str())
    );
    // Saving it says the run can use it now.
    let list_req = s3::last_id(&api, |c| matches!(c, Call::CredsList));
    notice(
        &mut t,
        &api,
        EngineNotice::Creds {
            request: list_req,
            result: Ok(reply(Vec::new(), ready(), CredsDone::Listed)),
        },
    );
    type_in(&mut t, &api, "lab admin");
    act(&mut t, &api, Action::Target(TargetCmd::FormField(6)));
    type_in(&mut t, &api, CANARY);
    act(&mut t, &api, Action::Confirm);
    let req = api.next.get();
    let added = cred(1, "lab admin", "", "", &[&addr]);
    let reqs = notice(
        &mut t,
        &api,
        EngineNotice::Creds {
            request: req,
            result: Ok(reply(vec![added.clone()], ready(), CredsDone::Added(added))),
        },
    );
    assert_eq!(
        toasts(&reqs),
        [format!("Added lab admin · Run ▸ on {addr} can use it")]
    );
    assert!(!format!("{reqs:?}").contains(CANARY));

    // Esc closes and does nothing.
    let (mut t, api) = rows_with(vec![cred_entry(Some(BlockReason::NoCredentials))]);
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::RunEntry(0)));
    answer(&mut t, &api, dialog(&reqs).id, false);
    assert_eq!(t.view, View::Services);
    assert!(t.modal.is_none());

    // no keychain → Open Credentials.
    let (mut t, api) = rows_with(vec![cred_entry(Some(BlockReason::CredentialsUnavailable(
        hexe_core::creds::NO_SESSION_BUS_HELP.into(),
    )))]);
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::RunEntry(0)));
    let d = dialog(&reqs).clone();
    assert_eq!(d.confirm, run::OPEN_CREDENTIALS);
    assert!(
        d.message[0].contains("dbus-run-session -- hexe"),
        "{:?}",
        d.message
    );
    answer(&mut t, &api, d.id, true);
    assert_eq!(t.view, View::Credentials);
    assert!(t.modal.is_none());

    // credential unusable → Edit credential… on the missing field.
    let (mut t, api) = cred_rows();
    act(&mut t, &api, Action::Target(TargetCmd::ShowCredentials));
    let list_req = s3::last_id(&api, |c| matches!(c, Call::CredsList));
    let mut long = cred(2, "a rather long credential label here", "", "", &[]);
    long.kind = CredKind::Token;
    notice(
        &mut t,
        &api,
        EngineNotice::Creds {
            request: list_req,
            result: Ok(reply(
                vec![refs()[0].clone(), long],
                ready(),
                CredsDone::Listed,
            )),
        },
    );
    // The reply forgot the Run rows (they list credentials): ask again.
    t.view = View::Services;
    let (h, s) = s3::selected(&t);
    t.run.want(&h, &s, Some(&api));
    let request = s3::last_id(&api, |c| matches!(c, Call::ActionsFor(_)));
    notice(
        &mut t,
        &api,
        EngineNotice::Actions {
            request,
            result: Ok(ActionsReply::Entries {
                host: h.id,
                service: s.id,
                entries: vec![cred_entry(None)],
                run: Box::default(),
            }),
        },
    );
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::RunEntryWith(0, 2)));
    let d = dialog(&reqs).clone();
    assert_eq!(d.confirm, run::EDIT_CREDENTIAL);
    answer(&mut t, &api, d.id, true);
    assert_eq!(t.view, View::Credentials);
    let Some(Modal::Cred(f)) = &t.modal else {
        panic!("no Edit form");
    };
    assert_eq!(f.editing, Some(CredentialId::from_bytes([2; 16])));
    assert_eq!(f.focus, creds::CredField::User, "the missing field");
}

/// QA S6: a paste the secret field would cut is refused, not stored
/// shortened; and a secret input wipes its buffer.
#[test]
fn an_overlong_secret_paste_is_refused() {
    let mut f = creds::CredForm::new();
    f.focus(creds::CredField::Secret);
    let max = crate::tools::recast::input::MAX_INPUT_CHARS;
    f.handle(&Action::Paste("x".repeat(max + 1)));
    assert_eq!(f.secret_shown(), "");
    assert!(f
        .error
        .as_ref()
        .is_some_and(|(field, e)| *field == creds::CredField::Secret && e.contains("not pasted")));
    f.handle(&Action::Paste("y".repeat(max)));
    assert_eq!(f.secret_shown().chars().count(), max);
    let mut input = crate::tools::recast::input::LineInput::secret();
    input.insert("hunter2");
    input.wipe();
    assert_eq!(input.text(), "");
}

/// QA-181: the Delete credential dialog wraps its sentence inside the
/// padding (paragraphs), so all of it is readable at 80×24.
#[test]
fn qa181_delete_dialog_wraps() {
    let api = Fake::default();
    let mut t = listed(&api, refs(), ready());
    let reqs = cmd(&mut t, &api, TargetCmd::CredDelete);
    let d = dialog(&reqs).clone();
    assert!(d.paragraphs, "word-wrapped, not one cut line");
    let mut app = app_with(t, 80, 24);
    app.request(AppRequest::Confirm(Box::new(d)));
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("ask for another one."), "{screen}");
    assert!(!screen.contains("tha…"), "{screen}");
}

/// QA-182 (2): the list's teaching lines behind an open form name the
/// list's key, not `(unbound)` from the form's chain.
#[test]
fn qa182_teaching_lines_name_the_list_key_behind_a_form() {
    let api = Fake::default();
    // With rows the teaching lines sit under the table, below the form.
    let mut t = listed(&api, refs(), no_bus());
    t.modal = Some(Modal::Cred(Box::default()));
    let mut app = app_with(t, 200, 60);
    app.settle();
    let screen = app.screen();
    assert!(!screen.contains("(unbound)"), "{screen}");
    assert!(screen.contains("r checks again"), "{screen}");
}

/// QA-2403 (third playtest): no button in Target › Credentials is a silent
/// no-op. For every state the pane can be in, every `Button` hit region is
/// clicked on a fresh app; each click must change the screen, open
/// something or show a toast (the no-keychain `+ Add` used to do none).
#[test]
fn every_credentials_button_answers_a_click() {
    let no_service = || {
        CredStatus::Unavailable(
            "org.freedesktop.DBus.Error.ServiceUnknown: The name org.freedesktop.secrets was not provided"
                .into(),
        )
    };
    type Case = (&'static str, fn() -> Vec<CredentialRef>, fn() -> CredStatus);
    let cases: Vec<Case> = vec![
        ("ready, empty", Vec::new, ready),
        ("ready, rows", refs, ready),
        ("no bus, empty", Vec::new, no_bus),
        ("no bus, rows", refs, no_bus),
    ];
    let make = |refs: &dyn Fn() -> Vec<CredentialRef>, status: CredStatus| {
        let api = Fake::default();
        let t = listed(&api, refs(), status);
        app_with(t, 100, 30)
    };
    let mut checked = 0;
    for (name, refs, status) in &cases {
        for status in [status(), no_service()]
            .into_iter()
            .take(if name.starts_with("no bus") { 2 } else { 1 })
        {
            let app = make(refs, status.clone());
            let buttons: Vec<(u16, u16, String)> = app
                .hits()
                .regions()
                .iter()
                .filter_map(|(r, t)| match t {
                    // The switcher chip of the view already shown.
                    crate::hit::HitTarget::Button(a)
                        if **a == Action::Target(TargetCmd::ShowCredentials) =>
                    {
                        None
                    }
                    crate::hit::HitTarget::Button(a) => Some((r.x, r.y, format!("{a:?}"))),
                    _ => None,
                })
                .collect();
            assert!(!buttons.is_empty(), "{name}: no buttons");
            for (x, y, what) in buttons {
                let mut app = make(refs, status.clone());
                let before = app.screen();
                let toasts = app.toasts_shown();
                app.click(x, y);
                app.settle();
                let answered = app.toasts_shown() > toasts
                    || app.screen() != before
                    || app.state.overlay.is_some();
                assert!(
                    answered,
                    "{name}: {what} at ({x},{y}) did nothing and said nothing"
                );
                checked += 1;
            }
        }
    }
    assert!(checked >= 20, "{checked} buttons checked");
}
