//! Services view (S2): loading, the tree and its filters, the nmap import
//! prompt and its toasts, menus (with the S3 hook), copy and Show in Site
//! map, hostile scan text, keyboard and mouse in the real app, snapshots
//! at 60×16, 80×24 and 200×60, and an import of the S1 fixtures through
//! the real engine.

use std::path::PathBuf;

use hexe_core::assets::{BatchOutcome, Host, ImportOutcome, Service, ServiceId};
use hexe_core::http::display::is_hidden_char;

use super::*;
use crate::engine::assets::AssetsReply;
use crate::keymap::Context;
use crate::menu::{Entry, Item, MenuTarget};
use crate::tools::tab::TabId;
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
    t.services.select(i);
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
    cmd(&mut t, &api, TargetCmd::ShowServices);
    assert_eq!(t.view, View::Services);
    assert_eq!(
        api.calls(),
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
    assert!(api.calls().is_empty());
    let reqs = cmd(&mut t, &api, TargetCmd::ServicesReload);
    assert_eq!(toasts(&reqs), ["Reloading services"]);
    assert_eq!(api.calls().len(), 3);
}

#[test]
fn a_failed_load_says_why_escaped() {
    // ST0.b: classic-only, delete with the classic shell (Services view; the lens draws Map › surface, map.md §1)
    let api = Fake::default();
    let mut t = Target::default();
    cmd(&mut t, &api, TargetCmd::ShowServices);
    reply(
        &mut t,
        &api,
        1,
        Err("assets database is locked\u{1b}[2J".into()),
    );
    assert_eq!(
        t.services.error(),
        Some("assets database is locked\u{1b}[2J")
    );
    let app = classic_app_with(t, 80, 24);
    let screen = app.screen();
    assert!(screen.contains("Services unavailable"), "{screen}");
    assert!(screen.contains("locked\\x1b[2J"), "{screen}");
    assert!(!screen.contains('\u{1b}'));
}

#[test]
fn keys_walk_expand_and_collapse_the_tree() {
    let api = Fake::default();
    let mut t = services();
    act(&mut t, &api, Action::ScrollDown);
    assert_eq!(
        t.services.selected_key(),
        Some(Key::Host(hexe_core::assets::HostId(1)))
    );
    // Right on an expanded host goes to its first service, then opens it.
    cmd(&mut t, &api, TargetCmd::ServicesExpand);
    assert_eq!(t.services.selected_key(), Some(Key::Service(ServiceId(10))));
    cmd(&mut t, &api, TargetCmd::ServicesExpand);
    // ssh is not HTTP: no URLs row without URLs (UX §15.17 F5).
    assert!(
        !shape(&t).contains(&"      URLs".to_owned())
            && shape(&t).contains(&"      Job runs".to_owned()),
        "{:?}",
        shape(&t)
    );
    assert!(shape(&t).contains(&"      Job runs".to_owned()));
    assert!(shape(&t).contains(&"      Findings".to_owned()));
    // Selecting a service asks for its observations once.
    assert_eq!(
        api.calls().last(),
        Some(&Call::AssetsObservations(ServiceId(10)))
    );
    act(&mut t, &api, Action::ScrollDown);
    assert_eq!(
        t.services.selected_key(),
        Some(Key::Group(
            ServiceId(10),
            crate::tools::target::services::Group::Jobs
        ))
    );
    // Left on a leaf goes to the parent, then collapses it, then the host.
    cmd(&mut t, &api, TargetCmd::ServicesCollapse);
    assert_eq!(t.services.selected_key(), Some(Key::Service(ServiceId(10))));
    cmd(&mut t, &api, TargetCmd::ServicesCollapse);
    assert!(!shape(&t).contains(&"      Job runs".to_owned()));
    cmd(&mut t, &api, TargetCmd::ServicesCollapse);
    cmd(&mut t, &api, TargetCmd::ServicesCollapse);
    assert_eq!(shape(&t)[0], "+ 192.0.2.10");
    // Enter toggles; collapse everything, then expand every host.
    act(&mut t, &api, Action::Confirm);
    assert_eq!(shape(&t)[0], "- 192.0.2.10");
    cmd(&mut t, &api, TargetCmd::ServicesCollapseAll);
    assert_eq!(
        shape(&t),
        ["+ 192.0.2.10", "+ 192.0.2.20", "+ internal.example"]
    );
    cmd(&mut t, &api, TargetCmd::ServicesExpandAll);
    assert_eq!(shape(&t).len(), 9);
    act(&mut t, &api, Action::ScrollBottom);
    assert_eq!(t.services.selected_key(), Some(Key::Service(ServiceId(30))));
}

#[test]
fn chips_text_and_name_filters_narrow_the_tree() {
    let api = Fake::default();
    let mut t = services();
    cmd(&mut t, &api, TargetCmd::ServicesFilter(ServiceToggle::Open));
    assert_eq!(
        shape(&t),
        [
            "- 192.0.2.10",
            "  + 22/tcp",
            "  + 443/tcp",
            "- 192.0.2.20",
            "  + 25/tcp",
            "  + 53/udp"
        ],
        "open|filtered counts as open"
    );
    cmd(
        &mut t,
        &api,
        TargetCmd::ServicesFilter(ServiceToggle::Filtered),
    );
    assert!(shape(&t).contains(&"  + 21/tcp".to_owned()), "chips add up");
    cmd(
        &mut t,
        &api,
        TargetCmd::ServicesFilter(ServiceToggle::Clear),
    );
    assert_eq!(shape(&t).len(), 9);
    cmd(
        &mut t,
        &api,
        TargetCmd::ServicesFilter(ServiceToggle::Closed),
    );
    assert_eq!(shape(&t), ["- 192.0.2.10", "  + 80/tcp"]);
    cmd(
        &mut t,
        &api,
        TargetCmd::ServicesFilter(ServiceToggle::Clear),
    );

    // `/` opens the field; words match host and service text.
    act(&mut t, &api, Action::Search);
    type_in(&mut t, &api, "postfix");
    assert_eq!(shape(&t), ["- 192.0.2.20", "  + 25/tcp"]);
    // Esc restores the text the field opened with.
    act(&mut t, &api, Action::Cancel);
    assert_eq!(shape(&t).len(), 9);
    // `name:` narrows to service names (prefix; `ssl/` for TLS).
    t.services.set_text("name:ssl/");
    assert_eq!(shape(&t), ["- 192.0.2.10", "  + 443/tcp"]);
    t.services.set_text("name:http");
    assert_eq!(shape(&t), ["- 192.0.2.10", "  + 80/tcp", "  + 443/tcp"]);
    // A host's own words keep all of its services.
    t.services.set_text("internal");
    assert_eq!(shape(&t), ["- internal.example", "  + 21/tcp"]);
    t.services.set_text("nothing-like-this");
    assert!(shape(&t).is_empty());

    // Only <name> services, from the menu (replaces an earlier `name:`).
    t.services.set_text("192.0.2 name:ftp");
    t.services.set_text("");
    select_row(&mut t, "25/tcp");
    cmd(&mut t, &api, TargetCmd::ServicesOnlyName);
    assert_eq!(t.services.filter.text, "name:smtp");
    assert_eq!(shape(&t), ["- 192.0.2.20", "  + 25/tcp"]);
    select_row(&mut t, "192.0.2.20");
    let reqs = cmd(&mut t, &api, TargetCmd::ServicesOnlyName);
    assert_eq!(toasts(&reqs), ["Select a service with a name first"]);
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
    let m = t.context_menu(&MenuTarget::Keyboard).unwrap();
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
    let m = t.context_menu(&MenuTarget::Keyboard).unwrap();
    assert_eq!(entry(&m, "Copy URL").reason(), Some(svc_menu::NOT_HTTP));
    assert_eq!(
        entry(&m, "Show in Site map").reason(),
        Some(svc_menu::NOT_HTTP)
    );
    // A host row: scope rows, then host rows.
    select_row(&mut t, "192.0.2.10");
    let m = t.context_menu(&MenuTarget::Keyboard).unwrap();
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
    t.tree.set_text("cdn");
    cmd(&mut t, &api, TargetCmd::ShowServices);
    let reqs = cmd(&mut t, &api, TargetCmd::ServicesShowInSiteMap);
    assert!(toasts(&reqs).is_empty(), "{reqs:?}");
    assert_eq!(t.view, View::SiteMap);
    assert_eq!(t.map_panes.focus(), TREE);
    assert_eq!(selected_label(&t), "https://192.0.2.10");
    // A non-HTTP service says so.
    cmd(&mut t, &api, TargetCmd::ShowServices);
    select_row(&mut t, "22/tcp");
    let reqs = cmd(&mut t, &api, TargetCmd::ServicesShowInSiteMap);
    assert_eq!(toasts(&reqs), ["Not an HTTP service"]);
}

// ---- hostile text ------------------------------------------------------------------

/// Hostnames, banners, script output, file names and nmap arguments are
/// stored as received; on screen they are escaped (no raw control byte),
/// and unvalidated names carry the `!` marker.
#[test]
fn hostile_scan_text_is_escaped_and_unverified_names_are_marked() {
    // ST0.b: classic-only, delete with the classic shell (Services view; the lens draws Map › surface, map.md §1)
    let mut t = services();
    let app = classic_app_with(t_with_detail(&mut t, "192.0.2.20"), 80, 24);
    let screen = app.screen();
    assert_clean(&screen);
    // At 80 columns both are cut, the marker first.
    assert!(
        screen.contains("192.0.2.20  !a\\x1b]52;c;aGk="),
        "tree:\n{screen}"
    );
    assert!(
        screen.contains("Names       ! a\\x1b]52;c;aGk="),
        "detail:\n{screen}"
    );
    let mut t = services();
    let app = classic_app_with(t_with_detail(&mut t, "192.0.2.20"), 200, 60);
    let screen = app.screen();
    assert_clean(&screen);
    assert!(
        screen.contains("192.0.2.20  !a\\x1b]52;c;aGk=\\x07"),
        "tree:\n{screen}"
    );
    assert!(
        screen.contains("! a\\x1b]52;c;aGk=\\x07  ptr · unverified"),
        "detail:\n{screen}"
    );
    // A validated name shows plain; the PTR one is listed, marked.
    let mut t = services();
    let app = classic_app_with(t_with_detail(&mut t, "192.0.2.10"), 120, 40);
    let screen = app.screen();
    assert_clean(&screen);
    assert!(screen.contains("192.0.2.10  www.example"), "{screen}");
    assert!(
        screen.contains("! -oX /tmp/x  ptr · unverified"),
        "{screen}"
    );
    // Banner and script output of 80/tcp.
    let mut t = services();
    t.services
        .set_observations(ServiceId(11), fixture::observations());
    let app = classic_app_with(t_with_detail(&mut t, "80/tcp"), 120, 40);
    let screen = app.screen();
    assert_clean(&screen);
    assert!(screen.contains("Apache httpd\\x1b[2J"), "{screen}");
    assert!(screen.contains("It works\\x1b]52;c;aGk=\\x07"), "{screen}");
    assert!(screen.contains("Output cut at 64 KiB"), "{screen}");
    assert!(
        screen.contains("scan2\\x1b[31m.xml"),
        "file names: {screen}"
    );
    // Observations list both imports.
    assert!(screen.contains("scan1.xml"), "{screen}");
}

fn t_with_detail(t: &mut Target, label: &str) -> Target {
    select_row(t, label);
    std::mem::take(t)
}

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
fn snapshots_services() {
    // ST0.b: classic-only, delete with the classic shell (Services view; the lens draws Map › surface, map.md §1)
    let app = classic_app_with(
        Target {
            view: View::Services,
            ..Target::default()
        },
        80,
        24,
    );
    assert_screen!(app, "target_services_empty");
    for (w, h) in [(60, 16), (80, 24), (200, 60)] {
        let mut t = services();
        t.services.set_observations(ServiceId(12), Vec::new());
        select_row(&mut t, "443/tcp");
        let mut app = classic_app_with(t, w, h);
        app.settle();
        // 443/tcp was not in the last scan: a text mark at every size
        // (UX §15.9 request 1), and the detail uses the same term.
        let screen = app.screen();
        let row = screen
            .lines()
            .find(|l| l.contains("443/tcp   "))
            .unwrap_or_default();
        assert!(
            row.contains("unseen") || row.contains("not in last scan"),
            "{w}x{h}: {row}"
        );
        assert!(screen.contains("open · not in the"), "{screen}");
        assert!(!screen.contains("last import"), "{screen}");
        assert_screen!(app, "target_services");
    }
    let mut t = services();
    select_row(&mut t, "192.0.2.10");
    let mut app = classic_app_with(t, 80, 24);
    app.settle();
    assert_screen!(app, "target_services_host");
    app.keys("i");
    assert_screen!(app, "target_services_import_prompt");
}

#[test]
fn the_empty_state_teaches_import_and_its_button_opens_the_prompt() {
    // ST0.b: classic-only, delete with the classic shell (Services view; the lens draws Map › surface, map.md §1)
    let mut app = classic_app_with(
        Target {
            view: View::Services,
            ..Target::default()
        },
        60,
        16,
    );
    let screen = app.screen();
    assert!(screen.contains("No scanned hosts yet"), "{screen}");
    assert!(screen.contains("[ Import scan… ]"), "{screen}");
    // With the two repeated lines gone (L1/L4) the example now fits at
    // 60×16 too, above the buttons.
    assert!(screen.contains("nmap -sV -oX"), "{screen}");
    let wide = classic_app_with(
        Target {
            view: View::Services,
            ..Target::default()
        },
        80,
        24,
    );
    assert!(
        wide.screen().contains("nmap -sV -oX scan.xml <targets>"),
        "{}",
        wide.screen()
    );
    let (x, y) = app.find_text("[ Import scan… ]");
    app.click(x + 2, y);
    assert!(app.screen().contains("Import scan…"), "{}", app.screen());
    assert!(app.screen().contains("ffuf -of json"), "{}", app.screen());
    app.keys("esc");
    assert!(!app.screen().contains("Enter imports"), "{}", app.screen());
}

#[test]
fn keys_and_mouse_reach_the_services_view() {
    // ST0.b: classic-only, delete with the classic shell (Services view; the lens draws Map › surface, map.md §1)
    let app = classic_app_with(Target::default(), 120, 40);
    // The strip has three views; Services is a button.
    let screen = app.screen();
    let strip = screen.lines().nth(1).unwrap_or_default().to_owned();
    assert!(
        strip.contains(" Site map ") && strip.contains(" Services ") && strip.contains(" Scope "),
        "{strip}"
    );
    let mut t = services();
    t.view = View::SiteMap;
    let mut app = classic_app_with(t, 120, 40);
    let (x, y) = app.find_text(" Services 3 ");
    app.click(x + 1, y);
    assert!(
        app.screen().contains("Services · 3 hosts"),
        "{}",
        app.screen()
    );
    assert_eq!(
        app.chain(),
        [Context::List, Context::Services, Context::Target]
    );
    // j selects the first host; l goes to its first service; l opens it.
    app.keys("j l l");
    assert!(
        app.screen().contains("Job runs · see Tools"),
        "{}",
        app.screen()
    );
    // ssh is not HTTP: no URLs row without URLs (UX §15.17 F5).
    assert!(
        !app.screen().contains("URLs · none yet"),
        "{}",
        app.screen()
    );
    app.keys("h h");
    // / filters (typing stays in the field), Enter keeps, x clears.
    app.keys("/").type_text("smtp").keys("enter");
    assert!(app.screen().contains("Filter: smtp"), "{}", app.screen());
    assert!(!app.screen().contains("22/tcp"), "{}", app.screen());
    app.keys("x");
    assert!(app.screen().contains("22/tcp"), "{}", app.screen());
    // Chips are buttons.
    let (x, y) = app.find_text("closed ");
    app.click(x, y);
    assert!(!app.screen().contains("22/tcp"), "{}", app.screen());
    app.keys("x");
    // A click selects; a double click toggles; the arrow toggles.
    let (x, y) = app.find_text("25/tcp");
    app.click(x, y);
    assert!(
        app.screen().contains("Service · 25/tcp"),
        "{}",
        app.screen()
    );
    app.dbl(x, y);
    assert!(app.screen().contains("Job runs"), "{}", app.screen());
    let (x, y) = app.find(|h| {
        *h == HitTarget::Button(Box::new(Action::Target(TargetCmd::ServicesToggleRow(0))))
    });
    app.click(x, y);
    assert!(
        !app.screen().contains("22/tcp"),
        "host collapsed: {}",
        app.screen()
    );
    // Right click on a service row opens its menu with Run disabled.
    let (x, y) = app.find_text("25/tcp");
    app.right_click(x, y);
    assert!(app.screen().contains("Run"), "{}", app.screen());
    assert!(
        app.screen().contains("Copy address:port"),
        "{}",
        app.screen()
    );
    app.keys("esc");
    // The menu key opens the same menu at the selection.
    app.keys("alt+m");
    assert!(
        app.screen().contains("Copy address:port"),
        "{}",
        app.screen()
    );
    app.keys("esc");
    // The wheel scrolls the detail pane; Tab focuses it.
    let (x, y) = app.pane(SVC_DETAIL);
    app.wheel(x, y, 1);
    app.keys("tab");
    assert_eq!(
        app.chain(),
        [Context::List, Context::Services, Context::Target]
    );
    // i opens the import prompt from anywhere in the view.
    app.keys("i");
    assert!(app.screen().contains("Import scan…"), "{}", app.screen());
}

#[test]
fn the_detail_button_shows_the_service_in_the_site_map() {
    // ST0.b: classic-only, delete with the classic shell (Services view; the lens draws Map › surface, map.md §1)
    let mut t = services();
    let rows = [row(1, Scheme::Https, "192.0.2.10", 443, "/")];
    t.tree.set_map(map_of(&rows, &everything()));
    select_row(&mut t, "443/tcp");
    let mut app = classic_app_with(t, 120, 40);
    assert!(
        !app.screen().contains("not browsed yet"),
        "{}",
        app.screen()
    );
    let (x, y) = app.find_text("Show in Site map");
    app.click(x + 1, y);
    assert!(app.screen().contains("▸"), "{}", app.screen());
    assert!(
        app.screen().contains("https://192.0.2.10"),
        "{}",
        app.screen()
    );
    assert!(
        app.screen().contains("Site map · 1 host"),
        "{}",
        app.screen()
    );
    // s does it by keyboard too.
    let mut t = services();
    t.tree.set_map(map_of(&rows, &everything()));
    select_row(&mut t, "443/tcp");
    let mut app = classic_app_with(t, 120, 40);
    app.keys("s");
    assert!(
        app.screen().contains("Site map · 1 host"),
        "{}",
        app.screen()
    );
}

#[test]
fn hints_offer_import_and_the_site_map_for_http_services() {
    let mut t = services();
    select_row(&mut t, "22/tcp");
    // A plain service selected offers `r run` (L12).
    assert_eq!(t.hints(), SERVICE_RUN_HINTS);
    select_row(&mut t, "443/tcp");
    assert_eq!(t.hints(), HTTP_SERVICE_HINTS);
    t.services.open_field();
    assert_eq!(t.hints(), FIELD_HINTS);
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

// ---- the real engine ------------------------------------------------------------------

fn fixture_path(name: &str) -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../hexe-core/tests/fixtures/assets")
        .join(name)
        .to_string_lossy()
        .into_owned()
}

/// How long [`importing_the_s1_fixtures_through_the_engine_fills_the_tree`]
/// waits for each screen: generous, as every step is a real import, store
/// query or file read, and a loaded machine (the full workspace suite)
/// stretches them. Only a failure waits this long.
const ENGINE_STEP: Duration = Duration::from_secs(30);

/// The S1 fixtures through the real engine: the prompt, the toasts, the
/// tree after each import, the duplicate, and the escaped hostile names.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn importing_the_s1_fixtures_through_the_engine_fills_the_tree() {
    // ST0.b: classic-only, delete with the classic shell (Services view; the lens draws Map › surface, map.md §1)
    let mut rig = RealEngine::start().await;
    let mut app = App::sized(120, 40);
    app.classic();
    app.attach(&rig);
    app.act(Action::SelectTab(TabId(4)));
    let (x, y) = app.find_text(" Services ");
    app.click(x + 1, y);
    app.wait_for_screen_within(&mut rig, "No scanned hosts yet", ENGINE_STEP)
        .await;

    app.keys("i")
        .type_text(&fixture_path("scan1.xml"))
        .keys("enter");
    app.wait_for_screen_within(&mut rig, "Services · 3 hosts", ENGINE_STEP)
        .await;
    // The full form is too long for a toast; the name gives way.
    assert_eq!(app.toast(), "Imported · 3 new hosts · 7 new services");
    let screen = app.screen();
    assert_clean(&screen);
    // 192.0.2.30 was down and unknown: skipped. The user name validated
    // (lower-cased); the PTR names did not and are marked.
    assert!(screen.contains("192.0.2.10  www.example"), "{screen}");
    assert!(screen.contains("192.0.2.20  !;rm -rf ~"), "{screen}");
    assert!(screen.contains("2001:db8::5"), "{screen}");
    assert!(
        screen.contains("443/tcp   open     ssl/http ⚑ nginx 1.24.0"),
        "{screen}"
    );
    assert!(screen.contains("8080/tcp  closed   http-proxy"), "{screen}");
    assert!(
        screen.contains("53/udp    open     domain ISC BIND 9.18.18"),
        "{screen}"
    );

    // The detail of 80/tcp: the hostile http-title, escaped.
    let (x, y) = app.find_text("80/tcp ");
    app.click(x, y);
    app.wait_for_screen_within(&mut rig, "Observations", ENGINE_STEP)
        .await;
    app.wait_for_screen_within(&mut rig, "It works\\x1b]52;c;aGk=\\x07", ENGINE_STEP)
        .await;
    assert_clean(&app.screen());

    // The later scan: new hosts, 8443, 443 not in it.
    app.keys("i")
        .type_text(&fixture_path("scan2.xml"))
        .keys("enter");
    app.wait_for_screen_within(&mut rig, "8443/tcp", ENGINE_STEP)
        .await;
    // QA-190: the host without an address (`--script=evil`) is counted.
    assert_eq!(app.toast(), "Imported +2 hosts +2 services · 1 skipped");
    let screen = app.screen();
    assert_clean(&screen);
    assert!(
        screen.contains("192.0.2.40  !a\\x1b]52;c;aGk=\\x07"),
        "{screen}"
    );
    assert!(screen.contains("internal.example"), "{screen}");
    assert!(
        screen.contains("not in last scan"),
        "443 not seen again: {screen}"
    );
    // The import history is its own query, answered independently of the
    // tree's: it may land after the tree shows 8443.
    app.wait_for_screen_within(&mut rig, "Imports (2)", ENGINE_STEP)
        .await;

    // The same file again changes nothing.
    app.keys("i")
        .type_text(&fixture_path("scan1.xml"))
        .keys("enter");
    app.wait_for_screen_within(&mut rig, "Already imported", ENGINE_STEP)
        .await;
    assert_eq!(app.toast(), "Already imported · scan1.xml");

    // A missing file: refused, the prompt stays with the reason.
    app.keys("i")
        .type_text("/nonexistent/scan.xml")
        .keys("enter");
    app.wait_for_screen_within(
        &mut rig,
        "No such file · /nonexistent/scan.xml",
        ENGINE_STEP,
    )
    .await;
    assert!(
        app.toast() == "Not imported · no such file",
        "{}",
        app.toast()
    );
    app.keys("esc");
    assert!(!app.screen().contains("Enter imports"), "{}", app.screen());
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

/// A crafted project file can mark any name `validated`. Such a name
/// (control characters, or not the canonical lower-case form) is drawn
/// as unverified and never names the host, reaches the clipboard, keys a
/// site-map lookup or decides scope.
#[test]
fn qa_forged_validated_names_are_not_trusted() {
    // ST0.b: classic-only, delete with the classic shell (Services view; the lens draws Map › surface, map.md §1)
    use hexe_core::assets::{Hostname, HostnameSource};
    use hexe_core::scope::ScopeStatus;
    let api = Fake::default();
    let mut t = services();
    let forged = |n: &str| Hostname {
        name: n.to_owned(),
        source: HostnameSource::User,
        validated: true,
    };
    let evil = "a\u{1b}]52;c;aGk=\u{7}.example";
    let h = fixture::host(5, None, vec![forged(evil)]);
    let upper = fixture::host(6, None, vec![forged("WWW.Example")]);
    let web = fixture::service(50, 5, 80, "open", Some("http"));
    let web2 = fixture::service(60, 6, 81, "open", Some("http"));
    t.services
        .set_data(vec![h.clone(), upper.clone()], vec![web, web2]);
    for host in [&h, &upper] {
        assert_eq!(svc_text::host_name(host), "");
        assert!(svc_text::first_valid(host).is_none());
        assert!(svc_text::first_unverified(host).is_some());
    }
    select_row(&mut t, "80/tcp");
    for c in [TargetCmd::ServicesCopyHost, TargetCmd::ServicesCopyHostPort] {
        let reqs = cmd(&mut t, &api, c);
        assert!(copies(&reqs).is_empty(), "{reqs:?}");
        assert_eq!(toasts(&reqs), ["No address or verified name to copy"]);
    }
    let reqs = act(&mut t, &api, Action::CopyUrl);
    assert!(copies(&reqs).is_empty(), "{reqs:?}");
    let (sh, ss) = t.services.selection();
    assert!(svc_text::origins(sh.unwrap(), ss.unwrap()).is_empty());
    // Scope: rules naming it do not bring it in.
    let scope = Scope::new()
        .include(ScopeRule::host("www.example").unwrap())
        .include(ScopeRule::host("*.example").unwrap());
    assert_eq!(
        svc_text::host_scope(&upper, &scope),
        ScopeStatus::OutOfScope
    );
    assert_eq!(svc_text::host_scope(&h, &scope), ScopeStatus::OutOfScope);
    // On screen it is marked unverified and escaped.
    let app = classic_app_with(t, 100, 24);
    let screen = app.screen();
    assert_clean(&screen);
    assert!(screen.contains("!a\\x1b]52"), "{screen}");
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

/// 10k hosts × 20 ports: the tree builds and filters, and a frame draws
/// only the visible rows (hit regions stay bounded by the screen).
#[test]
fn qa_ten_thousand_hosts_are_virtualised() {
    // ST0.b: classic-only, delete with the classic shell (Services view; the lens draws Map › surface, map.md §1)
    let api = Fake::default();
    let mut t = Target {
        view: View::Services,
        ..Target::default()
    };
    let mut hosts = Vec::new();
    let mut svcs = Vec::new();
    for i in 0..10_000_i64 {
        let ip = format!("10.0.{}.{}", i / 256, i % 256);
        hosts.push(fixture::host(i + 1, Some(&ip), Vec::new()));
        for p in 0..20_i64 {
            svcs.push(fixture::service(
                (i + 1) * 100 + p,
                i + 1,
                u16::try_from(8000 + p).unwrap(),
                if p % 2 == 0 { "open" } else { "filtered" },
                Some("http"),
            ));
        }
    }
    let started = Instant::now();
    t.services.set_data(hosts, svcs);
    assert_eq!(t.services.rows().len(), 10_000 * 21);
    cmd(&mut t, &api, TargetCmd::ServicesFilter(ServiceToggle::Open));
    assert_eq!(t.services.rows().len(), 10_000 * 11);
    t.services.set_text("8019");
    assert!(t.services.rows().is_empty());
    cmd(
        &mut t,
        &api,
        TargetCmd::ServicesFilter(ServiceToggle::Clear),
    );
    assert_eq!(t.services.rows().len(), 10_000 * 21);
    t.services.select(150_000);
    let app = classic_app_with(t, 120, 40);
    assert!(app.hits().len() < 400, "{} hit regions", app.hits().len());
    assert!(app.screen().contains("Services · 10000 hosts"));
    // Generous for a debug build on a loaded box; it catches O(n²).
    assert!(
        started.elapsed() < Duration::from_secs(60),
        "{:?}",
        started.elapsed()
    );
}

/// The selected host and its services vanish on a reload: the selection
/// falls back without a panic, and every key and command still works,
/// down to an empty store and tiny terminals.
#[test]
fn qa_a_reload_that_drops_the_selection_is_safe() {
    let api = Fake::default();
    let mut t = services();
    select_row(&mut t, "80/tcp");
    t.services.toggle(t.services.selected().unwrap());
    t.services.move_by(2);
    assert!(matches!(t.services.selected_key(), Some(Key::Group(..))));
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
    select_row(&mut t, "80/tcp");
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
