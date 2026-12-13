//! L9 "Scan with nmap…": the form (scope-derived target, typed targets,
//! profiles), nmap's lookup, the exact-command confirm with the scope
//! gate, the queued job, `Rescan host ▸`, the empty state's buttons, and
//! snapshots at 80×24 and 200×60.

use std::path::PathBuf;

use hexe_core::actions::{Availability, SCAN_PROFILES};
use hexe_core::scope::{Scope, ScopeRule};
use hexe_core::sitemap::ScopeView;

use super::*;
use crate::dialog::Button;
use crate::engine::actions::ActionsReply;
use crate::menu::{Entry, MenuTarget};
use crate::tools::target::scan::{self, Nmap};
use crate::tools::target::services::fixture;

const NMAP: &str = "/usr/bin/nmap";

fn rule(spec: &str) -> ScopeRule {
    ScopeRule::host(spec).unwrap()
}

/// The fixture hosts on the Services view, with `scope` as the engine's
/// and the tree's.
fn services(api: &Fake, scope: Scope) -> Target {
    *api.scope.borrow_mut() = scope.clone();
    let mut t = Target {
        view: View::Services,
        ..Target::default()
    };
    t.tree
        .on_scope(ScopeView::new(Arc::new(scope), true), Some(api));
    let (hosts, svcs) = fixture::data();
    t.services.set_data(hosts, svcs);
    t.services.set_imports(fixture::imports());
    api.clear();
    t
}

fn lab_scope() -> Scope {
    Scope::new()
        .include(rule("192.0.2.0/24"))
        .include(rule("app.test"))
        .include(rule("*.corp.test"))
        .include(rule("198.51.100.0/30"))
        .exclude(rule("198.51.100.2"))
}

fn form(t: &Target) -> &scan::ScanForm {
    match t.modal.as_ref() {
        Some(Modal::Scan(f)) => f,
        other => panic!("no scan form: {other:?}"),
    }
}

fn dialogs(reqs: &[AppRequest]) -> Vec<&crate::dialog::Dialog> {
    reqs.iter()
        .filter_map(|r| match r {
            AppRequest::Confirm(d) => Some(d.as_ref()),
            _ => None,
        })
        .collect()
}

fn presence_reply(t: &mut Target, api: &Fake, availability: Availability) -> Vec<AppRequest> {
    let calls = api.calls();
    let i = calls
        .iter()
        .rposition(|c| *c == Call::Presence("nmap".to_owned()))
        .expect("nmap was looked up");
    let request = api.next.get() - u64::try_from(calls.len() - 1 - i).unwrap();
    notice(
        t,
        api,
        EngineNotice::Actions {
            request,
            result: Ok(ActionsReply::Presence {
                tool: "nmap".to_owned(),
                availability,
            }),
        },
    )
}

fn present() -> Availability {
    Availability::Present {
        path: PathBuf::from(NMAP),
        version: Some("Nmap version 7.95".to_owned()),
    }
}

fn answer(t: &mut Target, api: &Fake, d: &crate::dialog::Dialog, yes: bool) -> Vec<AppRequest> {
    let mut cx = cx_at(Instant::now());
    t.on_dialog_with(d.id, yes, Some(api), &mut cx);
    cx.take_requests()
}

// ---- the form ---------------------------------------------------------------------

#[test]
fn the_form_starts_with_the_scope_hosts_and_says_what_it_skipped() {
    let api = Fake::default();
    let mut t = services(&api, lab_scope());
    act(&mut t, &api, Action::Target(TargetCmd::ServicesScan));
    let f = form(&t);
    // Hosts and CIDR blocks, never patterns; the block with an excluded
    // address is skipped (the gate would refuse it).
    assert_eq!(f.target.text(), "192.0.2.0/24 app.test");
    let shown = scope_targets_of(&t);
    assert_eq!(shown, "192.0.2.0/24 app.test");
    let (line, warn) = f.source_line();
    assert!(!warn);
    assert_eq!(line, "From scope · 4 include rules · 2 left out: *.corp.test (wildcard), 198.51.100.0/30 (has an excluded address)");
    // nmap is looked up as the form opens.
    assert_eq!(api.calls(), vec![Call::Presence("nmap".to_owned())]);
    assert_eq!(f.selected().name, "Quick (top 1000)");
}

fn scope_targets_of(t: &Target) -> String {
    form(t).targets().join(" ")
}

/// QA-373: three skipped includes — a wildcard, a block with an excluded
/// address, and an include a port-limited exclude touches — must all be
/// readable in the scan form at 80 columns (the reasons wrap onto the row
/// that sits before the profiles instead of the third being cut).
#[test]
fn three_skipped_reasons_are_all_visible_at_80_columns() {
    let scope = Scope::new()
        .include(rule("192.0.2.0/24"))
        .include(rule("app.test"))
        .include(rule("*.corp.test"))
        .include(rule("198.51.100.0/30"))
        .exclude(rule("198.51.100.2"))
        .exclude(rule("app.test").with_ports("22").unwrap());
    let api = Fake::default();
    let mut t = services(&api, scope.clone());
    act(&mut t, &api, Action::Target(TargetCmd::ServicesScan));
    let (line, _) = form(&t).source_line();
    assert!(line.contains("3 left out"), "{line}");
    // Render the real form at 80x24: no reason is cut.
    let mut target = services(&api, scope);
    target.scans.nmap = Nmap::Present(PathBuf::from(NMAP));
    let mut app = app_with(target, 80, 24);
    app.settle();
    app.keys("n");
    let screen = app.screen();
    // All three reasons are on screen (they wrap over three rows; checked by
    // fragments that stay within a row) and none ends in a cut `…`.
    for want in [
        "3 left out",
        "wildcard",
        "excluded address",
        "limits its ports",
    ] {
        assert!(screen.contains(want), "missing {want}:\n{screen}");
    }
    assert!(
        !screen.contains("excluded address…") && !screen.contains("limits its po…"),
        "a reason was cut:\n{screen}"
    );
}

#[test]
fn with_no_include_rule_the_form_asks_for_a_target() {
    let api = Fake::default();
    let mut t = services(&api, Scope::new().exclude(rule("10.0.0.1")));
    act(&mut t, &api, Action::Target(TargetCmd::ServicesScan));
    let f = form(&t);
    assert_eq!(f.target.text(), "");
    assert_eq!(f.source_line(), (scan::NO_INCLUDE.to_owned(), true));
    // Enter with nothing typed: refused in the form, nothing asked.
    api.clear();
    act(&mut t, &api, Action::Confirm);
    assert_eq!(form(&t).error.as_deref(), Some("Type a target"));
    assert!(api.calls().is_empty());
    // Patterns only: rules exist, but no host.
    let mut t = services(&api, Scope::new().include(rule("*.a.test")));
    act(&mut t, &api, Action::Target(TargetCmd::ServicesScan));
    let (line, warn) = form(&t).source_line();
    assert!(warn);
    assert!(line.starts_with(scan::NO_HOST_RULE), "{line}");
}

#[test]
fn arrows_and_clicks_pick_the_profile_and_typing_replaces_the_target() {
    let api = Fake::default();
    let mut t = services(&api, Scope::new());
    act(&mut t, &api, Action::Target(TargetCmd::ServicesScan));
    act(
        &mut t,
        &api,
        Action::Key(KeyChord::new(Mods::NONE, Key::Down)),
    );
    act(
        &mut t,
        &api,
        Action::Key(KeyChord::new(Mods::NONE, Key::Down)),
    );
    assert_eq!(form(&t).selected().name, "Scripts + versions");
    act(
        &mut t,
        &api,
        Action::Key(KeyChord::new(Mods::NONE, Key::Up)),
    );
    assert_eq!(form(&t).selected().name, "All TCP ports");
    act(&mut t, &api, Action::Target(TargetCmd::ScanProfile(3)));
    assert_eq!(form(&t).selected().name, "UDP top 100 (root)");
    // The click gave the list the keys; Tab back to the field.
    act(&mut t, &api, Action::FocusPrev);
    type_in(&mut t, &api, "10.9.8.7, lab.test");
    assert_eq!(form(&t).targets(), ["10.9.8.7", "lab.test"]);
    act(&mut t, &api, key_esc());
    assert!(t.modal.is_none());
}

fn key_esc() -> Action {
    Action::Key(KeyChord::new(Mods::NONE, Key::Esc))
}

#[test]
fn bad_and_excluded_targets_are_refused_in_the_form() {
    let api = Fake::default();
    let mut t = services(&api, lab_scope());
    t.scans.nmap = Nmap::Present(PathBuf::from(NMAP));
    act(&mut t, &api, Action::Target(TargetCmd::ServicesScan));
    for (typed, needle) in [
        ("-iL /etc/hosts", "must not start with '-'"),
        ("10.0.0.1-9", "target"),
        (
            "198.51.100.2",
            "198.51.100.2 is excluded from scope · will not run",
        ),
        ("10.0.0.1 2001:db8::1", "separate runs"),
    ] {
        if let Some(Modal::Scan(f)) = t.modal.as_mut() {
            f.target = crate::tools::recast::input::LineInput::new(typed);
        }
        let reqs = act(&mut t, &api, Action::Confirm);
        assert!(dialogs(&reqs).is_empty(), "{typed}");
        let why = form(&t).error.clone().unwrap_or_default();
        assert!(why.contains(needle), "{typed}: {why}");
    }
    // Typing clears the reason.
    type_in(&mut t, &api, "x");
    assert!(form(&t).error.is_none());
}

// ---- lookup, confirm, queue ---------------------------------------------------------------

#[test]
fn review_looks_nmap_up_then_shows_the_exact_command_and_queues_the_job() {
    let api = Fake::default();
    let mut t = services(&api, lab_scope());
    act(&mut t, &api, Action::Target(TargetCmd::ServicesScan));
    // The prefetch has not answered: Enter waits for the lookup.
    api.clear();
    act(&mut t, &api, Action::Confirm);
    assert_eq!(api.calls(), vec![Call::Presence("nmap".to_owned())]);
    assert!(form(&t).waiting);
    // Typing is ignored while it waits.
    type_in(&mut t, &api, "zz");
    assert_eq!(form(&t).target.text(), "192.0.2.0/24 app.test");
    let reqs = presence_reply(&mut t, &api, present());
    assert!(t.modal.is_none(), "the form gives way to the confirm");
    let d = dialogs(&reqs)[0];
    assert_eq!(d.title, "Run nmap: Quick (top 1000)?");
    assert_eq!(
        d.message[0],
        "/usr/bin/nmap -sV -T4 --top-ports 1000 -oX - 192.0.2.0/24 app.test"
    );
    assert_eq!(d.exact.first(), Some(&0));
    // UX §15.26 #4: the command lists the targets; no second list.
    assert_eq!(d.message.last().unwrap(), "Every target is in scope");
    assert!(!d.destructive);
    assert!(d.review, "confirmable only when shown in full");
    // Confirmed: queued with no override, the hand-off toast names it.
    api.clear();
    let reqs = answer(&mut t, &api, d, true);
    assert_eq!(
        api.calls(),
        vec![Call::ScanSubmit(
            "nmap.scan.quick".to_owned(),
            "/usr/bin/nmap -sV -T4 --top-ports 1000 -oX - 192.0.2.0/24 app.test".to_owned(),
            false
        )]
    );
    assert!(
        toasts(&reqs)[0].starts_with("Queued nmap: Quick")
            || toasts(&reqs)[0].starts_with("Queued nmap"),
        "{:?}",
        toasts(&reqs)
    );
    // A refused submission says why.
    let request = api.next.get();
    let reqs = notice(
        &mut t,
        &api,
        EngineNotice::Jobs {
            request,
            result: Err("scope changed".to_owned()),
        },
    );
    assert_eq!(toasts(&reqs), ["Not queued · scope changed"]);
}

#[test]
fn an_out_of_scope_target_needs_the_recorded_override() {
    let api = Fake::default();
    let mut t = services(&api, lab_scope());
    t.scans.nmap = Nmap::Present(PathBuf::from(NMAP));
    act(&mut t, &api, Action::Target(TargetCmd::ServicesScan));
    if let Some(Modal::Scan(f)) = t.modal.as_mut() {
        f.target = crate::tools::recast::input::LineInput::new("203.0.113.5");
        f.profile = 2;
    }
    let reqs = act(&mut t, &api, Action::Confirm);
    let d = dialogs(&reqs)[0];
    assert_eq!(d.title, "Run nmap: Scripts + versions?");
    assert_eq!(d.message[0], "/usr/bin/nmap -sC -sV -oX - 203.0.113.5");
    assert!(d.destructive && !d.accelerators);
    assert_eq!(d.selected, Button::Cancel);
    assert!(
        d.message
            .last()
            .unwrap()
            .starts_with("Not in scope: 203.0.113.5"),
        "{d:?}"
    );
    // No: nothing queued.
    api.clear();
    answer(&mut t, &api, d, false);
    assert!(api.calls().is_empty());
    // Yes: queued with the override.
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::ServicesScan));
    assert!(dialogs(&reqs).is_empty());
    if let Some(Modal::Scan(f)) = t.modal.as_mut() {
        f.target = crate::tools::recast::input::LineInput::new("203.0.113.5");
    }
    let reqs = act(&mut t, &api, Action::Confirm);
    api.clear();
    answer(&mut t, &api, dialogs(&reqs)[0], true);
    assert!(matches!(
        api.calls().as_slice(),
        [Call::ScanSubmit(_, _, true)]
    ));
}

#[test]
fn a_missing_nmap_gives_the_usual_install_dialog() {
    let api = Fake::default();
    let mut t = services(&api, lab_scope());
    act(&mut t, &api, Action::Target(TargetCmd::ServicesScan));
    presence_reply(
        &mut t,
        &api,
        Availability::Missing {
            hint: "sudo apt install nmap  (Fedora: sudo dnf install nmap)".to_owned(),
        },
    );
    assert_eq!(
        t.scans.nmap,
        Nmap::Missing("sudo apt install nmap  (Fedora: sudo dnf install nmap)".to_owned())
    );
    let reqs = act(&mut t, &api, Action::Confirm);
    assert!(t.modal.is_none());
    let d = dialogs(&reqs)[0];
    assert_eq!(d.title, "nmap is not installed");
    assert_eq!(d.confirm, "Copy command");
    // Copy puts the install command on the clipboard.
    let reqs = answer(&mut t, &api, d, true);
    assert!(
        reqs.iter().any(|r| matches!(
            r,
            AppRequest::Copy { text, .. } if text == "sudo apt install nmap"
        )),
        "{reqs:?}"
    );
    // nmap is looked up again, so installing it is noticed.
    assert!(api.calls().contains(&Call::Presence("nmap".to_owned())));
}

#[test]
fn the_udp_profile_warns_without_root() {
    let api = Fake::default();
    let mut t = services(&api, lab_scope());
    t.scans.nmap = Nmap::Present(PathBuf::from(NMAP));
    act(&mut t, &api, Action::Target(TargetCmd::ServicesScan));
    act(&mut t, &api, Action::Target(TargetCmd::ScanProfile(3)));
    let reqs = act(&mut t, &api, Action::Confirm);
    let d = dialogs(&reqs)[0];
    assert_eq!(d.title, "Run nmap: UDP top 100 (root)?");
    assert!(d.message[0].contains("-sU --top-ports 100 -oX -"), "{d:?}");
    let warned = d.message.iter().any(|m| m == scan::ROOT_WARNING);
    assert_eq!(warned, !hexe_core::actions::running_as_root());
    if warned {
        assert_eq!(
            d.warn.map(usize::from).and_then(|i| d.message.get(i)),
            Some(&scan::ROOT_WARNING.to_owned())
        );
    }
}

// ---- Rescan host ▸ --------------------------------------------------------------------------

fn select_host(t: &mut Target, id: i64) {
    let i = t
        .services
        .rows()
        .iter()
        .position(|r| {
            r.key == crate::tools::target::services::Key::Host(hexe_core::assets::HostId(id))
        })
        .unwrap();
    t.services.select(i);
}

fn rescan(m: &crate::menu::Menu) -> &crate::menu::Submenu {
    m.entries()
        .iter()
        .find_map(|e| match e {
            Entry::Submenu(s) if s.label == scan::RESCAN => Some(s),
            _ => None,
        })
        .expect("Rescan host ▸ in the host menu")
}

#[test]
fn the_host_menu_rescans_the_host_with_each_profile() {
    let api = Fake::default();
    let mut t = services(&api, lab_scope());
    select_host(&mut t, 1);
    let m = t.context_menu(&MenuTarget::Keyboard).unwrap();
    let sub = rescan(&m);
    let rows: Vec<(String, Option<&str>)> = sub
        .entries
        .iter()
        .map(|e| match e {
            Entry::Item(i) => (i.label.clone(), i.tag),
            _ => panic!("{e:?}"),
        })
        .collect();
    let want: Vec<(String, Option<&str>)> = SCAN_PROFILES
        .iter()
        .map(|p| (p.name.to_owned(), Some(p.shown)))
        .collect();
    assert_eq!(rows, want);
    t.scans.nmap = Nmap::Present(PathBuf::from(NMAP));
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::RescanHost(1)));
    let d = dialogs(&reqs)[0];
    assert_eq!(d.message[0], "/usr/bin/nmap -p- -sV -T4 -oX - 192.0.2.10");
    // A host without an address is scanned by its name.
    select_host(&mut t, 3);
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::RescanHost(0)));
    let d = dialogs(&reqs)[0];
    assert!(d.message[0].ends_with("-oX - internal.example"), "{d:?}");
    // Out of scope there: the override confirm.
    assert!(d.destructive);
}

#[test]
fn rescan_rows_say_when_nmap_is_missing_and_still_explain() {
    let api = Fake::default();
    let mut t = services(&api, lab_scope());
    t.scans.nmap = Nmap::Missing("brew install nmap".to_owned());
    select_host(&mut t, 2);
    let m = t.context_menu(&MenuTarget::Keyboard).unwrap();
    let sub = rescan(&m);
    assert!(sub
        .entries
        .iter()
        .all(|e| e.reason() == Some("not installed")));
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::RescanHost(0)));
    assert_eq!(dialogs(&reqs)[0].title, "nmap is not installed");
    // An excluded host: a toast, nothing asked.
    let excluded = Scope::new().exclude(rule("192.0.2.20"));
    let mut t = services(&api, excluded);
    t.scans.nmap = Nmap::Present(PathBuf::from(NMAP));
    select_host(&mut t, 2);
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::RescanHost(0)));
    assert!(dialogs(&reqs).is_empty());
    assert_eq!(toasts(&reqs), ["192.0.2.20 is excluded from scope"]);
}

#[test]
fn the_view_menu_and_the_palette_offer_scan_with_nmap() {
    let api = Fake::default();
    let mut t = Target {
        view: View::Services,
        ..Target::default()
    };
    let m = t.context_menu(&MenuTarget::Keyboard).unwrap();
    assert_eq!(m.entries()[0].label(), "Scan with nmap…");
    assert!(TargetCmd::all().contains(&TargetCmd::ServicesScan));
    assert_eq!(TargetCmd::ServicesScan.meta().0, "target.services.scan");
    // From the Site map view it switches to Services.
    t.view = View::SiteMap;
    act(&mut t, &api, Action::Target(TargetCmd::ServicesScan));
    assert_eq!(t.view, View::Services);
    assert!(matches!(t.modal, Some(Modal::Scan(_))));
}

// ---- the real app: keys, mouse, snapshots ---------------------------------------------------

fn empty_app(w: u16, h: u16) -> App {
    let mut app = app_with(
        Target {
            view: View::Services,
            ..Target::default()
        },
        w,
        h,
    );
    app.settle();
    app
}

#[test]
fn the_empty_state_has_both_buttons_and_n_opens_the_form() {
    // ST0.b: classic-only, delete with the classic shell (Services view; the lens draws Map › surface, map.md §1)
    for (w, h) in [(80, 24), (200, 60)] {
        let mut app = empty_app(w, h);
        app.classic();
        let screen = app.screen();
        // The two buttons are the way to act; the old text lines that
        // repeated them are gone (L1/L4).
        assert!(!screen.contains("Scan with nmap · n"), "{screen}");
        assert!(!screen.contains("Or run nmap from Tools"), "{screen}");
        assert!(!screen.contains("hosts land here"), "{screen}");
        assert!(
            screen.contains("[ Scan with nmap… ]  [ Import scan… ]"),
            "{screen}"
        );
        assert_screen!(app, "target_l9_empty");
        app.keys("n");
        assert!(app.screen().contains(scan::NO_INCLUDE), "{}", app.screen());
        assert_screen!(app, "target_l9_scan_form");
        app.keys("esc");
        // The button opens it too.
        let (x, y) = app.find_text("[ Scan with nmap… ]");
        app.click(x + 2, y);
        assert!(app.screen().contains("Scan with nmap"), "{}", app.screen());
        assert!(app.screen().contains("-sC -sV"), "{}", app.screen());
        // A click on a profile row picks it; Cancel closes the form.
        let (px, py) = app.find_text("All TCP ports");
        app.click(px, py);
        assert!(app.screen().contains("▸ All TCP ports"), "{}", app.screen());
        let (cx, cy) = app.find_text("[ Cancel ]");
        app.click(cx + 2, cy);
        assert!(!app.screen().contains("[ Review ]"), "{}", app.screen());
    }
    // A narrow pane stacks the buttons.
    let mut app = empty_app(60, 16);
    app.classic();
    let screen = app.screen();
    assert!(screen.contains("[ Scan with nmap… ]"), "{screen}");
    assert!(screen.contains("[ Import scan… ]"), "{screen}");
}

/// QA-370: while the Scan with nmap… form is open, the empty state behind
/// it must derive its hints from the Services view's own bindings, not the
/// form's context (which read `(unbound)`). `render_tree` and the detail
/// pane use [`base_chain`], which ignores the modal, unlike `pane_chain`.
#[test]
fn the_empty_state_behind_the_form_keeps_the_view_bindings() {
    use crate::keymap::Context;
    use crate::tools::ToolView;
    let api = Fake::default();
    let mut t = services(&api, Scope::new());
    act(&mut t, &api, Action::Target(TargetCmd::ServicesScan));
    assert!(matches!(t.modal, Some(Modal::Scan(_))));
    // Keys route to the form: `pane_chain` reports the modal's context.
    assert_eq!(
        t.pane_chain(crate::tools::target::SVC_TREE),
        vec![Context::TextInput, Context::Target]
    );
    // The hints are derived from the view's own chain instead, where the
    // Services actions (scan, import) are bound, so no hint reads
    // `(unbound)`.
    let chain = crate::tools::target::base_chain(&t, crate::tools::target::SVC_TREE);
    assert!(chain.contains(&Context::Services), "{chain:?}");
    assert!(!chain.contains(&Context::TextInput), "{chain:?}");
    // The screen behind the form shows no unresolved binding.
    let mut app = empty_app(300, 80);
    app.keys("n");
    assert!(!app.screen().contains("(unbound)"), "{}", app.screen());
}

fn lab_app(w: u16, h: u16) -> App {
    let api = Fake::default();
    let mut t = services(&api, lab_scope());
    t.scans.nmap = Nmap::Present(PathBuf::from(NMAP));
    let mut app = app_with(t, w, h);
    app.settle();
    app
}

#[test]
fn snapshots_the_form_and_the_confirm() {
    for (w, h) in [(80, 24), (200, 60)] {
        let mut app = lab_app(w, h);
        app.keys("n");
        app.keys("down down");
        assert_screen!(app, "target_l9_scan_form_scope");
        app.keys("enter");
        let screen = app.screen();
        assert!(screen.contains("Run nmap: Scripts + versions?"), "{screen}");
        assert!(screen.contains("-sC -sV -oX -"), "{screen}");
        assert_screen!(app, "target_l9_confirm");
        app.keys("esc");
        assert!(!app.screen().contains("Run nmap"), "{}", app.screen());
    }
}

#[test]
fn snapshots_the_rescan_menu() {
    // ST0.b: classic-only, delete with the classic shell (Services view; the lens draws Map › surface, map.md §1)
    for (w, h) in [(80, 24), (200, 60)] {
        let mut app = lab_app(w, h);
        app.classic();
        let (x, y) = app.find_text("192.0.2.10");
        app.click(x, y);
        app.right_click(x, y);
        let (rx, ry) = app.find_text("Rescan host");
        app.click(rx + 1, ry);
        let screen = app.screen();
        assert!(screen.contains("-sV -T4 --top-ports 1000"), "{screen}");
        assert!(screen.contains("UDP top 100 (root)"), "{screen}");
        assert_screen!(app, "target_l9_rescan_menu");
    }
}

// ---- L9 review fixes ---------------------------------------------------------------

fn review_typed(t: &mut Target, api: &Fake, typed: &str, profile: usize) -> Vec<AppRequest> {
    act(t, api, Action::Target(TargetCmd::ServicesScan));
    if let Some(Modal::Scan(f)) = t.modal.as_mut() {
        f.target = crate::tools::recast::input::LineInput::new(typed);
        f.profile = profile;
    }
    act(t, api, Action::Confirm)
}

/// QA-310: a path-only include names no host, so a typed `0.0.0.0/0` (or
/// any address or name) is out of scope in the scan form.
#[test]
fn a_path_only_include_does_not_put_typed_targets_in_scope() {
    let api = Fake::default();
    let path_only = ScopeRule {
        path: "/app".parse().unwrap(),
        ..ScopeRule::default()
    };
    let mut t = services(
        &api,
        Scope::new().include(rule("app.test")).include(path_only),
    );
    t.scans.nmap = Nmap::Present(PathBuf::from(NMAP));
    for typed in ["0.0.0.0/0", "::/0", "8.8.8.8", "evil.example"] {
        let reqs = review_typed(&mut t, &api, typed, 0);
        let d = dialogs(&reqs)[0];
        assert!(d.destructive, "{typed}");
        assert_eq!(d.selected, Button::Cancel);
        assert_eq!(
            d.message.last().unwrap(),
            &format!("Not in scope: {typed} · runs only if you confirm (recorded)")
        );
    }
}

/// QA-312: a large range says how many addresses, more so for a slow
/// profile; QA-313: a port-limited include is named.
#[test]
fn the_confirm_warns_about_large_ranges_and_limited_includes() {
    let api = Fake::default();
    let mut port = rule("10.0.0.1");
    port.port = "443".parse().unwrap();
    let scope = Scope::new()
        .include(rule("10.0.0.0/8"))
        .include(port.clone());
    let mut t = services(&api, scope);
    t.scans.nmap = Nmap::Present(PathBuf::from(NMAP));
    let reqs = review_typed(&mut t, &api, "10.0.0.0/8", 1);
    let d = dialogs(&reqs)[0];
    let warn = d
        .warn
        .map(usize::from)
        .and_then(|i| d.message.get(i))
        .unwrap();
    assert!(
        warn.starts_with(
            "! Large scan: 10.0.0.0/8 · 16 777 216 addresses · All TCP ports probes many ports"
        ),
        "{warn}"
    );
    // QA-CQ1-2: in scope, and still never one Enter away.
    assert_eq!(d.message.last().unwrap(), "Every target is in scope");
    assert_eq!(d.selected, crate::dialog::Button::Cancel);
    assert!(!d.accelerators, "no letter runs a wide range");
    assert_eq!(d.keys, "Tab then Enter runs it · Esc cancels");
    assert_eq!(
        d.clone().handle(&Action::Confirm),
        crate::dialog::Outcome::Cancelled
    );
    let small = review_typed(&mut t, &api, "10.0.0.0/24", 0);
    assert_eq!(dialogs(&small)[0].warn, None, "256 addresses: no warning");
    assert_eq!(
        dialogs(&small)[0].selected,
        crate::dialog::Button::Confirm,
        "a small in-scope range keeps Enter"
    );
    // Only the port-limited include names 10.0.0.1.
    let api = Fake::default();
    let mut t = services(&api, Scope::new().include(port));
    t.scans.nmap = Nmap::Present(PathBuf::from(NMAP));
    let reqs = review_typed(&mut t, &api, "10.0.0.1", 1);
    let d = dialogs(&reqs)[0];
    let warn = d
        .warn
        .map(usize::from)
        .and_then(|i| d.message.get(i))
        .unwrap();
    assert_eq!(
        warn,
        "! 10.0.0.1: the include is limited to port 443 · this profile scans more"
    );
}

/// QA-314: an IPv4 prefix over 32 is refused in the form.
#[test]
fn an_ipv4_prefix_over_32_is_refused() {
    let api = Fake::default();
    let mut t = services(&api, lab_scope());
    t.scans.nmap = Nmap::Present(PathBuf::from(NMAP));
    let reqs = review_typed(&mut t, &api, "10.0.0.1/33", 0);
    assert!(dialogs(&reqs).is_empty());
    let why = form(&t).error.clone().unwrap_or_default();
    assert!(why.contains("at most 32"), "{why}");
}

/// QA-371: a pasted target list too long for the field is cut, and the
/// review says so plainly instead of refusing the cut-off address as an
/// invalid target.
#[test]
fn an_overlong_pasted_target_list_is_reported_not_mis_validated() {
    let api = Fake::default();
    let mut t = services(&api, lab_scope());
    t.scans.nmap = Nmap::Present(PathBuf::from(NMAP));
    act(&mut t, &api, Action::Target(TargetCmd::ServicesScan));
    if let Some(Modal::Scan(f)) = t.modal.as_mut() {
        let mut li = crate::tools::recast::input::LineInput::new("");
        // Far more than the field's cap, so the last address is cut.
        li.handle(&Action::Paste("10.0.0.1 ".repeat(600)));
        assert!(li.truncated());
        f.target = li;
    }
    let reqs = act(&mut t, &api, Action::Confirm);
    assert!(dialogs(&reqs).is_empty(), "nothing is queued");
    let why = form(&t).error.clone().unwrap_or_default();
    assert!(why.contains("too long"), "{why}");
    assert!(!why.contains("Invalid target"), "{why}");
}

/// UX §15.26 #2: Tab moves the keys between the field and the list;
/// typing only reaches the field while it has them.
#[test]
fn tab_moves_focus_between_the_target_and_the_profiles() {
    let api = Fake::default();
    let mut t = services(&api, Scope::new());
    act(&mut t, &api, Action::Target(TargetCmd::ServicesScan));
    assert_eq!(form(&t).focus, scan::ScanFocus::Target);
    act(&mut t, &api, Action::FocusNext);
    assert_eq!(form(&t).focus, scan::ScanFocus::Profiles);
    type_in(&mut t, &api, "abc");
    assert_eq!(form(&t).target.text(), "");
    act(
        &mut t,
        &api,
        Action::Key(KeyChord::new(Mods::NONE, Key::Down)),
    );
    assert_eq!(form(&t).profile, 1);
    act(&mut t, &api, Action::FocusPrev);
    type_in(&mut t, &api, "a.test");
    assert_eq!(form(&t).target.text(), "a.test");
    // A click on a profile gives the list the keys.
    act(&mut t, &api, Action::Target(TargetCmd::ScanProfile(2)));
    assert_eq!(form(&t).focus, scan::ScanFocus::Profiles);
}
