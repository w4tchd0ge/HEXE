//! L8: `Import scan…` takes ffuf JSON (hits filed by origin; unknown
//! origins asked about one by one), globs and `-oA` sets as one batch,
//! and completes paths with Tab; a job's "for another host" names them.

use hexe_core::assets::{
    BatchOutcome, Completion, FileOutcome, ImportCounts, ImportFormat, ImportId, ImportRecord,
    OriginCount, ServiceId, UnmatchedOrigin, UrlTally,
};
use hexe_core::jobs::JobId;

use super::*;
use crate::tools::target::scope::CompletionNote;
use crate::tools::target::services::{fixture, Group, Key};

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

fn ffuf_record(counts: ImportCounts, skipped: Vec<OriginCount>) -> ImportRecord {
    let mut r = fixture::imports().remove(0);
    r.id = ImportId(9);
    r.file_name = "ffuf.json".into();
    r.format = ImportFormat::FfufJson;
    r.nmap_args =
        Some("ffuf -u https://app.test/FUZZ -w common.txt -H Authorization: «redacted»".into());
    r.counts = counts;
    r.skipped_origins = skipped;
    r
}

fn origin(host: &str, port: u16, https: bool, urls: u64) -> UnmatchedOrigin {
    UnmatchedOrigin {
        https,
        host: host.to_owned(),
        port,
        urls,
    }
}

fn reply(t: &mut Target, api: &Fake, result: Result<AssetsReply, String>) -> Vec<AppRequest> {
    let request = api.next.get();
    notice(t, api, EngineNotice::Assets { request, result })
}

fn open_prompt(t: &mut Target, api: &Fake, path: &str) {
    cmd(t, api, TargetCmd::ServicesImport);
    type_in(t, api, path);
}

/// Toasts as the app shows them on Target (`ToastFit` is quiet there).
fn shown(reqs: &[AppRequest]) -> Vec<String> {
    reqs.iter()
        .filter_map(|r| match r {
            AppRequest::Toast(t, _) => Some(t.clone()),
            AppRequest::ToastFit {
                texts,
                level,
                quiet_on,
                ..
            } => {
                assert_eq!(*quiet_on, Some(ToolId::Target));
                Some(crate::toast::first_fit(texts, *level, None, ""))
            }
            _ => None,
        })
        .collect()
}

fn dialogs(reqs: &[AppRequest]) -> Vec<crate::dialog::Dialog> {
    reqs.iter()
        .filter_map(|r| match r {
            AppRequest::Confirm(d) => Some((**d).clone()),
            _ => None,
        })
        .collect()
}

/// The prompt is `Import scan…` and says what it reads.
#[test]
fn the_prompt_is_import_scan() {
    let api = Fake::default();
    let mut t = services();
    open_prompt(&mut t, &api, "");
    let Some(Modal::Path(p)) = &t.modal else {
        panic!("no prompt");
    };
    assert_eq!(p.title(), "Import scan…");
    assert!(p.placeholder().contains("ffuf.json"));
    assert!(p.help().contains("ffuf -of json"));
    assert!(p.keys().contains("Tab completes"));
    assert_eq!(
        TargetCmd::ServicesImport.meta().1,
        "Import scan…",
        "palette title"
    );
}

/// Tab asks the engine (never the UI thread) and takes its answer: one
/// name replaces the text; several extend it and are listed; typing
/// since then wins; an edit clears the list.
#[test]
fn tab_completes_off_the_ui_thread() {
    let api = Fake::default();
    let mut t = services();
    open_prompt(&mut t, &api, "~/sc");
    api.clear();
    act(&mut t, &api, Action::FocusNext);
    assert_eq!(api.calls(), [Call::AssetsComplete("~/sc".into())]);
    let completion = Completion {
        text: "~/scan".into(),
        matches: vec!["scan1.xml".into(), "scan2.xml".into(), "scans/".into()],
        more: false,
    };
    reply(
        &mut t,
        &api,
        Ok(AssetsReply::Completed {
            typed: "~/sc".into(),
            completion,
        }),
    );
    let Some(Modal::Path(p)) = &t.modal else {
        panic!()
    };
    assert_eq!(p.input.text(), "~/scan");
    assert_eq!(
        p.matches.as_ref().map(|m| m.line(60)).as_deref(),
        Some("scan1.xml  scan2.xml  scans/")
    );
    // A Tab key (not only FocusNext) completes too.
    act(
        &mut t,
        &api,
        Action::Key(KeyChord::new(Mods::NONE, crate::keymap::chord::Key::Tab)),
    );
    assert_eq!(
        api.calls().last(),
        Some(&Call::AssetsComplete("~/scan".into()))
    );
    // Typed meanwhile: the late answer is dropped.
    type_in(&mut t, &api, "s");
    reply(
        &mut t,
        &api,
        Ok(AssetsReply::Completed {
            typed: "~/scan".into(),
            completion: Completion {
                text: "~/scan1.xml".into(),
                matches: vec!["scan1.xml".into()],
                more: false,
            },
        }),
    );
    let Some(Modal::Path(p)) = &t.modal else {
        panic!()
    };
    assert_eq!(p.input.text(), "~/scans");
    assert!(p.matches.is_none(), "an edit clears the list");
    // No match says so.
    act(&mut t, &api, Action::FocusNext);
    reply(
        &mut t,
        &api,
        Ok(AssetsReply::Completed {
            typed: "~/scans".into(),
            completion: Completion {
                text: "~/scans".into(),
                ..Completion::default()
            },
        }),
    );
    let Some(Modal::Path(p)) = &t.modal else {
        panic!()
    };
    assert_eq!(p.matches, Some(CompletionNote::NoMatch));
}

/// The list fits its line: names give way to `+N more`, escaped.
#[test]
fn completion_lists_fit_their_line() {
    let names: Vec<String> = (1..=40).map(|i| format!("scan{i}.xml")).collect();
    let line = CompletionNote::Names(names, false).line(40);
    assert!(columns::cells(&line) <= 40, "{line}");
    assert!(line.ends_with("more · type to narrow"), "{line}");
    let line = CompletionNote::Names(vec!["a\u{1b}[2J".into(), "b".into()], true).line(40);
    assert!(!line.contains('\u{1b}'), "{line}");
    assert!(line.ends_with('…'), "{line}");
}

/// Snapshots: the prompt with a completion list.
#[test]
fn snapshots_completion() {
    for (w, h) in [(80, 24), (200, 60)] {
        let api = Fake::default();
        let mut t = services();
        open_prompt(&mut t, &api, "~/engagements/acme/sc");
        act(&mut t, &api, Action::FocusNext);
        let matches: Vec<String> = [
            "scan-full.xml",
            "scan-full.gnmap",
            "scan-web.json",
            "scans/",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .chain((1..=12).map(|i| format!("scan{i}.xml")))
        .collect();
        reply(
            &mut t,
            &api,
            Ok(AssetsReply::Completed {
                typed: "~/engagements/acme/sc".into(),
                completion: Completion {
                    text: "~/engagements/acme/scan".into(),
                    matches,
                    more: false,
                },
            }),
        );
        let mut app = app_with(t, w, h);
        app.settle();
        let screen = app.screen();
        assert!(screen.contains("~/engagements/acme/scan"), "{screen}");
        assert!(screen.contains("scan-full.xml"), "{screen}");
        assert_screen!(app, "target_l8_completion");
    }
}

/// One unknown origin: one dialog (Add as service / Skip), its lines
/// aligned, its keys in the status bar, the prompt hidden behind it; then
/// the import runs with the answer; the toast goes through ToastFit and
/// the prompt closes.
#[test]
fn one_unknown_origin_is_asked_then_imported() {
    let api = Fake::default();
    let mut t = services();
    open_prompt(&mut t, &api, "~/ffuf.json");
    let reqs = act(&mut t, &api, Action::Confirm);
    assert!(dialogs(&reqs).is_empty());
    assert_eq!(
        api.calls().last(),
        Some(&Call::AssetsImport("~/ffuf.json".into()))
    );
    let reqs = reply(
        &mut t,
        &api,
        Ok(AssetsReply::NeedsOrigins(
            vec![origin("app.test", 443, true, 12)],
            0,
        )),
    );
    let [d] = dialogs(&reqs)
        .try_into()
        .unwrap_or_else(|v: Vec<_>| panic!("{v:?}"));
    assert_eq!(d.title, "12 URLs on https://app.test:443 match no service");
    let buttons: Vec<&str> = d.buttons().into_iter().map(|(_, l)| l).collect();
    assert_eq!(buttons, ["Add as service", "Skip"]);
    assert_eq!(
        columns::cells(&d.message[0]),
        columns::cells(&d.message[1]),
        "aligned: {:?}",
        d.message
    );
    assert_eq!(d.status.as_deref(), Some("⏎ add · Esc skip"));
    assert!(matches!(&t.modal, Some(Modal::Path(p)) if p.waiting.is_some()));
    let mut cx = cx_at(Instant::now());
    t.on_dialog_with(d.id, true, Some(&api), &mut cx);
    assert_eq!(
        api.calls().last(),
        Some(&Call::AssetsImportAdd(
            "~/ffuf.json".into(),
            vec![("app.test".into(), 443)]
        ))
    );
    api.clear();
    let counts = ImportCounts {
        urls_kept: 37,
        urls_services: 2,
        urls_skipped: 3,
        hosts_new: 1,
        services_new: 1,
        ..ImportCounts::default()
    };
    let rec = ffuf_record(counts, Vec::new());
    let reqs = reply(
        &mut t,
        &api,
        Ok(AssetsReply::Imported(Box::new(BatchOutcome {
            files: vec![FileOutcome::Imported(rec)],
        }))),
    );
    assert_eq!(shown(&reqs), ["Imported 37 URLs on 2 services · 3 skipped"]);
    assert!(t.modal.is_none(), "the prompt closed");
    assert_eq!(
        api.calls(),
        [Call::AssetsHosts, Call::AssetsServices, Call::AssetsImports]
    );
}

/// QA-354: an origin out of scope (or excluded) is marked, never refused.
#[test]
fn an_origin_out_of_scope_is_marked_not_refused() {
    let api = Fake::default();
    *api.scope.borrow_mut() = Scope {
        include: vec![ScopeRule {
            host: hexe_core::scope::HostMatcher::literal("in.test").unwrap(),
            ..ScopeRule::default()
        }],
        ..Scope::default()
    };
    let mut t = services();
    open_prompt(&mut t, &api, "~/ffuf.json");
    act(&mut t, &api, Action::Confirm);
    let reqs = reply(
        &mut t,
        &api,
        Ok(AssetsReply::NeedsOrigins(
            vec![origin("out.test", 443, true, 2)],
            0,
        )),
    );
    let [d] = dialogs(&reqs)
        .try_into()
        .unwrap_or_else(|v: Vec<_>| panic!("{v:?}"));
    assert!(
        d.message
            .iter()
            .any(|m| m.starts_with("! out.test is out of scope")),
        "{:?}",
        d.message
    );
    assert_eq!(d.confirm, "Add as service", "still offered");
    // The checklist marks them too.
    let reqs = {
        let mut t = services();
        open_prompt(&mut t, &api, "~/ffuf.json");
        act(&mut t, &api, Action::Confirm);
        let r = reply(
            &mut t,
            &api,
            Ok(AssetsReply::NeedsOrigins(
                vec![
                    origin("in.test", 443, true, 2),
                    origin("out.test", 80, false, 1),
                ],
                0,
            )),
        );
        let Some(Modal::Origins(ask)) = &t.modal else {
            panic!("no checklist")
        };
        assert_eq!(ask.warn, [None, Some("out of scope")]);
        assert_eq!(ask.checked_count(), 2);
        r
    };
    assert!(dialogs(&reqs).is_empty());
}

/// Several unknown origins: one checklist (all checked; Space toggles,
/// Enter adds the checked ones); the prompt waits behind it and comes
/// back waiting for the import.
#[test]
fn several_origins_are_one_checklist() {
    let api = Fake::default();
    let mut t = services();
    open_prompt(&mut t, &api, "~/ffuf.json");
    act(&mut t, &api, Action::Confirm);
    let reqs = reply(
        &mut t,
        &api,
        Ok(AssetsReply::NeedsOrigins(
            vec![
                origin("app.test", 443, true, 12),
                origin("192.0.2.77", 8080, false, 3),
                origin("2001:db8::7", 80, false, 1),
            ],
            0,
        )),
    );
    assert!(dialogs(&reqs).is_empty(), "no dialog per origin");
    let Some(Modal::Origins(ask)) = &t.modal else {
        panic!("no checklist")
    };
    assert_eq!(ask.checked_count(), 3);
    assert_eq!(t.focused_title(), "Add which origins as services?");
    assert_eq!(
        t.modal_keys(true),
        Some("⏎ add · Space toggle · A all · Esc skip all")
    );
    assert_eq!(t.modal_keys(false), Some("Space · A · ⏎ · Esc"));
    act(&mut t, &api, key(' '));
    act(&mut t, &api, Action::Confirm);
    assert_eq!(
        api.calls().last(),
        Some(&Call::AssetsImportAdd(
            "~/ffuf.json".into(),
            vec![("192.0.2.77".into(), 8080), ("2001:db8::7".into(), 80)]
        ))
    );
    assert!(matches!(&t.modal, Some(Modal::Path(p)) if p.waiting.is_some()));
}

/// Esc on the checklist skips every origin and imports at once.
#[test]
fn esc_skips_all_and_imports_at_once() {
    let api = Fake::default();
    let mut t = services();
    open_prompt(&mut t, &api, "x.json");
    act(&mut t, &api, Action::Confirm);
    reply(
        &mut t,
        &api,
        Ok(AssetsReply::NeedsOrigins(
            vec![
                origin("a.test", 443, true, 2),
                origin("b.test", 80, false, 1),
            ],
            0,
        )),
    );
    act(&mut t, &api, Action::Cancel);
    assert_eq!(
        api.calls().last(),
        Some(&Call::AssetsImportAdd("x.json".into(), Vec::new()))
    );
}

/// L8 UX review 4: "Already imported" of an ffuf report offers Import
/// again (`R`), which asks about its origins again.
#[test]
fn an_imported_ffuf_report_can_be_imported_again() {
    let api = Fake::default();
    let mut t = services();
    open_prompt(&mut t, &api, "~/ffuf.json");
    act(&mut t, &api, Action::Confirm);
    let rec = ffuf_record(ImportCounts::default(), Vec::new());
    let reqs = reply(
        &mut t,
        &api,
        Ok(AssetsReply::Imported(Box::new(BatchOutcome {
            files: vec![FileOutcome::Duplicate(rec)],
        }))),
    );
    let [d] = dialogs(&reqs)
        .try_into()
        .unwrap_or_else(|v: Vec<_>| panic!("{v:?}"));
    assert_eq!(d.title, "Already imported · ffuf.json");
    assert_eq!(d.confirm_key, 'r');
    let buttons: Vec<&str> = d.buttons().into_iter().map(|(_, l)| l).collect();
    assert_eq!(buttons, ["Import again", "Close"]);
    let mut cx = cx_at(Instant::now());
    t.on_dialog_with(d.id, true, Some(&api), &mut cx);
    assert_eq!(
        api.calls().last(),
        Some(&Call::AssetsImportAgain("~/ffuf.json".into(), None))
    );
    let reqs = reply(
        &mut t,
        &api,
        Ok(AssetsReply::NeedsOrigins(
            vec![origin("app.test", 443, true, 2)],
            0,
        )),
    );
    let [d] = dialogs(&reqs)
        .try_into()
        .unwrap_or_else(|v: Vec<_>| panic!("{v:?}"));
    let mut cx = cx_at(Instant::now());
    t.on_dialog_with(d.id, true, Some(&api), &mut cx);
    assert_eq!(
        api.calls().last(),
        Some(&Call::AssetsImportAgain(
            "~/ffuf.json".into(),
            Some(vec![("app.test".into(), 443)])
        ))
    );
}

/// Snapshots: the one-origin dialog (prompt hidden) and the checklist.
#[test]
fn snapshots_origin_dialog() {
    for (w, h) in [(80, 24), (200, 60)] {
        let api = Fake::default();
        let mut t = services();
        open_prompt(&mut t, &api, "~/ffuf.json");
        act(&mut t, &api, Action::Confirm);
        let reqs = reply(
            &mut t,
            &api,
            Ok(AssetsReply::NeedsOrigins(
                vec![origin("app.test", 443, true, 12)],
                0,
            )),
        );
        let [d] = dialogs(&reqs)
            .try_into()
            .unwrap_or_else(|v: Vec<_>| panic!("{v:?}"));
        let mut app = app_with(t, w, h);
        app.request(AppRequest::Confirm(Box::new(d)));
        app.settle();
        let screen = app.screen();
        assert!(
            screen.contains("12 URLs on https://app.test:443 match no service"),
            "{screen}"
        );
        assert!(!screen.contains("Import scan…"), "prompt hidden: {screen}");
        assert!(screen.contains("⏎ add · Esc skip"), "{screen}");
        assert_screen!(app, "target_l8_origin_dialog");
    }
    for (w, h) in [(80, 24), (200, 60)] {
        let api = Fake::default();
        *api.scope.borrow_mut() = Scope {
            include: vec![ScopeRule {
                host: hexe_core::scope::HostMatcher::literal("app.test").unwrap(),
                ..ScopeRule::default()
            }],
            ..Scope::default()
        };
        let mut t = services();
        open_prompt(&mut t, &api, "~/ffuf.json");
        act(&mut t, &api, Action::Confirm);
        reply(
            &mut t,
            &api,
            Ok(AssetsReply::NeedsOrigins(
                vec![
                    origin("app.test", 443, true, 12),
                    origin("192.0.2.77", 8080, false, 3),
                    origin("2001:db8::7", 80, false, 1),
                ],
                0,
            )),
        );
        act(&mut t, &api, key(' '));
        act(&mut t, &api, Action::FocusNext);
        let mut app = app_with(t, w, h);
        app.settle();
        let screen = app.screen();
        assert!(
            screen.contains("Add which origins as services?"),
            "{screen}"
        );
        assert!(screen.contains("[ ]"), "{screen}");
        assert!(screen.contains("[ Add 2 ]"), "{screen}");
        assert_screen!(app, "target_l8_origin_checklist");
    }
}

/// The checklist by mouse: a click on a row toggles it; the buttons add
/// or skip.
#[test]
fn the_checklist_works_by_mouse() {
    let api = Fake::default();
    let mut t = services();
    open_prompt(&mut t, &api, "~/ffuf.json");
    act(&mut t, &api, Action::Confirm);
    reply(
        &mut t,
        &api,
        Ok(AssetsReply::NeedsOrigins(
            vec![
                origin("a.test", 443, true, 2),
                origin("b.test", 80, false, 1),
            ],
            0,
        )),
    );
    let mut app = app_with(t, 120, 40);
    app.settle();
    let (x, y) = app.find_text("https://a.test:443");
    app.click(x, y);
    assert!(app.screen().contains("[ Add 1 ]"), "{}", app.screen());
    let (x, y) = app.find_text("[ Skip all ]");
    app.click(x + 2, y);
    assert!(
        !app.screen().contains("Add which origins"),
        "{}",
        app.screen()
    );
}

/// A batch: one summary toast; refused files stay in the prompt.
#[test]
fn a_batch_has_one_summary_and_keeps_its_refusals() {
    let api = Fake::default();
    let mut t = services();
    open_prompt(&mut t, &api, "~/scans/*.xml");
    act(&mut t, &api, Action::Confirm);
    let nmap = |id: i64, name: &str, hosts_new: u32| {
        let mut r = fixture::imports().remove(0);
        r.id = ImportId(id);
        r.file_name = name.into();
        r.counts = ImportCounts {
            hosts_new,
            services_new: 3,
            ..ImportCounts::default()
        };
        r
    };
    let batch = BatchOutcome {
        files: vec![
            FileOutcome::Imported(nmap(5, "a.xml", 2)),
            FileOutcome::Imported(nmap(6, "b.xml", 1)),
            FileOutcome::Failed {
                name: "late\u{1b}[2J.xml".into(),
                reason: "the scan file ends early · nmap was stopped".into(),
            },
            FileOutcome::Skipped(hexe_core::assets::SkippedFile {
                name: "web.nmap".into(),
                why: "nmap's normal output (-oN)".into(),
            }),
        ],
    };
    let reqs = reply(&mut t, &api, Ok(AssetsReply::Imported(Box::new(batch))));
    let shown = shown(&reqs);
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert!(shown[0].starts_with("Imported 2 files"), "{shown:?}");
    assert!(shown[0].contains("1 failed"), "{shown:?}");
    assert!(
        columns::cells(&shown[0]) <= crate::toast::BUDGET,
        "{shown:?}"
    );
    let Some(Modal::Path(p)) = &t.modal else {
        panic!("the prompt stays with the refusal")
    };
    let e = p.error.as_deref().unwrap();
    assert!(
        e.starts_with("1 of 4 files not imported · late\\x1b[2J.xml: The scan file ends early"),
        "{e}"
    );
    // Only duplicates: Info.
    let rec = nmap(5, "a.xml", 2);
    let (texts, level) = svc_text::batch_toast(&BatchOutcome {
        files: vec![
            FileOutcome::Duplicate(rec.clone()),
            FileOutcome::Duplicate(rec),
        ],
    });
    assert_eq!(texts[0], "Already imported · 2 files");
    assert_eq!(level, ToastLevel::Info);
}

/// ffuf toasts and Imports rows: every form fits, names escaped.
#[test]
fn ffuf_toasts_fit() {
    let wide = ImportCounts {
        urls_kept: 4_000_000,
        urls_services: 65_536,
        urls_invalid: 9,
        urls_skipped: 4_000_000,
        urls_capped: 9,
        services_new: 99,
        ..ImportCounts::default()
    };
    let r = ffuf_record(wide, Vec::new());
    let (texts, _) = svc_text::ffuf_toast(&r);
    let shown = crate::toast::first_fit(&texts, ToastLevel::Success, None, "");
    assert!(!shown.contains('…'), "{shown}");
    let r = ffuf_record(
        ImportCounts {
            urls_skipped: 12,
            ..ImportCounts::default()
        },
        Vec::new(),
    );
    let (texts, level) = svc_text::ffuf_toast(&r);
    assert_eq!(texts[0], "Imported ffuf.json · no URL filed · 12 skipped");
    assert_eq!(level, ToastLevel::Warn);
}

/// Snapshots: an ffuf import in the Imports list names what it skipped.
#[test]
fn snapshots_ffuf_import_row() {
    // ST0.b: classic-only, delete with the classic shell (Services view; the lens draws Map › surface, map.md §1)
    for (w, h) in [(80, 24), (200, 60)] {
        let mut t = services();
        let mut imports = fixture::imports();
        imports.push(ffuf_record(
            ImportCounts {
                urls_kept: 37,
                urls_services: 2,
                urls_invalid: 1,
                urls_skipped: 5,
                hosts_new: 1,
                services_new: 1,
                ..ImportCounts::default()
            },
            vec![
                OriginCount {
                    origin: "https://cdn.test:443".into(),
                    urls: 3,
                },
                OriginCount {
                    origin: "http://[2001:db8::7]:80".into(),
                    urls: 1,
                },
            ],
        ));
        t.services.set_imports(imports);
        t.services.select(0);
        if h < 30 {
            t.services.detail_offset = 1000;
        }
        let mut app = classic_app_with(t, w, h);
        app.settle();
        let screen = app.screen();
        assert!(screen.contains("ffuf.json"), "{screen}");
        assert!(screen.contains("37 URLs on 2 services"), "{screen}");
        assert!(screen.contains("5 URLs skipped (no service"), "{screen}");
        assert_screen!(app, "target_l8_ffuf_import");
    }
}

/// L1/L4 UX request: "N for another host" names the hosts.
#[test]
fn foreign_hits_name_their_hosts() {
    let mut t = UrlTally {
        job_id: Some(JobId(6)),
        kept: 2,
        foreign: 4,
        foreign_hosts: vec![
            OriginCount {
                origin: "cdn.test:443".into(),
                urls: 3,
            },
            OriginCount {
                origin: "evil\u{1b}[2J:80".into(),
                urls: 1,
            },
        ],
        ..UrlTally::default()
    };
    assert_eq!(
        svc_text::tally_text(&t).as_deref(),
        Some("Last run kept 2 of 6 hits · 4 for another host (cdn.test:443, evil\\x1b[2J:80)")
    );
    t.foreign = 9;
    assert!(svc_text::tally_text(&t).unwrap().ends_with(", …)"));
    // Shown under the service's URLs.
    let mut target = services();
    let svc = ServiceId(12);
    target.services.select(
        target
            .services
            .rows()
            .iter()
            .position(|r| r.key == Key::Service(svc))
            .unwrap(),
    );
    target.services.expand();
    let mut r = super::s5::results();
    r.tally = Some(t);
    target.services.set_results(svc, r);
    let i = target
        .services
        .rows()
        .iter()
        .position(|r| r.key == Key::Group(svc, Group::Urls))
        .unwrap();
    target.services.select(i);
    // ST0.b: classic-only, delete with the classic shell (Services view; the lens draws Map › surface, map.md §1)
    let mut app = classic_app_with(target, 200, 60);
    app.settle();
    assert!(app.screen().contains("(cdn.test:443"), "{}", app.screen());
}

/// QA-405: the cursor is a `▸`, a long list says where it is, and a
/// capped one says how many origins were never offered.
#[test]
fn a_long_checklist_shows_its_cursor_scroll_and_cap() {
    let api = Fake::default();
    let mut t = services();
    open_prompt(&mut t, &api, "~/ffuf.json");
    act(&mut t, &api, Action::Confirm);
    let many: Vec<UnmatchedOrigin> = (0..32u16)
        .map(|i| origin(&format!("h{i}.test"), 443, true, u64::from(40 - i)))
        .collect();
    reply(&mut t, &api, Ok(AssetsReply::NeedsOrigins(many, 5000)));
    act(&mut t, &api, Action::FocusNext);
    let mut app = app_with(t, 80, 24);
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("▸ [x]"), "{screen}");
    assert!(screen.contains("showing 32 of 5000 origins"), "{screen}");
    assert!(screen.contains("↓"), "{screen}");
    assert!(screen.contains("Space · A · ⏎ · Esc"), "{screen}");
    assert_screen!(app, "target_l8_origin_checklist_capped");
}

/// QA-403/404: the one-origin dialog is as wide as its text (no `…`),
/// and its keys take the status bar ahead of a stale toast.
#[test]
fn the_origin_dialog_fits_its_text_and_keeps_its_keys() {
    let api = Fake::default();
    let mut t = services();
    open_prompt(&mut t, &api, "~/ffuf.json");
    act(&mut t, &api, Action::Confirm);
    let reqs = reply(
        &mut t,
        &api,
        Ok(AssetsReply::NeedsOrigins(
            vec![origin("127.0.0.1", 48502, false, 3)],
            0,
        )),
    );
    let [d] = dialogs(&reqs)
        .try_into()
        .unwrap_or_else(|v: Vec<_>| panic!("{v:?}"));
    assert!(d.fit_content);
    for (w, h) in [(80, 24), (200, 60)] {
        let mut t = services();
        t.view = View::Services;
        let mut app = app_with(t, w, h);
        app.request(AppRequest::Toast(
            "Imported scan.xml · 1 new host".into(),
            ToastLevel::Success,
        ));
        app.request(AppRequest::Confirm(Box::new(d.clone())));
        app.settle();
        let screen = app.screen();
        assert!(
            screen.contains("service 48502/tcp http (ffuf import)"),
            "{screen}"
        );
        assert!(screen.contains("(counted on the import)"), "{screen}");
        assert!(!screen.contains("import)       …"), "{screen}");
        let status = screen.lines().last().unwrap_or_default();
        assert!(status.contains("⏎ add · Esc skip"), "{status}");
    }
}
