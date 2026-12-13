//! L1/L4: a finished nmap job's import toasts and reloads Services;
//! import refusals are shown in full in a prompt that wraps (QA-184);
//! the Imports list says what was skipped (QA-190); the URLs detail says
//! what the last ffuf run dropped (QA-176).

use hexe_core::assets::{ImportCounts, ImportOutcome, ServiceId, UrlTally};
use hexe_core::jobs::JobId;

use super::*;
use crate::tools::tab::TabId;
use crate::tools::target::services::{fixture, Group, Key};

const TLS_SVC: ServiceId = ServiceId(12);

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

fn select_key(t: &mut Target, key: Key) {
    let i = t
        .services
        .rows()
        .iter()
        .position(|r| r.key == key)
        .unwrap_or_else(|| panic!("{key:?} not shown"));
    t.services.select(i);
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
        api.calls(),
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

/// QA-190: the Imports list says what each import skipped.
#[test]
fn imports_list_what_was_skipped() {
    // ST0.b: classic-only, delete with the classic shell (Services view; the lens draws Map › surface, map.md §1)
    for (w, h) in [(80, 24), (200, 60)] {
        let mut t = services();
        let mut imports = fixture::imports();
        imports.push({
            let mut r = job_record(ImportCounts {
                hosts_new: 1,
                services_new: 1,
                services_seen: 1,
                hosts_skipped: 3,
                hosts_down: 1,
                hosts_unaddressed: 1,
                hosts_zoned: 1,
                ports_skipped: 2,
                ..ImportCounts::default()
            });
            r.id = hexe_core::assets::ImportId(3);
            r
        });
        t.services.set_imports(imports);
        // The first host; the detail ends with the imports (scrolled to
        // them at 80×24).
        t.services.select(0);
        if h < 30 {
            t.services.detail_offset = 1000;
        }
        let mut app = classic_app_with(t, w, h);
        app.settle();
        let screen = app.screen();
        assert!(screen.contains("job #4 nmap"), "{screen}");
        assert!(screen.contains("1 host skipped (no usable"), "{screen}");
        assert_screen!(app, "target_l4_imports_skipped");
    }
}

/// QA-176: the URLs detail says what the last run dropped, also when it
/// kept nothing.
#[test]
fn urls_say_what_the_last_run_dropped() {
    // ST0.b: classic-only, delete with the classic shell (Services view; the lens draws Map › surface, map.md §1)
    let tally = UrlTally {
        foreign_hosts: Vec::new(),
        job_id: Some(JobId(6)),
        kept: 2,
        invalid: 10,
        foreign: 4,
        capped: 0,
    };
    for (w, h) in [(80, 24), (200, 60)] {
        let mut t = services();
        select_key(&mut t, Key::Service(TLS_SVC));
        t.services.expand();
        let mut r = super::s5::results();
        r.tally = Some(tally.clone());
        t.services.set_results(TLS_SVC, r);
        select_key(&mut t, Key::Group(TLS_SVC, Group::Urls));
        let mut app = classic_app_with(t, w, h);
        app.settle();
        let screen = app.screen();
        assert!(screen.contains("Last run kept 2 of 16 hits"), "{screen}");
        assert_screen!(app, "target_l4_urls_tally");
    }
    let mut t = services();
    select_key(&mut t, Key::Service(TLS_SVC));
    t.services.expand();
    let mut r = super::s5::results();
    r.urls.clear();
    r.tally = Some(UrlTally {
        kept: 0,
        capped: 0,
        ..tally
    });
    t.services.set_results(TLS_SVC, r);
    select_key(&mut t, Key::Group(TLS_SVC, Group::Urls));
    let mut app = classic_app_with(t, 80, 24);
    app.settle();
    assert!(
        app.screen().contains("Last run kept 0 of 14 hits"),
        "{}",
        app.screen()
    );
}

/// L1 end to end: an nmap job (`cat` printing a scan, parsed as nmap)
/// through the real engine fills Target › Services and toasts, from
/// whatever tab is shown; no real nmap runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_real_nmap_job_fills_services_and_toasts() {
    // ST0.b: classic-only, delete with the classic shell (Services view; the lens draws Map › surface, map.md §1)
    use hexe_core::jobs::{JobMeta, JobRequest, JobScope};
    use hexe_core::tools::{CommandSpec, Nmap};
    let step = std::time::Duration::from_secs(30);
    let mut rig = RealEngine::start().await;
    let mut app = App::sized(120, 40);
    app.classic();
    app.attach(&rig);
    app.act(Action::SelectTab(TabId(4)));
    let (x, y) = app.find_text(" Services ");
    app.click(x + 1, y);
    app.wait_for_screen_within(&mut rig, "No scanned hosts yet", step)
        .await;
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
    app.wait_for_screen_within(&mut rig, "Services · 3 hosts", step)
        .await;
    // Exactly one toast for the job: its end, with the import's counts.
    assert_eq!(app.toast(), "nmap done · 3 new hosts · 7 services");
    let screen = app.screen();
    assert!(
        screen.contains("443/tcp   open     ssl/http ⚑ nginx 1.24.0"),
        "{screen}"
    );
    // L1 must-fix 1: Jobs › Results says it, and `[ Show in Services ]`
    // comes back here with the import's first host selected.
    let (x, y) = app.find_text("443/tcp ");
    app.click(x, y);
    app.act(Action::Jobs(crate::tools::jobs::actions::JobsCmd::Show));
    app.act(Action::Jobs(crate::tools::jobs::actions::JobsCmd::Results));
    app.wait_for_screen_within(&mut rig, "[ Show in Services ]", step)
        .await;
    assert!(
        app.screen()
            .contains("Imported into Target › Services as job #1 nmap"),
        "{}",
        app.screen()
    );
    let (x, y) = app.find_text("[ Show in Services ]");
    app.click(x + 2, y);
    assert_eq!(app.active(), ToolId::Target);
    app.wait_for_screen_within(&mut rig, "Host · 192.0.2.10", step)
        .await;
    rig.shutdown(std::time::Duration::from_secs(3)).await;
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
    assert!(
        above
            .trim_matches(|c: char| c == '┃' || c == ' ' || c == '│')
            .is_empty(),
        "{after}"
    );
}

/// L1/L4 UX should-fix 3, then L9: the empty Services view points to
/// running nmap (Scan with nmap…; the interim Tools line is gone).
#[test]
fn the_empty_state_points_to_running_nmap() {
    // ST0.b: classic-only, delete with the classic shell (Services view; the lens draws Map › surface, map.md §1)
    let mut app = classic_app_with(
        Target {
            view: View::Services,
            ..Target::default()
        },
        100,
        24,
    );
    app.settle();
    let screen = app.screen();
    assert!(
        screen.contains("[ Scan with nmap… ]") && !screen.contains("Or run nmap from Tools"),
        "{screen}"
    );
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
