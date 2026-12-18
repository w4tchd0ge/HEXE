//! Playtest J1 under the lens shell: `map.remove` on a host, a service or
//! a path asks first (what goes, how many children, that the captured
//! traffic stays), removes through the engine on confirm, and
//! `map.restore` is the one undo. By keyboard, mouse, menu and palette.

use std::time::Instant;

use hexe_core::assets::{Removal, RemoveTarget};

use super::super::super::remove::{
    COMES_BACK, MENU_GROUP, MENU_REMOVE, MENU_RESTORE, NOTHING_TO_RESTORE, RESTORE_NOTE,
    TRAFFIC_STAYS,
};
use super::super::super::tests::{Call, Fake};
use super::*;
use crate::engine::assets::AssetsReply;
use crate::engine::EngineNotice;
use crate::menu::Entry;
use crate::tools::{AppRequest, ToolCx};

fn run(t: &mut Target, api: Option<&Fake>, cmd: TargetCmd) -> Vec<AppRequest> {
    let mut cx = ToolCx::at(None, Instant::now());
    let _ = t.handle_with(
        &Action::Target(cmd),
        api.map(|a| a as &dyn super::super::super::TargetApi),
        &mut cx,
    );
    cx.take_requests()
}

fn dialogs(reqs: &[AppRequest]) -> Vec<crate::dialog::Dialog> {
    reqs.iter()
        .filter_map(|r| match r {
            AppRequest::Confirm(d) => Some((**d).clone()),
            _ => None,
        })
        .collect()
}

fn toasts(reqs: &[AppRequest]) -> Vec<String> {
    reqs.iter()
        .filter_map(|r| match r {
            AppRequest::Toast(t, _) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

/// Confirms (or cancels) the dialog `d`.
fn answer(t: &mut Target, api: &Fake, d: &crate::dialog::Dialog, yes: bool) -> Vec<AppRequest> {
    let mut cx = ToolCx::at(None, Instant::now());
    t.on_dialog_with_checked(d.id, yes, false, Some(api), &mut cx);
    cx.take_requests()
}

/// The engine's answer to request `request`.
fn reply(t: &mut Target, api: &Fake, request: u64, r: Result<AssetsReply, String>) -> Vec<String> {
    let mut cx = ToolCx::at(None, Instant::now());
    t.on_notice(
        &EngineNotice::Assets { request, result: r },
        Some(api),
        &mut cx,
    );
    toasts(&cx.take_requests())
}

fn removes(api: &Fake) -> Vec<Vec<RemoveTarget>> {
    api.calls()
        .into_iter()
        .filter_map(|c| match c {
            Call::AssetsRemove(t) => Some(t),
            _ => None,
        })
        .collect()
}

fn dialog_open(a: &App) -> bool {
    matches!(a.state.overlay, Some(crate::app::Overlay::Dialog(_)))
}

fn menu_item(t: &Target, label: &str) -> Option<Option<&'static str>> {
    let m = t.surface_menu()?;
    m.entries().iter().find_map(|e| match e {
        Entry::Submenu(s) => s.entries.iter().find_map(|e| match e {
            Entry::Item(i) if Entry::label(e) == label => Some(i.disabled),
            _ => None,
        }),
        _ => None,
    })
}

/// A host: the dialog names its services and paths and says what stays;
/// confirming asks the engine with the host's asset id and every name its
/// traffic uses; the answer rereads the hosts and the map.
#[test]
fn a_host_is_removed_after_the_dialog_named_what_goes() {
    let api = Fake::default();
    let mut t = mock_target();
    select(&mut t, "shop.acme.test");
    let ds = dialogs(&run(&mut t, Some(&api), TargetCmd::MapRemove));
    let [d] = ds.as_slice() else {
        panic!("one dialog: {ds:?}");
    };
    assert_eq!(d.title, "Remove host shop.acme.test?");
    assert!(
        d.message[0].starts_with("Goes with 4 services, ")
            && d.message[0].ends_with("paths and their scan results"),
        "{:?}",
        d.message
    );
    assert_eq!(
        &d.message[1..],
        [TRAFFIC_STAYS, COMES_BACK, RESTORE_NOTE].map(str::to_owned)
    );
    assert!(removes(&api).is_empty(), "nothing before the answer");
    // Cancel: nothing is asked.
    assert!(answer(&mut t, &api, d, false).is_empty());
    assert!(removes(&api).is_empty());
    // Again, confirmed.
    let ds = dialogs(&run(&mut t, Some(&api), TargetCmd::MapRemove));
    answer(&mut t, &api, &ds[0], true);
    let asked = removes(&api);
    let [RemoveTarget::Host { asset, names }] = asked[0].as_slice() else {
        panic!("{asked:?}");
    };
    assert_eq!(*asset, Some(HostId(1)));
    for n in ["shop.acme.test", "192.0.2.10"] {
        assert!(names.iter().any(|x| x == n), "{n}: {names:?}");
    }
    // The answer: a toast naming what went, the hosts and the map reread,
    // Restore offered.
    assert_eq!(menu_item(&t, MENU_RESTORE), Some(Some(NOTHING_TO_RESTORE)));
    api.clear();
    let took = Removal {
        hosts: 1,
        services: 4,
        urls: 2,
        facts: 0,
        rules: 2,
    };
    let said = reply(&mut t, &api, api.next.get(), Ok(AssetsReply::Removed(took)));
    assert_eq!(
        said,
        ["Removed shop.acme.test · 1 host, 4 services, 2 found URLs · Restore last removal undoes it"]
    );
    let calls = api.calls();
    for want in [Call::AssetsHosts, Call::AssetsServices, Call::Rebuild] {
        assert!(calls.contains(&want), "{want:?}: {calls:?}");
    }
    assert_eq!(menu_item(&t, MENU_RESTORE), Some(None));
}

/// The one undo: Restore asks the engine, says what came back and is
/// spent; with nothing removed it says so and asks nothing.
#[test]
fn restore_puts_the_last_removal_back_once() {
    let api = Fake::default();
    let mut t = mock_target();
    assert_eq!(
        toasts(&run(&mut t, Some(&api), TargetCmd::MapRestore)),
        ["Nothing to restore · nothing was removed"]
    );
    assert!(!api.calls().contains(&Call::AssetsRestore));
    select(&mut t, "22 ssh");
    let ds = dialogs(&run(&mut t, Some(&api), TargetCmd::MapRemove));
    assert_eq!(ds[0].title, "Remove service 22 ssh of shop.acme.test?");
    answer(&mut t, &api, &ds[0], true);
    let asked = removes(&api);
    assert!(
        matches!(
            asked[0].as_slice(),
            [RemoveTarget::Service {
                asset: Some(ServiceId(1)),
                port: 22,
                ..
            }]
        ),
        "{asked:?}"
    );
    let took = Removal {
        services: 1,
        rules: 2,
        ..Removal::default()
    };
    reply(&mut t, &api, api.next.get(), Ok(AssetsReply::Removed(took)));
    api.clear();
    assert!(run(&mut t, Some(&api), TargetCmd::MapRestore).is_empty());
    assert!(api.calls().contains(&Call::AssetsRestore));
    api.clear();
    let said = reply(
        &mut t,
        &api,
        api.next.get(),
        Ok(AssetsReply::Restored(Some(took))),
    );
    assert_eq!(said, ["Restored the last removal · 1 service"]);
    assert_eq!(menu_item(&t, MENU_RESTORE), Some(Some(NOTHING_TO_RESTORE)));
    // A refused restore says why and is spent too.
    select(&mut t, "22 ssh");
    let ds = dialogs(&run(&mut t, Some(&api), TargetCmd::MapRemove));
    answer(&mut t, &api, &ds[0], true);
    reply(&mut t, &api, api.next.get(), Ok(AssetsReply::Removed(took)));
    run(&mut t, Some(&api), TargetCmd::MapRestore);
    let said = reply(
        &mut t,
        &api,
        api.next.get(),
        Err("cannot restore · some of it came back since it was removed".to_owned()),
    );
    assert_eq!(
        said,
        ["Not restored · cannot restore · some of it came back since it was removed"]
    );
}

/// A path: it goes with what is below it, under every name of its host;
/// a traffic-only host has no asset id; a removal that found nothing
/// offers no undo.
#[test]
fn a_path_and_a_traffic_only_host_name_their_rules() {
    let api = Fake::default();
    let mut t = mock_target();
    select(&mut t, "/api/v1");
    let ds = dialogs(&run(&mut t, Some(&api), TargetCmd::MapRemove));
    assert_eq!(ds[0].title, "Remove /api/v1 from the Map?");
    assert!(
        ds[0].message[0].starts_with("Goes with the ") && ds[0].message[0].ends_with("below it"),
        "{:?}",
        ds[0].message
    );
    answer(&mut t, &api, &ds[0], true);
    let asked = removes(&api);
    let [RemoveTarget::Path {
        names,
        port,
        path,
        subtree,
    }] = asked[0].as_slice()
    else {
        panic!("{asked:?}");
    };
    assert_eq!((*port, path.as_str(), *subtree), (443, "/api/v1", true));
    assert!(names.iter().any(|n| n == "shop.acme.test"), "{names:?}");
    let said = reply(
        &mut t,
        &api,
        api.next.get(),
        Ok(AssetsReply::Removed(Removal::default())),
    );
    assert_eq!(said, ["Nothing to remove · /api/v1 is already gone"]);
    assert_eq!(menu_item(&t, MENU_RESTORE), Some(Some(NOTHING_TO_RESTORE)));
    // The CDN was only seen in traffic.
    api.clear();
    select(&mut t, "cdn.acme.test");
    let ds = dialogs(&run(&mut t, Some(&api), TargetCmd::MapRemove));
    assert!(
        ds[0].message[0].starts_with("Goes with 1 service and ")
            && !ds[0].message[0].contains("scans"),
        "{:?}",
        ds[0].message
    );
    answer(&mut t, &api, &ds[0], true);
    let asked = removes(&api);
    assert!(
        matches!(asked[0].as_slice(), [RemoveTarget::Host { asset: None, names }] if names == &["cdn.acme.test".to_owned()]),
        "{asked:?}"
    );
    // An engine error is said, and offers no undo.
    let said = reply(
        &mut t,
        &api,
        api.next.get(),
        Err("assets are not available".into()),
    );
    assert_eq!(said, ["Not removed · assets are not available"]);
}

/// The dialog by keyboard and mouse, and the menu row; both actions are
/// in the palette and carry no default chord.
#[test]
fn the_dialog_opens_from_the_menu_and_answers_by_keys_and_mouse() {
    for (w, h) in [(80, 24), (160, 45)] {
        let mut t = mock_target();
        select(&mut t, "shop.acme.test");
        let mut a = lens_app(t, w, h);
        a.act(Action::Target(TargetCmd::MapRemove));
        a.settle();
        assert!(dialog_open(&a), "{}", a.screen());
        let screen = a.screen();
        assert!(screen.contains("Remove host shop.acme.test?"), "{screen}");
        assert!(
            screen.contains("Captured traffic stays in Traffic"),
            "{screen}"
        );
        assert_screen!(a, "map_remove_host");
        // Mouse: Cancel keeps it.
        let (x, y) = a.find_text("[ Cancel ]");
        a.click(x, y);
        a.settle();
        assert!(!dialog_open(&a));
        // Keyboard: Esc keeps it, Enter is on Cancel (the safe default).
        a.act(Action::Target(TargetCmd::MapRemove));
        a.settle();
        a.keys("enter");
        assert!(!dialog_open(&a), "Enter is Cancel");
        a.act(Action::Target(TargetCmd::MapRemove));
        a.settle();
        a.keys("esc");
        assert!(!dialog_open(&a));
        // The row's menu has both rows; a click on Remove opens the dialog.
        let (x, y) = a.find_text("shop.acme.test");
        a.right_click(x, y);
        a.settle();
        let (mx, my) = a.find_text(MENU_GROUP);
        a.click(mx, my);
        a.settle();
        let (mx, my) = a.find_text(MENU_REMOVE);
        a.click(mx, my);
        a.settle();
        assert!(dialog_open(&a), "{}", a.screen());
        // Mouse: Remove answers it (without a project it says so).
        let (x, y) = a.find_text("[ Remove ]");
        a.click(x, y);
        a.settle();
        assert!(!dialog_open(&a));
        assert!(
            a.screen().contains("Not removed · no projec"),
            "{}",
            a.screen()
        );
    }
    let a = lens_app(mock_target(), 120, 40);
    let keymap = crate::keymap::Keymap::defaults().unwrap();
    for cmd in [TargetCmd::MapRemove, TargetCmd::MapRestore] {
        let action = Action::Target(cmd);
        assert!(Action::all().contains(&action), "{cmd:?}");
        assert!(
            keymap.bindings_for(&action, &a.chain()).is_empty(),
            "{cmd:?}: no default chord"
        );
    }
}

/// A row that is no host, service or path removes nothing.
#[test]
fn nothing_selected_removes_nothing() {
    let api = Fake::default();
    let mut t = empty_target();
    let reqs = run(&mut t, Some(&api), TargetCmd::MapRemove);
    assert!(dialogs(&reqs).is_empty());
    assert_eq!(toasts(&reqs), ["Select a host, service or path first"]);
}

fn stored(us: i64, host: &str, rules: u64) -> hexe_core::assets::StoredRemoval {
    hexe_core::assets::StoredRemoval {
        removed_us: us,
        rules,
        first: hexe_core::assets::RemovedRule {
            host: Some(host.to_owned()),
            port: None,
            path: None,
            subtree: false,
            cut: 9,
        },
    }
}

/// Playtest J1/J2 (QA): removals outlive the session, so "Restore removed
/// entries…" lists the stored ones (what, how many more, when) and lifts
/// one or all; the answer rereads the map.
#[test]
fn stored_removals_are_listed_and_lifted_one_or_all() {
    let api = Fake::default();
    let mut t = mock_target();
    assert!(run(&mut t, Some(&api), TargetCmd::MapRestoreRemoved).is_empty());
    assert!(api.calls().contains(&Call::AssetsRemovals));
    // Nothing stored: said.
    let id = t.listing_removals.unwrap_or_default();
    let said = reply(&mut t, &api, id, Ok(AssetsReply::Removals(vec![])));
    assert_eq!(said, ["Nothing to restore · no removal is stored"]);
    // Two stored: a menu of them, newest first, then Restore all.
    run(&mut t, Some(&api), TargetCmd::MapRestoreRemoved);
    let list = vec![
        stored(1_765_000_000_000_000, "shop.acme.test", 3),
        stored(1_764_000_000_000_000, "evil\u{1b}[2J.test", 1),
    ];
    let mut cx = ToolCx::at(None, Instant::now());
    t.on_notice(
        &EngineNotice::Assets {
            request: t.listing_removals.unwrap_or_default(),
            result: Ok(AssetsReply::Removals(list)),
        },
        Some(&api),
        &mut cx,
    );
    let rows: Vec<Entry> = cx
        .take_requests()
        .into_iter()
        .find_map(|r| match r {
            AppRequest::OpenMenu(rows) => Some(rows),
            _ => None,
        })
        .expect("a menu of the removals");
    let labels: Vec<String> = rows.iter().map(|e| Entry::label(e).to_owned()).collect();
    assert_eq!(labels.len(), 4, "{labels:?}");
    assert!(
        labels[0].starts_with("shop.acme.test +2 · 2025-12-"),
        "{labels:?}"
    );
    assert!(!labels[1].contains('\u{1b}'), "escaped: {labels:?}");
    assert_eq!(labels[3], "Restore all · 4 rules");
    // Lift one: the engine is asked for that one, the map is read again.
    api.clear();
    run(
        &mut t,
        Some(&api),
        TargetCmd::MapLiftRemoval(Some(1_764_000_000_000_000)),
    );
    assert!(api
        .calls()
        .contains(&Call::AssetsLift(Some(1_764_000_000_000_000))));
    let id = t.lifting.unwrap_or_default();
    let said = reply(&mut t, &api, id, Ok(AssetsReply::Lifted(1)));
    assert_eq!(
        said,
        ["Restored · 1 rule lifted · the captured traffic shows again"]
    );
    // All.
    api.clear();
    run(&mut t, Some(&api), TargetCmd::MapLiftRemoval(None));
    assert!(api.calls().contains(&Call::AssetsLift(None)));
    let id = t.lifting.unwrap_or_default();
    let said = reply(&mut t, &api, id, Ok(AssetsReply::Lifted(0)));
    assert_eq!(said, ["Nothing to restore · it was lifted already"]);
}

/// The list by mouse and by keyboard in the real app, from the Map's menu
/// row and the palette (unbound).
#[test]
fn restore_removed_entries_is_reachable_by_menu_palette_keys_and_mouse() {
    let mut t = mock_target();
    select(&mut t, "shop.acme.test");
    assert_eq!(
        menu_item(&t, super::super::super::remove::MENU_RESTORE_REMOVED),
        Some(None),
        "an enabled row in Remove from the Map"
    );
    let mut a = lens_app(t, 80, 24);
    // Without a project it says so.
    a.act(Action::Target(TargetCmd::MapRestoreRemoved));
    a.settle();
    assert!(a.screen().contains("no project is open"), "{}", a.screen());
    // The list (as the engine's answer opens it): a click on a row runs it.
    let rows = Target::removals_menu(&[stored(1_765_000_000_000_000, "shop.acme.test", 1)]);
    a.request(AppRequest::OpenMenu(rows.clone()));
    a.settle();
    let (x, y) = a.find_text("Restore all · 1 rule");
    a.click(x, y);
    a.settle();
    assert!(
        a.screen().contains("Not restored · no project is open"),
        "{}",
        a.screen()
    );
    // By keyboard: the first row is lit, Enter runs it.
    a.request(AppRequest::OpenMenu(rows));
    a.settle();
    assert!(
        a.screen().contains("shop.acme.test · 2025-12-"),
        "{}",
        a.screen()
    );
    a.keys("enter");
    a.settle();
    assert!(a.screen().contains("Not restored · no project is open"));
    // Listed in the palette, with no default chord.
    let keymap = crate::keymap::Keymap::defaults().unwrap();
    let action = Action::Target(TargetCmd::MapRestoreRemoved);
    assert!(Action::all().contains(&action));
    assert!(keymap.bindings_for(&action, &a.chain()).is_empty());
}
