//! L1/L4: a finished nmap job's import toasts and reloads Services;
//! import refusals are shown in full in a prompt that wraps (QA-184);
//! the Imports list says what was skipped (QA-190); the URLs detail says
//! what the last ffuf run dropped (QA-176).

use hexe_core::assets::{ImportCounts, ImportOutcome};
use hexe_core::jobs::JobId;

use super::*;
use crate::tools::target::services::{fixture, Key};

fn services() -> Target {
    let mut t = Target {
        view: View::Services,
        ..Target::default()
    };
    let (hosts, svcs) = fixture::data();
    t.services.set_data(hosts, svcs);
    t.services.set_imports(fixture::imports());
    t
}

fn job_record(counts: ImportCounts) -> hexe_core::assets::ImportRecord {
    let mut r = fixture::imports().remove(0);
    r.file_name = "job #4 nmap".into();
    r.counts = counts;
    r
}

/// L1: the engine's import of a finished nmap job reloads the tree; a
/// duplicate or a refusal does not. Target never toasts it: the job's
/// end toast (Jobs, L2) carries the import's counts, so it is told once.
#[test]
fn a_job_import_reloads_services_without_a_toast_of_its_own() {
    let api = Fake::default();
    let mut t = services();
    let counts = ImportCounts {
        hosts_new: 2,
        services_new: 9,
        services_seen: 9,
        ..ImportCounts::default()
    };
    let reqs = notice(
        &mut t,
        &api,
        EngineNotice::JobImported {
            id: JobId(4),
            result: Ok(Box::new(ImportOutcome::Imported(job_record(counts)))),
        },
    );
    assert!(toasts(&reqs).is_empty());
    assert_eq!(
        super::tree_calls(&api),
        [Call::AssetsHosts, Call::AssetsServices, Call::AssetsImports],
        "the tree reloads"
    );
    api.clear();
    let reqs = notice(
        &mut t,
        &api,
        EngineNotice::JobImported {
            id: JobId(5),
            result: Ok(Box::new(ImportOutcome::Duplicate(job_record(counts)))),
        },
    );
    assert!(toasts(&reqs).is_empty());
    assert!(api.calls().is_empty());
    let reqs = notice(
        &mut t,
        &api,
        EngineNotice::JobImported {
            id: JobId(6),
            result: Err("nmap wrote no XML\u{1b}[2J".into()),
        },
    );
    assert!(toasts(&reqs).is_empty());
    assert!(api.calls().is_empty());
}

/// The text every import refusal of QA-184 / QA-191 ends up as.
const LONG: &str = "the scan file ends early · nmap was stopped before it finished? Re-run it, or import its -oG file · nothing was imported";

fn refused(w: u16, h: u16, reason: &str) -> crate::testkit::App {
    let api = Fake::default();
    let mut t = services();
    cmd(&mut t, &api, TargetCmd::ServicesImport);
    type_in(
        &mut t,
        &api,
        "~/engagements/acme-2026/scans/internal-network/full-tcp/killed-run.xml",
    );
    act(&mut t, &api, Action::Confirm);
    let req = api.next.get();
    let reqs = notice(
        &mut t,
        &api,
        EngineNotice::Assets {
            request: req,
            result: Err(reason.to_owned()),
        },
    );
    assert_eq!(toasts(&reqs), ["Not imported · the scan file ends early"]);
    let mut app = app_with(t, w, h);
    app.settle();
    app
}

/// QA-184: the whole reason is shown, wrapped, at 80 and 200 columns.
#[test]
fn a_refusal_is_shown_in_full_and_wraps() {
    for (w, h) in [(80, 24), (200, 24)] {
        let app = refused(w, h, LONG);
        let screen = app.screen();
        let joined: String = screen
            .lines()
            .map(|l| l.trim_matches(|c: char| c == '┃' || c == ' ' || c == '│'))
            .collect::<Vec<_>>()
            .join(" ");
        assert!(joined.contains("nothing was imported"), "{w}: {screen}");
        assert!(joined.contains("The scan file ends early"), "{w}: {screen}");
        assert!(screen.contains("[ Import ]"), "{w}: {screen}");
        assert_screen!(app, "target_l4_import_refused");
    }
    // A tiny screen cuts the last line it has room for, never the buttons.
    let app = refused(60, 16, LONG);
    assert!(app.screen().contains("[ Import ]"), "{}", app.screen());
}

/// L1/L4 UX should-fix 2 and 7: editing the path keeps the refusal
/// (muted) and the prompt's width; a blank row parts it from the keys.
#[test]
fn a_refusal_stays_while_the_path_is_edited() {
    let mut app = refused(100, 24, LONG);
    let before = app.screen();
    app.keys("x");
    let after = app.screen();
    assert!(after.contains("nothing was imported"), "{after}");
    let frame = |s: &str| s.lines().find(|l| l.contains("Import scan…")).map(str::len);
    assert_eq!(frame(&before), frame(&after), "same width");
    let lines: Vec<&str> = after.lines().collect();
    let keys = lines
        .iter()
        .position(|l| l.contains("Enter imports"))
        .unwrap_or(0);
    let above = lines
        .get(keys.saturating_sub(1))
        .copied()
        .unwrap_or_default();
    // Inside the prompt's frame (the Map's hosts page stands beside it).
    let inside = above.split('┃').nth(1).unwrap_or_default();
    assert!(inside.trim().is_empty(), "{after}");
}

/// L1: `Services::show_import` selects the import's first host and
/// clears filters that hid it; none found is said.
#[test]
fn show_import_selects_its_hosts() {
    let mut t = services();
    let host = t.services.hosts()[1].clone();
    let id = host.last_import.expect("fixture hosts carry their import");
    t.services.filter.closed = true;
    t.services.refresh_rows();
    let n = t.services.show_import(id);
    assert!(n >= 1);
    assert!(!t.services.filter.closed, "filters cleared");
    let first = t
        .services
        .hosts()
        .iter()
        .find(|h| h.last_import == Some(id))
        .map(|h| h.id);
    assert_eq!(
        t.services.selected_key(),
        first.map(Key::Host),
        "the first host of the import"
    );
    assert_eq!(t.services.show_import(hexe_core::assets::ImportId(999)), 0);
}

/// ST0 review: the lens twin of the deleted classic
/// `a_real_nmap_job_fills_services_and_toasts` (L1 end to end, the only
/// test of job runner → nmap parser → import → notice → UI): an nmap job
/// (`cat` printing a scan) through the real engine toasts its import once
/// and puts the hosts on Map › surface; Jobs › Results'
/// `[ Show in Services ]` comes back to the Target. No real nmap runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_real_nmap_job_reaches_the_map_and_toasts() {
    use hexe_core::jobs::{JobMeta, JobRequest, JobScope};
    use hexe_core::tools::{CommandSpec, Nmap};
    let step = std::time::Duration::from_secs(30);
    let mut rig = RealEngine::start().await;
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    app.act(Action::SelectTab(TabId(4)));
    app.settle();
    let scan = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../hexe-core/tests/fixtures/assets/scan1.xml");
    let mut req = JobRequest::new(
        CommandSpec::new("cat").arg(scan.to_string_lossy()),
        JobMeta::new(
            "nmap",
            "nmap: top 1000 ports",
            "local",
            Vec::new(),
            JobScope::allowed(),
        ),
    );
    req.meta.parser = Some(std::sync::Arc::new(Nmap));
    let _ = rig.engine.handle().jobs().submit(req);
    app.wait_for_screen_within(&mut rig, "nmap done", step)
        .await;
    // Exactly one toast for the job: its end, with the import's counts.
    assert_eq!(app.toast(), "nmap done · 3 new hosts · 7 services");
    app.wait_for_screen_within(&mut rig, "www.example", step)
        .await;
    assert!(app.screen().contains("Map hosts"), "{}", app.screen());
    app.act(Action::Jobs(crate::tools::jobs::actions::JobsCmd::Show));
    app.act(Action::Jobs(crate::tools::jobs::actions::JobsCmd::Results));
    app.wait_for_screen_within(&mut rig, "[ Show in Map ]", step)
        .await;
    let (x, y) = app.find_text("[ Show in Map ]");
    app.click(x + 2, y);
    assert_eq!(app.active(), ToolId::Target);
    app.wait_for_screen_within(&mut rig, "www.example", step)
        .await;
    rig.shutdown(std::time::Duration::from_secs(3)).await;
}

/// Playtest F4: a finished job that filed hosts into the Map (subfinder
/// from the Jobs form) reloads the hosts, as an nmap import does; one that
/// filed only URLs under a known service does not.
#[test]
fn a_job_that_filed_hosts_reloads_the_map() {
    use hexe_core::jobs::{JobImport, JobState, MapFiled};
    let api = Fake::default();
    let mut t = services();
    let mut j = super::l10::job(8, 1, 1, JobState::Done, 3);
    j.service_id = None;
    j.import = Some(JobImport::Filed(MapFiled {
        names: 2,
        hosts_new: 2,
        ..MapFiled::default()
    }));
    let reqs = notice(&mut t, &api, EngineNotice::JobChanged(Box::new(j.clone())));
    assert!(toasts(&reqs).is_empty());
    assert_eq!(
        super::tree_calls(&api),
        [Call::AssetsHosts, Call::AssetsServices, Call::AssetsImports],
        "the hosts reload"
    );
    api.clear();
    j.id = JobId(9);
    j.import = Some(JobImport::Filed(MapFiled {
        urls: 3,
        ..MapFiled::default()
    }));
    notice(&mut t, &api, EngineNotice::JobChanged(Box::new(j)));
    assert!(super::tree_calls(&api).is_empty());
}
