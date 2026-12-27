//! Playtest H2: the "Scan with nmap…" confirm's `Edit command…` opens the
//! typed dialog with the nmap fields; what it previews is what the confirm
//! then shows and the job runs. Playtest F3: `Run again from here…` opens
//! the service action's typed dialog with the folder as `Start in`.

use std::path::PathBuf;

use hexe_core::actions::RunOptions;
use hexe_core::tools::AlwaysAllow;

use super::l5::{ffuf, rows_with_root};
use super::l9::{answer, dialogs, lab_scope, services, NMAP};
use super::s3::*;
use super::*;
use crate::testkit::assert_screen;
use crate::tools::target::edit_command::{EditCommand, Focus};
use crate::tools::target::scan::Nmap;

fn editor(t: &Target) -> &EditCommand {
    match t.modal.as_ref() {
        Some(Modal::Edit(e)) => e,
        other => panic!("no typed dialog: {other:?}"),
    }
}

fn words(t: &Target) -> String {
    editor(t)
        .preview
        .as_ref()
        .map(|(p, _)| p.words.join(" "))
        .expect("a preview")
}

fn field(t: &Target, id: &str) -> u16 {
    let k = editor(t)
        .options()
        .options
        .iter()
        .position(|o| o.id == id)
        .expect("the field");
    u16::try_from(k).unwrap()
}

/// `Once`: Raw arguments focused by a click, then Enter.
fn once(t: &mut Target, api: &Fake) -> Vec<AppRequest> {
    let n = u16::try_from(editor(t).option_count()).unwrap();
    act(t, api, Action::Target(TargetCmd::EditClick(n)));
    act(t, api, Action::Confirm)
}

fn lab(api: &Fake) -> Target {
    let mut t = services(api, lab_scope());
    t.scans.nmap = Nmap::Present(PathBuf::from(NMAP));
    t
}

// ---- H2 ---------------------------------------------------------------------------

#[test]
fn h2_the_scan_confirm_edits_with_the_nmap_fields() {
    let api = Fake::default();
    let mut t = lab(&api);
    act(&mut t, &api, Action::Target(TargetCmd::ServicesScan));
    let reqs = act(&mut t, &api, Action::Confirm);
    let d = dialogs(&reqs)[0].clone();
    assert_eq!(
        d.message[0],
        "/usr/bin/nmap -sV -T4 --top-ports 1000 --stats-every 2s -oX '{output_file}' 192.0.2.0/24 app.test"
    );
    assert_eq!(
        d.extras.first().map(|x| x.label.as_str()),
        Some("Edit command…")
    );
    let mut cx = cx_at(Instant::now());
    t.on_dialog_extra_with(d.id, 0, Some(&api), &mut cx);
    assert!(editor(&t).form_run().is_some(), "the nmap fields");
    assert_eq!(words(&t), d.message[0]);
    // The profile reads back into the fields.
    let e = editor(&t);
    assert_eq!(e.shown_value(usize::from(field(&t, "ports"))), "Top 1000");
    assert_eq!(e.shown_value(usize::from(field(&t, "versions"))), "x");
    // A click on OS detection, then Once: the confirm shows the preview.
    let os = field(&t, "os");
    act(&mut t, &api, Action::Target(TargetCmd::EditClick(os)));
    let want = words(&t);
    assert_eq!(
        want,
        "/usr/bin/nmap -sV -O -T4 --top-ports 1000 --stats-every 2s -oX '{output_file}' 192.0.2.0/24 app.test"
    );
    let reqs = once(&mut t, &api);
    assert!(t.modal.is_none());
    let d2 = dialogs(&reqs)[0].clone();
    assert_eq!(d2.message[0], want);
    // -O needs root: the confirm says so, as the UDP profile's does.
    if !hexe_core::actions::running_as_root() {
        assert!(
            d2.message.iter().any(|l| l.contains("needs root")),
            "{:?}",
            d2.message
        );
    }
    api.clear();
    answer(&mut t, &api, &d2, true);
    assert!(
        api.calls()
            .iter()
            .any(|c| matches!(c, Call::ScanSubmit(_, cmd, _) if *cmd == want)),
        "{:?}",
        api.calls()
    );
}

#[test]
fn h2_esc_goes_back_to_the_confirm_unchanged() {
    let api = Fake::default();
    let mut t = lab(&api);
    act(&mut t, &api, Action::Target(TargetCmd::ServicesScan));
    let reqs = act(&mut t, &api, Action::Confirm);
    let d = dialogs(&reqs)[0].clone();
    let mut cx = cx_at(Instant::now());
    t.on_dialog_extra_with(d.id, 0, Some(&api), &mut cx);
    let reqs = act(&mut t, &api, Action::Cancel);
    assert!(t.modal.is_none());
    let back = dialogs(&reqs)[0];
    assert_eq!(back.message[0], d.message[0]);
    assert!(api
        .calls()
        .iter()
        .all(|c| !matches!(c, Call::ScanSubmit(..))));
}

#[test]
fn h2_snapshots_the_scan_edit_dialog() {
    for (w, h) in [(80, 24), (160, 45)] {
        let api = Fake::default();
        let t = lab(&api);
        let mut app = app_with(t, w, h);
        app.settle();
        app.keys("n");
        app.keys("enter");
        assert!(app.screen().contains("Edit command"), "{}", app.screen());
        app.keys("e");
        let screen = app.screen();
        assert!(screen.contains("Edit command · nmap"), "{screen}");
        assert!(screen.contains("Ports"), "{screen}");
        assert_screen!(app, "target_h2_edit_nmap");
    }
}

// ---- F3 ---------------------------------------------------------------------------

fn from(path: &str) -> RunOptions {
    RunOptions {
        path: Some(path.to_owned()),
        ..RunOptions::default()
    }
}

fn prepare_opts(api: &Fake) -> Option<RunOptions> {
    api.calls().iter().rev().find_map(|c| match c {
        Call::ActionsPrepareOpts(_, o) | Call::ActionsPrepareSaved(_, o, _) => Some(o.clone()),
        _ => None,
    })
}

fn deliver(t: &mut Target, api: &Fake, p: hexe_core::actions::PreparedAction) -> Vec<AppRequest> {
    let request = last_id(api, |c| {
        matches!(
            c,
            Call::ActionsPrepareOpts(..) | Call::ActionsPrepareSaved(..) | Call::ActionsPrepare(_)
        )
    });
    notice(
        t,
        api,
        EngineNotice::Actions {
            request,
            result: Ok(ActionsReply::Prepared {
                result: Box::new(Ok(p)),
                edit_refused: None,
            }),
        },
    )
}

/// `Run again from here…` from `/admin/` on the fixture's 443 service:
/// the rows, the prepare and the typed dialog.
fn run_from_admin(api: &Fake) -> Target {
    let mut t = fixture_on(api, "443/tcp");
    let (h, s) = selected(&t);
    let mut cx = cx_at(Instant::now());
    t.run_from_here(
        crate::tools::RunFrom {
            action_id: "http.ffuf.common".into(),
            host: h.id,
            service: s.id,
            path: "/admin/".into(),
        },
        Some(api),
        &mut cx,
    );
    rows_with_root(&mut t, api);
    assert_eq!(
        prepare_opts(api),
        Some(from("/admin/")),
        "{:?}",
        api.calls()
    );
    let p = ffuf(&t, &AlwaysAllow, &from("/admin/"));
    let reqs = deliver(&mut t, api, p);
    assert!(
        dialogs(&reqs).is_empty(),
        "the dialog comes first: {reqs:?}"
    );
    t
}

#[test]
fn f3_run_from_here_opens_the_typed_dialog_on_the_folder() {
    let api = Fake::default();
    let mut t = run_from_admin(&api);
    let e = editor(&t);
    assert_eq!(e.path_value().as_deref(), Some("/admin/"));
    assert_eq!(e.focus, Focus::Path);
    assert!(words(&t).contains("/admin/FUZZ "), "{}", words(&t));
    // Typing changes the folder in the preview; a bad one is refused.
    for c in "api/".chars() {
        act(&mut t, &api, key(c));
    }
    assert!(words(&t).contains("/admin/api/FUZZ "), "{}", words(&t));
    act(&mut t, &api, key(' '));
    let e = editor(&t);
    assert_eq!(e.problems.first().map(|p| p.at), Some(Some(Focus::Path)));
    assert!(
        e.problems[0].message.starts_with("Start in: "),
        "{}",
        e.problems[0].message
    );
    act(
        &mut t,
        &api,
        Action::Key(crate::keymap::KeyChord::new(Mods::NONE, Key::Backspace)),
    );
    assert!(editor(&t).problems.is_empty());
    let want = words(&t);
    // Once: prepared again from the folder typed, then the confirm.
    let reqs = once(&mut t, &api);
    assert!(t.modal.is_none(), "{reqs:?}");
    assert_eq!(
        prepare_opts(&api).and_then(|o| o.path),
        Some("/admin/api/".to_owned())
    );
    let p = ffuf(&t, &AlwaysAllow, &from("/admin/api/"));
    let reqs = deliver(&mut t, &api, p);
    let d = dialogs(&reqs)[0];
    assert_eq!(d.command(), Some(want.as_str()));
}

#[test]
fn f3_esc_shows_the_confirm_of_the_run_as_prepared() {
    let api = Fake::default();
    let mut t = run_from_admin(&api);
    let reqs = act(&mut t, &api, Action::Cancel);
    assert!(t.modal.is_none());
    let d = dialogs(&reqs)[0];
    assert!(
        d.command().unwrap().contains("/admin/FUZZ "),
        "{:?}",
        d.command()
    );
    // A run from a folder never offers "don't ask again".
    assert!(d.check.is_none(), "{:?}", d.check);
}

#[test]
fn f3_a_service_no_longer_in_the_map_says_so() {
    let api = Fake::default();
    let mut t = fixture_on(&api, "443/tcp");
    let mut cx = cx_at(Instant::now());
    t.run_from_here(
        crate::tools::RunFrom {
            action_id: "http.ffuf.common".into(),
            host: hexe_core::assets::HostId(999),
            service: hexe_core::assets::ServiceId(999),
            path: "/".into(),
        },
        Some(&api),
        &mut cx,
    );
    let reqs = cx.take_requests();
    assert!(
        reqs.iter().any(
            |r| matches!(r, AppRequest::Toast(t, _) if t.starts_with("That service is not in the Map"))
        ),
        "{reqs:?}"
    );
    assert!(t.modal.is_none());
}

#[test]
fn f3_snapshots_the_start_in_row() {
    for (w, h) in [(80, 24), (160, 45)] {
        let api = Fake::default();
        let t = run_from_admin(&api);
        let mut app = app_with(t, w, h);
        app.settle();
        let screen = app.screen();
        assert!(screen.contains("Start in"), "{screen}");
        assert!(screen.contains("/admin/"), "{screen}");
        assert_screen!(app, "target_f3_start_in");
        // A click on the row focuses it (it is focused already: Tab away
        // first, then click back).
        app.keys("tab");
        let (x, y) = app.find_text("Start in");
        app.click(x + 12, y);
        let screen = app.screen();
        assert!(screen.contains("the folder to start from"), "{screen}");
    }
}
