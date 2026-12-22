//! Playtest H1 under the lens shell: once a scanned host has no open
//! port, the host list is two groups with counts, `Open Ports Identified`
//! and `No Open Ports Identified`; the second starts collapsed, both open
//! and close by keyboard and mouse, and the filter works through them.

use super::super::super::SURF_TREE;
use super::*;
use crate::tools::ToolView;

/// The mock plus two scanned hosts without an open port: one whose only
/// port is closed, one with no port at all.
fn swept_target() -> Target {
    let mut t = mock_target();
    let mut closed = service(8, 3, 23, "telnet", None, None);
    closed.state = "closed".to_owned();
    t.services.set_data(
        vec![
            host(1, "192.0.2.10", "shop.acme.test", HostnameSource::Cert),
            host(2, "192.0.2.20", "fs01.corp.acme.test", HostnameSource::Scan),
            host(3, "192.0.2.30", "quiet.acme.test", HostnameSource::Scan),
            host(4, "192.0.2.40", "silent.acme.test", HostnameSource::Scan),
        ],
        vec![
            service(1, 1, 22, "ssh", Some("OpenSSH"), Some("9.7p1")),
            service(2, 1, 80, "http", Some("nginx"), None),
            service(3, 1, 443, "https", Some("nginx"), Some("1.24.0")),
            service(4, 1, 8080, "http", Some("Jetty"), Some("11")),
            service(5, 2, 445, "smb", Some("Windows Server 2016"), None),
            service(6, 2, 3389, "rdp", None, None),
            service(7, 2, 5985, "winrm", None, None),
            closed,
        ],
    );
    t.surface_refresh();
    t
}

fn group(t: &Target, g: HostGroup) -> &Row {
    t.surface
        .rows()
        .iter()
        .find(|r| r.kind == RowKind::Group(g))
        .unwrap_or_else(|| panic!("no {g:?} header: {:?}", labels(t)))
}

fn has(t: &Target, label: &str) -> bool {
    t.surface.rows().iter().any(|r| r.label == label)
}

/// No scanned host without an open port: the list is as it always was.
#[test]
fn one_group_draws_no_header() {
    let t = mock_target();
    assert!(!t
        .surface
        .rows()
        .iter()
        .any(|r| matches!(r.kind, RowKind::Group(_))));
}

/// Two groups with their counts; the hosts without an open port are
/// collapsed until asked for, and the state survives a rebuild.
#[test]
fn hosts_without_an_open_port_are_a_collapsed_group() {
    let mut t = swept_target();
    let open = group(&t, HostGroup::Open);
    assert_eq!(
        (open.label.as_str(), open.detail.as_str(), open.expanded),
        ("Open Ports Identified", "3 hosts", true)
    );
    let quiet = group(&t, HostGroup::NoOpen);
    assert_eq!(
        (quiet.label.as_str(), quiet.detail.as_str(), quiet.expanded),
        ("No Open Ports Identified", "2 hosts", false)
    );
    assert!(has(&t, "shop.acme.test") && has(&t, "fs01.corp.acme.test"));
    assert!(!has(&t, "quiet.acme.test") && !has(&t, "silent.acme.test"));
    // The headers come first and last: the open group's hosts between.
    let ls = labels(&t);
    assert_eq!(
        ls.first().map(String::as_str),
        Some("Open Ports Identified")
    );
    assert_eq!(
        ls.last().map(String::as_str),
        Some("No Open Ports Identified")
    );
    // Keyboard: Right opens the group, Left closes it.
    select(&mut t, "No Open Ports Identified");
    t.command_for_test(TargetCmd::Expand);
    assert!(has(&t, "quiet.acme.test") && has(&t, "silent.acme.test"));
    assert!(group(&t, HostGroup::NoOpen).expanded);
    // Remembered over a rebuild.
    t.surface_refresh();
    assert!(has(&t, "quiet.acme.test"));
    t.command_for_test(TargetCmd::Collapse);
    assert!(!has(&t, "quiet.acme.test"));
    // The open group closes too, and stays closed.
    select(&mut t, "Open Ports Identified");
    t.command_for_test(TargetCmd::Collapse);
    assert!(!has(&t, "shop.acme.test"));
    assert_eq!(group(&t, HostGroup::Open).detail, "3 hosts");
    t.surface_refresh();
    assert!(!has(&t, "shop.acme.test"));
}

/// The filter works through the groups: a match in the collapsed group
/// shows it open, and a group with no match draws no header.
#[test]
fn the_filter_opens_the_group_of_a_match() {
    let mut t = swept_target();
    t.tree.filter.text = "quiet".into();
    t.surface_refresh();
    assert!(has(&t, "quiet.acme.test"), "{:?}", labels(&t));
    assert!(!has(&t, "silent.acme.test"));
    let g = group(&t, HostGroup::NoOpen);
    assert_eq!((g.detail.as_str(), g.expanded), ("1 host", true));
    assert!(!t
        .surface
        .rows()
        .iter()
        .any(|r| r.kind == RowKind::Group(HostGroup::Open)));
}

/// A header is no host: it has no card, removes nothing, and its menu
/// opens or closes it.
#[test]
fn a_header_only_opens_and_closes() {
    let mut t = swept_target();
    select(&mut t, "No Open Ports Identified");
    let m = t.surface_menu().expect("a menu");
    let labels: Vec<&str> = m.entries().iter().map(crate::menu::Entry::label).collect();
    assert_eq!(labels, ["Expand group"]);
    assert!(t.remove_plan().is_err());
}

/// QA-2976: Enter on a group header folds or unfolds it, as its arrow
/// click and its menu row do; it never opens an (empty) card.
#[test]
fn enter_on_a_header_toggles_it_and_opens_no_card() {
    let mut t = swept_target();
    select(&mut t, "No Open Ports Identified");
    let mut cx = crate::tools::ToolCx::default();
    // Enter opens the collapsed group, the tree keeps the keys.
    t.handle(&Action::Confirm, &mut cx);
    assert!(has(&t, "quiet.acme.test"), "{:?}", labels(&t));
    assert!(group(&t, HostGroup::NoOpen).expanded);
    assert!(!t.surface.card_open, "no card over the body");
    assert_eq!(t.surface_panes.focus(), SURF_TREE);
    // Enter again folds it; still no card.
    t.handle(&Action::Confirm, &mut cx);
    assert!(!has(&t, "quiet.acme.test"), "{:?}", labels(&t));
    assert!(!group(&t, HostGroup::NoOpen).expanded);
    assert!(!t.surface.card_open);
    assert_eq!(t.surface_panes.focus(), SURF_TREE);
}

/// On screen at 80×24 and 160×45; the arrow and a double click toggle.
#[test]
fn the_groups_by_mouse_and_on_screen() {
    for (w, h) in [(80, 24), (160, 45)] {
        let mut t = swept_target();
        // The first host folded, so both headers are on screen at 80×24.
        select(&mut t, "shop.acme.test");
        t.command_for_test(TargetCmd::Collapse);
        let mut a = lens_app(t, w, h);
        a.settle();
        let screen = a.screen();
        assert!(screen.contains("▼ Open Ports Identified"), "{screen}");
        assert!(screen.contains("▶ No Open Ports Identified"), "{screen}");
        assert!(!screen.contains("quiet.acme.test"), "{screen}");
        // Mouse: the arrow opens the group.
        let (x, y) = a.find_text("▶ No Open Ports Identified");
        a.click(x, y);
        a.settle();
        let screen = a.screen();
        assert!(screen.contains("▼ No Open Ports Identified"), "{screen}");
        assert!(screen.contains("quiet.acme.test"), "{screen}");
        assert!(screen.contains("silent.acme.test"), "{screen}");
        assert_screen!(a, "map_host_groups");
        // A double click on the header closes it again.
        let (x, y) = a.find_text("▼ No Open Ports Identified");
        a.dbl(x + 4, y);
        a.settle();
        assert!(!a.screen().contains("quiet.acme.test"), "{}", a.screen());
        // QA H1: the collapsed header keeps its count, and the status line
        // names the key that opens or closes the selected header.
        let screen = a.screen();
        // (On the hosts page the count stands in the page's count column.)
        let line = screen
            .lines()
            .find(|l| l.contains("▶ No Open Ports Identified"))
            .unwrap_or_default();
        assert!(
            line.contains("Identified  2 hosts") || (w >= 100 && line.contains(" 2 │")),
            "{screen}"
        );
        assert!(screen.contains("expand group"), "{screen}");
        a.act(crate::action::Action::Target(TargetCmd::Expand));
        a.settle();
        assert!(a.screen().contains("collapse group"), "{}", a.screen());
    }
}
