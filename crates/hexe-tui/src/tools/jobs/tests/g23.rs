//! PT-G2.3: `Edit command…` on the Run a tool confirm opens the typed
//! dialog with the tool's fields; what it previews is what the confirm
//! then shows and the job runs. Playtest F3: `Run again from here…` on a
//! found URL of an ffuf job's Results.

use hexe_core::assets::{HostId, ServiceId};

use super::*;
use crate::engine::jobs::JobsReply;
use crate::tools::target::actions::TargetCmd;

/// The Run a tool confirm of tool chip `tool` on `target`.
fn confirm(port: &FakePort, tool: u8, target: &str) -> (Jobs, Dialog) {
    let mut j = Jobs::default();
    act(&mut j, Action::Jobs(JobsCmd::New), Some(port));
    act(&mut j, Action::Jobs(JobsCmd::FormTool(tool)), Some(port));
    act(&mut j, Action::Jobs(JobsCmd::FormField(1)), Some(port));
    type_in(&mut j, target);
    let reqs = act(&mut j, Action::Confirm, Some(port));
    let d = dialog(&reqs).expect("the command is shown first").clone();
    (j, d)
}

/// `Edit command…` (the confirm's first extra) pressed.
fn edit(j: &mut Jobs, d: &Dialog) {
    assert_eq!(
        d.extras.first().map(|x| x.label.as_str()),
        Some("Edit command…"),
        "{:?}",
        d.extras
    );
    let mut cx = ToolCx::default();
    j.on_dialog_extra(d.id, 0, &mut cx);
    assert!(j.editing.is_some(), "the typed dialog opens");
}

fn preview(j: &Jobs) -> Vec<String> {
    j.editing
        .as_ref()
        .and_then(|e| e.dialog.preview.as_ref())
        .map(|(p, _)| p.words.clone())
        .expect("a preview")
}

fn field(j: &Jobs, id: &str) -> u16 {
    let e = j.editing.as_ref().expect("editing");
    let k = e
        .dialog
        .options()
        .options
        .iter()
        .position(|o| o.id == id)
        .expect("the field");
    u16::try_from(k).unwrap()
}

/// `Once`: Raw arguments focused by a click, then Enter.
fn once(j: &mut Jobs, port: &FakePort) -> Dialog {
    let n = j.editing.as_ref().unwrap().dialog.option_count();
    act(
        j,
        Action::Target(TargetCmd::EditClick(u16::try_from(n).unwrap())),
        Some(port),
    );
    let reqs = act(j, Action::Confirm, Some(port));
    assert!(
        j.editing.is_none(),
        "the dialog closed: {:?}",
        toasts(&reqs)
    );
    dialog(&reqs).expect("the confirm again").clone()
}

/// Confirms `d` and returns the job's argv.
fn run(j: &mut Jobs, port: &FakePort, d: &Dialog) -> Vec<String> {
    let what = j.questions.answer(d.id).expect("asked");
    let mut cx = ToolCx::default();
    j.answered(what, Some(port), &mut cx);
    let sent = port.submitted.borrow();
    let r = sent.last().expect("submitted");
    let mut argv = vec![r.spec.program.display().to_string()];
    argv.extend(r.spec.args.iter().cloned());
    argv
}

#[test]
fn g23_nmap_edit_previews_what_the_confirm_shows_and_runs() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let (mut j, d) = confirm(&port, 0, "10.0.0.5");
    assert_eq!(
        d.message[0],
        "nmap -sV -T4 --top-ports 1000 -v --stats-every 2s -oX '{output_file}' 10.0.0.5"
    );
    edit(&mut j, &d);
    // The dialog starts from the run as shown.
    assert_eq!(preview(&j).join(" "), d.message[0]);
    // A click on `OS detection (-O)` ticks it; the preview follows.
    let os = field(&j, "os");
    act(
        &mut j,
        Action::Target(TargetCmd::EditClick(os)),
        Some(&port),
    );
    let words = preview(&j);
    assert_eq!(
        words.join(" "),
        "nmap -sV -O -T4 --top-ports 1000 -v --stats-every 2s -oX '{output_file}' 10.0.0.5"
    );
    let d2 = once(&mut j, &port);
    assert_eq!(d2.message[0], words.join(" "));
    assert!(
        d2.message.iter().any(|l| l.contains("this run only")),
        "{:?}",
        d2.message
    );
    assert!(
        port.submitted.borrow().is_empty(),
        "nothing runs before Run"
    );
    // The confirm shows the command quoted for a shell; the job gets the
    // words themselves. Read back as a shell reads it, it is what runs.
    let shown = hexe_core::actions::split_words(&d2.message[0]).expect("a command line");
    assert!(shown.contains(&"{output_file}".to_owned()), "{shown:?}");
    assert_eq!(run(&mut j, &port, &d2), shown);
}

#[test]
fn g23_subfinder_and_sslscan_previews_are_the_confirms_commands() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    // subfinder: All sources is ticked, as the form's checkbox said.
    let (mut j, d) = confirm(&port, 2, "example.com");
    assert_eq!(d.message[0], "subfinder -d example.com -all -oJ -silent");
    edit(&mut j, &d);
    assert_eq!(preview(&j).join(" "), d.message[0]);
    let all = field(&j, "all-sources");
    act(
        &mut j,
        Action::Target(TargetCmd::EditClick(all)),
        Some(&port),
    );
    let words = preview(&j);
    assert_eq!(words.join(" "), "subfinder -d example.com -oJ -silent");
    let d2 = once(&mut j, &port);
    assert_eq!(d2.message[0], words.join(" "));
    assert_eq!(run(&mut j, &port, &d2), words);
    // sslscan: the fields go before the target.
    let (mut j, d) = confirm(&port, 3, "a.test:8443");
    edit(&mut j, &d);
    assert_eq!(preview(&j).join(" "), d.message[0]);
    let full = field(&j, "show-certificate");
    act(
        &mut j,
        Action::Target(TargetCmd::EditClick(full)),
        Some(&port),
    );
    let words = preview(&j);
    assert_eq!(
        words.join(" "),
        "sslscan --no-colour --xml=- --show-certificate a.test:8443"
    );
    let d2 = once(&mut j, &port);
    assert_eq!(d2.message[0], words.join(" "));
    assert_eq!(run(&mut j, &port, &d2), words);
}

#[test]
fn g23_esc_goes_back_unchanged_and_refused_raw_arguments_never_run() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let (mut j, d) = confirm(&port, 0, "10.0.0.5");
    edit(&mut j, &d);
    let reqs = act(&mut j, Action::Cancel, Some(&port));
    assert!(j.editing.is_none());
    let back = dialog(&reqs).expect("the confirm again");
    assert_eq!(back.message[0], d.message[0]);
    assert!(!back.message.iter().any(|l| l.contains("this run only")));
    // `-iL` in Raw arguments is refused in place; Enter does not leave.
    edit(&mut j, back);
    let n = j.editing.as_ref().unwrap().dialog.option_count();
    act(
        &mut j,
        Action::Target(TargetCmd::EditClick(u16::try_from(n).unwrap())),
        Some(&port),
    );
    type_in(&mut j, "-iL /etc/hosts");
    assert!(
        !j.editing.as_ref().unwrap().dialog.problems.is_empty(),
        "refused in place"
    );
    let reqs = act(&mut j, Action::Confirm, Some(&port));
    assert!(j.editing.is_some(), "{:?}", toasts(&reqs));
    assert!(dialog(&reqs).is_none());
    assert!(port.submitted.borrow().is_empty());
    // A form run has no Save for project.
    let e = j.editing.as_ref().unwrap();
    assert!(!e.dialog.can_save());
    assert!(!e
        .dialog
        .buttons()
        .contains(&crate::tools::target::edit_command::Button::Save));
}

#[test]
fn g23_snapshots_the_jobs_edit_dialog() {
    for (w, h) in [(80, 24), (160, 45)] {
        let port = FakePort::new(Arc::new(AlwaysAllow));
        let (mut j, d) = confirm(&port, 0, "10.0.0.5");
        edit(&mut j, &d);
        let mut app = App::sized(w, h);
        app.install(Box::new(j));
        app.act(Action::SelectTab(ToolId::Tools.tab()));
        app.settle();
        let screen = app.screen();
        assert!(
            screen.contains("Edit command · nmap · 10.0.0.5"),
            "{screen}"
        );
        assert!(screen.contains("[x] Service versions (-sV)"), "{screen}");
        assert!(!screen.contains("Save for project"), "{screen}");
        assert_screen!(app, "jobs_g23_edit_nmap");
        // The mouse: a click on `OS detection` ticks it.
        let (x, y) = app.find_text("[ ] OS detection");
        app.click(x + 1, y);
        let screen = app.screen();
        assert!(screen.contains("[x] OS detection"), "{screen}");
        assert!(screen.contains("-sV -O -T4"), "{screen}");
        // Esc: the panel again (the confirm is the app's to show).
        app.keys("esc");
        assert!(!app.screen().contains("Edit command ·"), "{}", app.screen());
    }
}

// ---- F3: Run again from here -------------------------------------------------

fn found(u: &str) -> Discovery {
    Discovery::Url {
        url: u.to_owned(),
        status: Some(301),
        length: Some(0),
        words: None,
        lines: None,
        content_type: None,
        redirect: None,
    }
}

/// A finished ffuf job with `parsed` results shown; `service`: a Map
/// service action's job.
fn ffuf_job(service: bool, tool: &str, parsed: Vec<Discovery>) -> (Jobs, FakePort) {
    let mut r = row(7, JobState::Done, tool, "https://app.test/FUZZ");
    r.display_command = format!("{tool} -u https://app.test/FUZZ -w common.txt");
    if service {
        r.action_id = "http.ffuf.common".into();
        r.host_id = Some(HostId(3));
        r.service_id = Some(ServiceId(5));
    }
    r.results = parsed.len();
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs::default();
    notice(&mut j, changed(r.clone()), Some(&port));
    act(&mut j, Action::Jobs(JobsCmd::Results), Some(&port));
    let rec = JobRecord {
        summary: r,
        argv_redacted: vec![tool.into()],
        output: Vec::new(),
        parsed,
        fresh: Vec::new(),
        transcript: Vec::new(),
        spec: None,
    };
    let reply = EngineNotice::Jobs {
        request: u64::try_from(port.calls().len()).unwrap_or(0),
        result: Ok(JobsReply::Record(Box::new(rec))),
    };
    notice(&mut j, reply, Some(&port));
    j.panes.set_focus(OUTPUT);
    (j, port)
}

#[test]
fn f3_a_service_job_runs_again_from_the_urls_folder_through_target() {
    let (mut j, port) = ffuf_job(
        true,
        "ffuf",
        vec![
            found("https://app.test/admin"),
            found("https://app.test/admin/login.php?x=1"),
            Discovery::Note {
                text: "calibrated".into(),
            },
        ],
    );
    let want = crate::tools::RunFrom {
        action_id: "http.ffuf.common".into(),
        host: HostId(3),
        service: ServiceId(5),
        path: "/admin/".into(),
    };
    assert_eq!(
        j.run_from_here_target(),
        Ok(super::edit::FromHere::Service(want.clone()))
    );
    let reqs = act(&mut j, Action::Jobs(JobsCmd::RunFromHere), Some(&port));
    assert!(
        reqs.iter()
            .any(|r| matches!(r, AppRequest::RunFromHere(f) if **f == want)),
        "{reqs:?}"
    );
    // The file's folder is the same; a note has no URL.
    j.result_cursor = 1;
    assert!(matches!(
        j.run_from_here_target(),
        Ok(super::edit::FromHere::Service(f)) if f.path == "/admin/"
    ));
    j.result_cursor = 2;
    assert_eq!(j.run_from_here_target(), Err("not on a found URL"));
    assert!(port.submitted.borrow().is_empty(), "nothing runs");
}

#[test]
fn f3_a_run_a_tool_job_opens_the_form_on_the_folder() {
    let (mut j, port) = ffuf_job(false, "ffuf", vec![found("http://app.test:8080/api/v1")]);
    assert_eq!(
        j.run_from_here_target(),
        Ok(super::edit::FromHere::Form(
            "http://app.test:8080/api/v1/FUZZ".into()
        ))
    );
    let reqs = act(&mut j, Action::Jobs(JobsCmd::RunFromHere), Some(&port));
    assert!(
        reqs.iter().any(|r| matches!(
            r,
            AppRequest::RunToolForm { tool: "ffuf", target } if target == "http://app.test:8080/api/v1/FUZZ"
        )),
        "{reqs:?}"
    );
    // Other tools' jobs and unusable folders say why.
    let (j, _) = ffuf_job(false, "nmap", vec![found("https://app.test/a")]);
    assert_eq!(j.run_from_here_target(), Err("ffuf jobs only"));
    let (j, _) = ffuf_job(false, "ffuf", vec![found("https://app.test/a b")]);
    assert_eq!(
        j.run_from_here_target(),
        Err("no usable folder in this URL")
    );
}

#[test]
fn f3_the_results_menu_offers_it_with_its_reason() {
    let (j, _) = ffuf_job(true, "ffuf", vec![found("https://app.test/admin")]);
    let mut app = App::sized(80, 24);
    app.install(Box::new(j));
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    app.settle();
    let (x, y) = app.find_text("/admin");
    app.right_click(x, y);
    let screen = app.screen();
    assert!(screen.contains("Run again from here…"), "{screen}");
    assert_screen!(app, "jobs_f3_results_menu");
    // The palette lists it too.
    assert!(JobsCmd::all().contains(&JobsCmd::RunFromHere));
    assert_eq!(
        JobsCmd::RunFromHere.meta().0,
        "jobs.run_from_here",
        "no default chord: the user's call"
    );
}
