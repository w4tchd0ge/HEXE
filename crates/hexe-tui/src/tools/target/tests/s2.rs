//! Services view (S2): loading, the tree and its filters, the nmap import
//! prompt and its toasts, menus (with the S3 hook), copy and Show in Site
//! map, hostile scan text, keyboard and mouse in the real app, snapshots
//! at 60×16, 80×24 and 200×60, and an import of the S1 fixtures through
//! the real engine.

use hexe_core::assets::{BatchOutcome, Host, ImportOutcome, Service};
use hexe_core::http::display::is_hidden_char;

use super::*;
use crate::engine::assets::AssetsReply;
use crate::keymap::Context;
use crate::menu::{Entry, Item};
use crate::tools::target::actions::ServiceToggle;
use crate::tools::target::services::{fixture, menu as svc_menu, render as svc_render, Key};

// ---- helpers ------------------------------------------------------------------

/// A Target on the Services view with the fixture hosts loaded.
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

/// The visible rows as text: indent, `+`/`-`, and a short label.
fn shape(t: &Target) -> Vec<String> {
    let s = &t.services;
    s.rows()
        .iter()
        .map(|r| {
            let arrow = match (r.has_children, r.expanded) {
                (true, true) => "- ",
                (true, false) => "+ ",
                _ => "  ",
            };
            let label = match r.key {
                Key::Host(h) => s.host(h).map(Host::label).unwrap_or_default(),
                Key::Service(v) => s
                    .service(v)
                    .map(|v| format!("{}/{}", v.port, v.proto))
                    .unwrap_or_default(),
                Key::Group(_, g) => g.label().to_owned(),
            };
            format!("{}{arrow}{label}", "  ".repeat(usize::from(r.depth)))
        })
        .collect()
}

fn select_row(t: &mut Target, label: &str) {
    let i = shape(t)
        .iter()
        .position(|l| l.trim_start_matches([' ', '+', '-']) == label)
        .unwrap_or_else(|| panic!("{label} not shown: {:?}", shape(t)));
    t.services.pin(None);
    t.services.select(i);
    // The lens selects it on the Map (the row pins this selection).
    let (h, s) = t.services.selection();
    let (h, s) = (h.map(|h| h.id), s.map(|s| s.id));
    super::s3::map_pick_where(t, label, |a, b| {
        a.map(|a| a.id) == h && b.map(|b| b.id) == s
    });
}

fn copies(reqs: &[AppRequest]) -> Vec<(String, &'static str)> {
    reqs.iter()
        .filter_map(|r| match r {
            AppRequest::Copy { text, what } => Some((text.clone(), *what)),
            _ => None,
        })
        .collect()
}

fn reply(
    t: &mut Target,
    api: &Fake,
    request: RequestId,
    r: Result<AssetsReply, String>,
) -> Vec<AppRequest> {
    notice(t, api, EngineNotice::Assets { request, result: r })
}

/// The request id of the last call matching `want`.
fn id_of(api: &Fake, want: impl Fn(&Call) -> bool) -> RequestId {
    let calls = api.calls();
    let i = calls.iter().rposition(want).expect("call made");
    // The fake numbers requests 1, 2, … in call order; `clear` forgets
    // calls but not numbers.
    let before = api.next.get() - u64::try_from(calls.len()).unwrap();
    before + u64::try_from(i + 1).unwrap()
}

/// Every label of a menu, nested ones as `Run ▸ …`.
fn labels(m: &crate::menu::Menu) -> Vec<String> {
    m.entries().iter().map(|e| e.label().to_owned()).collect()
}

fn entry<'a>(m: &'a crate::menu::Menu, label: &str) -> &'a Entry {
    m.entries()
        .iter()
        .find(|e| e.label() == label)
        .unwrap_or_else(|| panic!("{label} not in {:?}", labels(m)))
}

// ---- loading and the tree -----------------------------------------------------

#[test]
fn a_load_swaps_hosts_and_services_in_together() {
    let api = Fake::default();
    let mut t = Target::default();
    // What showing the Map (and attaching) asks.
    t.services.request_load(&api);
    assert_eq!(
        super::tree_calls(&api),
        [Call::AssetsHosts, Call::AssetsServices, Call::AssetsImports]
    );
    assert!(t.services.busy());
    let (hosts, svcs) = fixture::data();
    reply(&mut t, &api, 2, Ok(AssetsReply::Services(svcs)));
    assert!(t.services.rows().is_empty(), "no services without hosts");
    reply(&mut t, &api, 1, Ok(AssetsReply::Hosts(hosts)));
    reply(
        &mut t,
        &api,
        3,
        Ok(AssetsReply::Imports(fixture::imports())),
    );
    assert!(t.services.loaded() && !t.services.busy());
    assert_eq!(t.services.imports().len(), 2);
    // Hosts start expanded, services collapsed.
    assert_eq!(
        shape(&t),
        [
            "- 192.0.2.10",
            "  + 22/tcp",
            "  + 80/tcp",
            "  + 443/tcp",
            "- 192.0.2.20",
            "  + 25/tcp",
            "  + 53/udp",
            "- internal.example",
            "  + 21/tcp",
        ]
    );
    // Showing it again does not reload; Reload does.
    api.clear();
    cmd(&mut t, &api, TargetCmd::ShowServices);
    assert!(super::tree_calls(&api).is_empty());
    let reqs = cmd(&mut t, &api, TargetCmd::ServicesReload);
    assert_eq!(toasts(&reqs), ["Reloading services"]);
    assert_eq!(super::tree_calls(&api).len(), 3);
}

/// ST0.d (QA-2776): the Map's own filter decides which services a batch
/// runs on: words match host and service text, `name:` narrows to service
/// names (a prefix of the scan's name), a host's own words keep all of its
/// services. The Map never shows a closed port (user decision 2026-11-20),
/// so the Services `open` / `closed` / `filtered` chips have no Map twin.
#[test]
fn chips_text_and_name_filters_narrow_the_tree() {
    let mut t = services();
    let shown = |t: &mut Target, text: &str| -> Vec<String> {
        t.tree.set_text(text);
        t.surface_refresh();
        t.surface
            .shown_services(&t.tree.filter)
            .expect("built for this filter")
            .iter()
            .filter_map(|id| t.services.service(*id))
            .map(|s| format!("{}/{}", s.port, s.proto))
            .collect()
    };
    assert_eq!(
        shown(&mut t, ""),
        ["22/tcp", "443/tcp", "25/tcp", "53/udp", "21/tcp"],
        "no closed port"
    );
    assert_eq!(shown(&mut t, "postfix"), ["25/tcp"]);
    // The Map reads the scan's name (`http` inside TLS too; the Services
    // tree's `ssl/` spelling is not the Map's).
    assert_eq!(shown(&mut t, "name:http"), ["443/tcp"]);
    assert_eq!(shown(&mut t, "name:ft"), ["21/tcp"]);
    assert_eq!(shown(&mut t, "internal"), ["21/tcp"]);
    assert!(shown(&mut t, "nothing-like-this").is_empty());
    // A filter typed but not built yet is never guessed at.
    t.tree.set_text("postfix smtp");
    assert!(t.surface.shown_services(&t.tree.filter).is_none());
}

#[test]
fn the_scope_chip_uses_the_tools_reading_of_scope() {
    let api = Fake::default();
    let mut t = services();
    // No include rule: tools ask for everything, so nothing is in scope.
    let reqs = cmd(
        &mut t,
        &api,
        TargetCmd::ServicesFilter(ServiceToggle::InScope),
    );
    assert_eq!(toasts(&reqs), ["No include rule · add one in Scope"]);
    assert!(shape(&t).is_empty());
    // QA-142: the address alone is not enough: tools target the host's
    // user name `www.example`, which no rule covers.
    *api.scope.borrow_mut() = Scope::new().include(ScopeRule::host("192.0.2.0/28").unwrap());
    notice(&mut t, &api, EngineNotice::ScopeChanged);
    assert!(
        !shape(&t).iter().any(|l| l.contains("192.0.2.10")),
        "{:?}",
        shape(&t)
    );
    *api.scope.borrow_mut() = Scope::new()
        .include(ScopeRule::host("192.0.2.0/28").unwrap())
        .include(ScopeRule::host("www.example").unwrap());
    notice(&mut t, &api, EngineNotice::ScopeChanged);
    assert_eq!(shape(&t)[0], "- 192.0.2.10");
    assert!(
        !shape(&t).iter().any(|l| l.contains("192.0.2.20")),
        "{:?}",
        shape(&t)
    );
    // An unvalidated or PTR name never brings a host in: the named host
    // has no address and its validated name is not in the rule.
    assert!(!shape(&t).iter().any(|l| l.contains("internal")));
    // Marks show while an include rule is enabled.
    assert!(t.services.marks_shown());
}

// ---- import -----------------------------------------------------------------------

fn imported() -> hexe_core::assets::ImportRecord {
    let mut r = fixture::imports().remove(1);
    r.file_name = "scan2.xml".into();
    r
}

#[test]
fn import_prompts_sends_the_path_toasts_and_reloads() {
    let api = Fake::default();
    let mut t = services();
    cmd(&mut t, &api, TargetCmd::ServicesImport);
    assert!(matches!(&t.modal, Some(Modal::Path(p)) if p.kind == PathKind::ScanImport));
    assert_eq!(t.focus_chain(), [Context::TextInput, Context::Target]);
    // Enter with nothing typed asks for a path.
    act(&mut t, &api, Action::Confirm);
    assert!(
        matches!(&t.modal, Some(Modal::Path(p)) if p.error.as_deref() == Some("Type a file path"))
    );
    type_in(&mut t, &api, "~/scans/scan2.xml");
    act(&mut t, &api, Action::Confirm);
    assert_eq!(
        api.calls().last(),
        Some(&Call::AssetsImport("~/scans/scan2.xml".into()))
    );
    let req = id_of(&api, |c| matches!(c, Call::AssetsImport(_)));
    assert_eq!(t.services.importing, [req]);
    // Typing is ignored while the engine works.
    type_in(&mut t, &api, "zz");
    api.clear();
    let reqs = reply(
        &mut t,
        &api,
        req,
        Ok(AssetsReply::Imported(Box::new(BatchOutcome::from(
            ImportOutcome::Imported(imported()),
        )))),
    );
    assert_eq!(toasts(&reqs), ["Imported · 1 new host · 1 new service"]);
    assert!(t.modal.is_none(), "closed on success");
    assert_eq!(
        api.calls(),
        [Call::AssetsHosts, Call::AssetsServices, Call::AssetsImports],
        "the tree reloads"
    );

    // The same file again: Info, nothing reloads.
    cmd(&mut t, &api, TargetCmd::ServicesImport);
    type_in(&mut t, &api, "scan2.xml");
    act(&mut t, &api, Action::Confirm);
    let req = id_of(&api, |c| matches!(c, Call::AssetsImport(_)));
    api.clear();
    let reqs = reply(
        &mut t,
        &api,
        req,
        Ok(AssetsReply::Imported(Box::new(BatchOutcome::from(
            ImportOutcome::Duplicate(imported()),
        )))),
    );
    assert_eq!(toasts(&reqs), ["Already imported · scan2.xml"]);
    assert!(t.modal.is_none());
    assert!(api.calls().is_empty());
}

#[test]
fn a_refused_import_keeps_the_prompt_with_an_escaped_reason() {
    let api = Fake::default();
    let mut t = services();
    cmd(&mut t, &api, TargetCmd::ServicesImport);
    type_in(&mut t, &api, "/x/evil.xml");
    act(&mut t, &api, Action::Confirm);
    let req = id_of(&api, |c| matches!(c, Call::AssetsImport(_)));
    let reqs = reply(
        &mut t,
        &api,
        req,
        Err("XML error at \u{1b}]52;c;aGk=\u{7}; nothing was imported".into()),
    );
    let shown = toasts(&reqs);
    assert_eq!(shown.len(), 1);
    assert!(
        shown[0].starts_with("Not imported · XML error at \\x1b]52"),
        "{shown:?}"
    );
    assert!(!shown[0].chars().any(is_hidden_char));
    let Some(Modal::Path(p)) = &t.modal else {
        panic!("prompt closed");
    };
    assert_eq!(p.waiting, None);
    let err = p.error.clone().unwrap();
    assert!(
        err.starts_with("XML error at \\x1b]52;c;aGk=\\x07"),
        "{err}"
    );
    // Editing keeps the reason, muted (L1/L4 UX should-fix 2); Esc closes.
    type_in(&mut t, &api, "x");
    assert!(matches!(&t.modal, Some(Modal::Path(p)) if p.error.is_some() && p.stale));
    act(&mut t, &api, Action::Cancel);
    assert!(t.modal.is_none());
}

#[test]
fn closing_the_prompt_early_still_toasts_and_reloads() {
    let api = Fake::default();
    let mut t = services();
    cmd(&mut t, &api, TargetCmd::ServicesImport);
    type_in(&mut t, &api, "scan2.xml");
    act(&mut t, &api, Action::Confirm);
    let req = id_of(&api, |c| matches!(c, Call::AssetsImport(_)));
    act(&mut t, &api, Action::Cancel);
    assert!(t.modal.is_none());
    api.clear();
    let reqs = reply(
        &mut t,
        &api,
        req,
        Ok(AssetsReply::Imported(Box::new(BatchOutcome::from(
            ImportOutcome::Imported(imported()),
        )))),
    );
    assert_eq!(toasts(&reqs).len(), 1);
    assert_eq!(api.calls().len(), 3, "reloaded");
    // A scope import reply never lands in the nmap prompt.
    cmd(&mut t, &api, TargetCmd::ServicesImport);
    let reqs = notice(
        &mut t,
        &api,
        EngineNotice::ScopeImported {
            request: 999,
            result: Ok(Box::new(Scope::new())),
        },
    );
    assert!(reqs.is_empty());
    assert!(t.modal.is_some());
}

// ---- menus, copy, site map -----------------------------------------------------------

#[test]
fn a_service_menu_has_run_scope_and_copy_rows() {
    let mut t = services();
    select_row(&mut t, "443/tcp");
    let m = super::s3::r_menu(&mut t, None);
    assert_eq!(
        labels(&m),
        [
            "Run",
            "",
            // S5's HTTP(S) rows.
            "Send example request to Recast",
            "Replay ffuf hits through hexe…",
            "Create finding from TLS result",
            "",
            "Add host to scope",
            "Exclude host from scope",
            "Undo scope change",
            "",
            "Show in Site map",
            "Only ssl/http services",
            "",
            "Copy address",
            "Copy address:port",
            "Copy name · www.example",
            "Copy URL",
            "",
            "Import scan…"
        ]
    );
    let run = entry(&m, "Run");
    assert!(matches!(run, Entry::Submenu(_)));
    // No engine here: nothing was asked.
    assert_eq!(run.reason(), Some(crate::tools::target::run::NO_ENGINE));
    assert_eq!(
        entry(&m, "Undo scope change").reason(),
        Some("nothing to undo")
    );
    assert!(entry(&m, "Copy URL").enabled());
    assert!(entry(&m, "Show in Site map").enabled());
    // A non-HTTP service: the HTTP rows say why they are off.
    select_row(&mut t, "22/tcp");
    let m = super::s3::r_menu(&mut t, None);
    assert_eq!(entry(&m, "Copy URL").reason(), Some(svc_menu::NOT_HTTP));
    assert_eq!(
        entry(&m, "Show in Site map").reason(),
        Some(svc_menu::NOT_HTTP)
    );
    // A host row: scope rows, then host rows.
    select_row(&mut t, "192.0.2.10");
    let m = super::s3::r_menu(&mut t, None);
    assert_eq!(
        labels(&m)[..3],
        [
            "Add host to scope",
            "Exclude host from scope",
            "Undo scope change"
        ]
    );
    assert!(labels(&m).contains(&"Copy address".to_owned()));
    assert_eq!(
        entry(&m, "Copy address:port").reason(),
        Some(svc_menu::NO_SERVICE)
    );
    assert!(!labels(&m).contains(&"Run".to_owned()));
}

/// The tool's groups come first, then each hook's, in order, separated.
#[test]
fn service_menu_groups_and_hooks_come_in_order() {
    fn extra(_: &Host, s: &Service) -> Vec<Entry> {
        vec![Item::new(Action::Target(TargetCmd::ServicesCopyHost))
            .label(format!("Probe {}", s.port))
            .into()]
    }
    let (hosts, svcs) = fixture::data();
    let first = vec![Item::new(Action::Target(TargetCmd::ServicesReload))
        .label("First")
        .into()];
    let m = svc_menu::service_menu(&hosts[0], &svcs[0], vec![first], &[extra]);
    let l = labels(&m);
    assert_eq!(&l[..4], ["First", "", "Probe 22", ""]);
    let m = svc_menu::service_menu(&hosts[0], &svcs[0], Vec::new(), &[]);
    assert_eq!(labels(&m)[0], "Show in Site map");
    assert!(svc_menu::SERVICE_HOOKS.is_empty());
}

#[test]
fn copy_rows_copy_host_host_port_and_url() {
    let api = Fake::default();
    let mut t = services();
    select_row(&mut t, "443/tcp");
    let mut got = Vec::new();
    got.extend(copies(&cmd(&mut t, &api, TargetCmd::ServicesCopyHost)));
    got.extend(copies(&cmd(&mut t, &api, TargetCmd::ServicesCopyHostPort)));
    got.extend(copies(&act(&mut t, &api, Action::CopyUrl)));
    assert_eq!(
        got,
        [
            ("192.0.2.10".to_owned(), "host"),
            ("192.0.2.10:443".to_owned(), "host:port"),
            // L5 (QA-192): the URL spells the target as the tools do.
            ("https://www.example/".to_owned(), "URL"),
        ]
    );
    // IPv6 is bracketed; a non-HTTP service has no URL.
    let mut v6 = fixture::host(9, Some("2001:db8::5"), Vec::new());
    v6.state = "up".into();
    let rdp = fixture::service(90, 9, 3389, "open", Some("ms-wbt-server"));
    t.services.set_data(vec![v6], vec![rdp]);
    select_row(&mut t, "3389/tcp");
    let c = copies(&cmd(&mut t, &api, TargetCmd::ServicesCopyHostPort));
    assert_eq!(c, [("[2001:db8::5]:3389".to_owned(), "host:port")]);
    let reqs = act(&mut t, &api, Action::CopyUrl);
    assert_eq!(toasts(&reqs), ["Not an HTTP service"]);
    // A host row: no host:port.
    select_row(&mut t, "2001:db8::5");
    let reqs = cmd(&mut t, &api, TargetCmd::ServicesCopyHostPort);
    assert_eq!(toasts(&reqs), ["Select a service first"]);
}

#[test]
fn show_in_site_map_selects_the_origin_or_says_it_is_not_there() {
    let api = Fake::default();
    let mut t = services();
    select_row(&mut t, "443/tcp");
    let reqs = cmd(&mut t, &api, TargetCmd::ServicesShowInSiteMap);
    assert_eq!(toasts(&reqs), ["Not in the site map yet · browse it first"]);
    assert_eq!(t.view, View::Services);
    // Browsed (and hidden by a site map filter): the filter clears.
    let rows = [
        row(1, Scheme::Https, "192.0.2.10", 443, "/"),
        row(2, Scheme::Https, "cdn.test", 443, "/x"),
    ];
    t.tree.set_map(map_of(&rows, &everything()));
    select_row(&mut t, "443/tcp");
    t.tree.set_text("cdn");
    let reqs = cmd(&mut t, &api, TargetCmd::ServicesShowInSiteMap);
    assert!(toasts(&reqs).is_empty(), "{reqs:?}");
    assert!(!t.tree.filter.is_active(), "the filter clears");
    // The Map selects the service's row (its paths are below it).
    let row = t.surface.selected_row().unwrap();
    assert_eq!(row.label, "443 https");
    assert!(matches!(
        row.kind,
        super::super::surface::RowKind::Service(..)
    ));
    assert_eq!(t.services.selection().1.map(|s| s.port), Some(443));
    // A non-HTTP service says so.
    select_row(&mut t, "22/tcp");
    let reqs = cmd(&mut t, &api, TargetCmd::ServicesShowInSiteMap);
    assert_eq!(toasts(&reqs), ["Not an HTTP service"]);
}

// ---- hostile text ------------------------------------------------------------------

fn assert_clean(screen: &str) {
    for c in screen.chars() {
        assert!(
            c == '\n' || !is_hidden_char(c),
            "{:?} on screen:\n{screen}",
            c
        );
    }
}

#[test]
fn long_script_output_is_capped_in_rows() {
    let mut t = services();
    let (hosts, mut svcs) = fixture::data();
    svcs[0].scripts[0].output = "x\n".repeat(500);
    t.services.set_data(hosts, svcs);
    select_row(&mut t, "22/tcp");
    let lines = svc_render::detail_lines(&t, 60);
    let rows = lines.iter().filter(|l| l.text() == "    x").count();
    assert_eq!(rows, svc_render::SCRIPT_ROWS);
    assert!(lines.iter().any(|l| l.text().contains("… 460 more rows")));
}

#[test]
fn every_tree_row_fits_and_escapes_at_any_width() {
    for (w, h) in [(60, 16), (80, 24), (200, 60), (40, 12)] {
        let mut t = services();
        let (mut hosts, svcs) = fixture::data();
        // 300 cells of name, then RLO and NUL.
        hosts[1].hostnames[0].name = format!("{}\u{202e}\u{0}", "w".repeat(300));
        t.services.set_data(hosts, svcs);
        select_row(&mut t, "192.0.2.20");
        let app = app_with(t, w, h);
        for line in app.screen().lines() {
            assert!(
                unicode_width::UnicodeWidthStr::width(line) <= usize::from(w),
                "{line}"
            );
        }
        assert_clean(&app.screen());
    }
}

// ---- the real app: keys, mouse, snapshots -------------------------------------------

#[test]
fn hints_offer_run_on_a_scanned_service() {
    // The Map's tree hints (`map.md` §5): a scanned service, HTTP or not,
    // offers `r run` (L12).
    let mut t = services();
    let run = |t: &Target| {
        t.hints()
            .iter()
            .any(|h| h.action == Action::Target(TargetCmd::RunAction))
    };
    select_row(&mut t, "22/tcp");
    assert_eq!(t.hints(), t.surface_hints());
    assert!(run(&t), "{:?}", t.hints());
    select_row(&mut t, "443/tcp");
    assert!(run(&t), "{:?}", t.hints());
}

#[test]
fn the_palette_lists_the_services_actions() {
    for (id, title) in [
        ("target.show_services", "Show services"),
        ("target.services.import", "Import scan…"),
        (
            "target.services.show_in_site_map",
            "Show service in site map",
        ),
        ("target.services.copy_host_port", "Copy address:port"),
        ("target.services.copy_name", "Copy name"),
    ] {
        let a = Action::from_id(id).unwrap_or_else(|| panic!("{id}"));
        assert_eq!(a.title(), title);
    }
}

// ---- QA regressions ----------------------------------------------------------

/// Esc during an import, then a second import before the first replies:
/// both replies toast and the first's merge still reloads the tree (the
/// second used to overwrite the first's request id, so its reply was
/// dropped and a duplicate second import left the tree stale).
#[test]
fn qa_two_imports_in_flight_both_toast_and_reload() {
    let api = Fake::default();
    let mut t = services();
    cmd(&mut t, &api, TargetCmd::ServicesImport);
    type_in(&mut t, &api, "big.xml");
    act(&mut t, &api, Action::Confirm);
    let first = id_of(&api, |c| matches!(c, Call::AssetsImport(_)));
    act(&mut t, &api, Action::Cancel);
    cmd(&mut t, &api, TargetCmd::ServicesImport);
    type_in(&mut t, &api, "scan2.xml");
    act(&mut t, &api, Action::Confirm);
    let second = id_of(&api, |c| matches!(c, Call::AssetsImport(_)));
    assert_ne!(first, second);
    assert_eq!(t.services.importing, [first, second]);
    // The second (a duplicate) answers first: Info, no reload, prompt shut.
    api.clear();
    let reqs = reply(
        &mut t,
        &api,
        second,
        Ok(AssetsReply::Imported(Box::new(BatchOutcome::from(
            ImportOutcome::Duplicate(imported()),
        )))),
    );
    assert_eq!(toasts(&reqs), ["Already imported · scan2.xml"]);
    assert!(api.calls().is_empty());
    assert!(t.modal.is_none());
    // The first still lands: toast and reload.
    let reqs = reply(
        &mut t,
        &api,
        first,
        Ok(AssetsReply::Imported(Box::new(BatchOutcome::from(
            ImportOutcome::Imported(imported()),
        )))),
    );
    assert_eq!(toasts(&reqs).len(), 1, "{reqs:?}");
    assert_eq!(
        api.calls(),
        [Call::AssetsHosts, Call::AssetsServices, Call::AssetsImports]
    );
    assert!(t.services.importing.is_empty());
}

/// A host without an address whose only validated name came from a PTR
/// record is never in scope, even when a rule names it; a user-given
/// name is. With an address, only the address counts.
#[test]
fn qa_a_ptr_name_never_brings_an_addressless_host_into_scope() {
    use hexe_core::assets::{Hostname, HostnameSource};
    use hexe_core::scope::ScopeStatus;
    let name = |source| Hostname {
        name: "app.example".to_owned(),
        source,
        validated: true,
    };
    let scope = Scope::new().include(ScopeRule::host("app.example").unwrap());
    let ptr = fixture::host(7, None, vec![name(HostnameSource::Ptr)]);
    assert_eq!(svc_text::host_scope(&ptr, &scope), ScopeStatus::OutOfScope);
    let user = fixture::host(8, None, vec![name(HostnameSource::User)]);
    assert_eq!(svc_text::host_scope(&user, &scope), ScopeStatus::InScope);
    let addr = fixture::host(9, Some("198.51.100.7"), vec![name(HostnameSource::User)]);
    assert_eq!(svc_text::host_scope(&addr, &scope), ScopeStatus::OutOfScope);
}

/// The selected host and its services vanish on a reload: the selection
/// falls back without a panic, and every key and command still works,
/// down to an empty store and tiny terminals.
#[test]
fn qa_a_reload_that_drops_the_selection_is_safe() {
    let api = Fake::default();
    let mut t = services();
    // An open service (the Map hides closed ports) of the host the reload
    // drops.
    select_row(&mut t, "443/tcp");
    let (hosts, svcs) = fixture::data();
    let hosts: Vec<_> = hosts.into_iter().filter(|h| h.id.0 != 1).collect();
    let svcs: Vec<_> = svcs.into_iter().filter(|s| s.host_id.0 != 1).collect();
    t.services.set_data(hosts, svcs);
    assert!(t
        .services
        .selected()
        .is_none_or(|i| i < t.services.rows().len()));
    for a in [
        Action::ScrollDown,
        Action::ScrollUp,
        Action::PageDown,
        Action::ScrollBottom,
        Action::Confirm,
    ] {
        act(&mut t, &api, a);
    }
    for c in [
        TargetCmd::ServicesExpand,
        TargetCmd::ServicesCollapse,
        TargetCmd::ServicesCopyHost,
        TargetCmd::ServicesShowInSiteMap,
        TargetCmd::ServicesCollapseAll,
        TargetCmd::ServicesExpandAll,
    ] {
        cmd(&mut t, &api, c);
    }
    t.services.set_data(Vec::new(), Vec::new());
    assert!(t.services.selected().is_none());
    let _ = svc_render::detail_lines(&t, 40);
    for (w, h) in [(1, 1), (8, 3), (20, 6), (30, 8)] {
        let _ = app_with(services(), w, h);
    }
}

/// UX §15.9 request 2: at 80×24 detail values wrap at the label column
/// (up to 3 rows) instead of being cut; request 8: `open|filtered`
/// reads `open|flt` in the narrow state column.
#[test]
fn qa_detail_values_wrap_and_states_abbreviate() {
    let mut t = services();
    select_row(&mut t, "443/tcp");
    let lines = svc_render::detail_lines(&t, 32);
    let texts: Vec<String> = lines.iter().map(|l| l.text()).collect();
    let i = texts
        .iter()
        .position(|l| l.starts_with("Port"))
        .unwrap_or_else(|| panic!("{texts:#?}"));
    let joined = format!("{} {}", texts[i], texts[i + 1].trim_start());
    assert!(joined.contains("443/tcp on 192.0.2.10"), "{texts:#?}");
    assert!(texts[i + 1].starts_with(&" ".repeat(12)), "{texts:#?}");
    assert!(
        texts.iter().any(|l| l.contains("[ Show in Site map ]")),
        "{texts:#?}"
    );
    assert_eq!(svc_render::short_state("open|filtered", 8), "open|flt");
    assert_eq!(
        svc_render::short_state("open|filtered", 13),
        "open|filtered"
    );
    assert_eq!(svc_render::short_state("open", 8), "open");
    assert_eq!(
        svc_render::short_state("\u{1b}|filtered", 4),
        "\\x1b|flt",
        "escaped"
    );
}

/// The real view says `Loading…` for observations until the engine
/// replies, then lists them (the 200×60 snapshot's `None` is a fixture
/// that set them empty).
#[test]
fn qa_observations_say_loading_until_the_reply() {
    let api = Fake::default();
    let mut t = services();
    select_row(&mut t, "443/tcp");
    // ST0.c: the Map loads them when the service's `r` menu opens.
    super::s3::r_menu(&mut t, Some(&api));
    notice(&mut t, &api, EngineNotice::ScopeChanged);
    let req = id_of(&api, |c| matches!(c, Call::AssetsObservations(_)));
    let has = |t: &Target, s: &str| {
        svc_render::detail_lines(t, 80)
            .iter()
            .any(|l| l.text().contains(s))
    };
    assert!(has(&t, "Loading…"));
    assert!(!has(&t, "  None"));
    reply(
        &mut t,
        &api,
        req,
        Ok(AssetsReply::Observations(fixture::observations())),
    );
    assert!(!has(&t, "Loading…"));
    assert!(has(&t, "scan1.xml"));
}
