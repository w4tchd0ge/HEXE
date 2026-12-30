//! UA1 (MAP-01): under the lens shell, opening a service's discovered
//! URLs draws the URL table (head, chips, rows, marks) in place of the
//! tree or the card at 80×24, 120×40 and 200×60; `Esc` gives the tree
//! back with the service row selected.

use hexe_core::assets::DiscoveredUrl;

use super::super::super::services::Results;
use super::*;

/// `/backup` (200) found on `shop.acme.test:443` (service 3).
fn backup() -> DiscoveredUrl {
    DiscoveredUrl {
        described: Vec::new(),
        import_id: None,
        id: 1,
        service_id: ServiceId(3),
        url: "https://shop.acme.test/backup".to_owned(),
        status: Some(200),
        length: Some(512),
        words: Some(40),
        lines: Some(9),
        content_type: Some("text/html".to_owned()),
        redirect: None,
        job_id: None,
        first_seen: at(30),
        last_seen: at(30),
    }
}

/// Mocks 9–12's Target on `443 https`, its URLs loaded.
fn on_https() -> Target {
    let mut t = mock_target();
    t.services.set_results(
        ServiceId(3),
        Results {
            urls: vec![backup()],
            ..Results::default()
        },
    );
    select(&mut t, "443 https");
    assert_eq!(t.view, View::Services);
    t
}

#[test]
fn discovered_urls_are_drawn_at_every_check_size() {
    for (w, h) in [(80, 24), (120, 40), (200, 60)] {
        let mut a = lens_app(on_https(), w, h);
        a.act(Action::Target(TargetCmd::UrlsOpen));
        a.settle();
        let screen = a.screen();
        assert!(screen.contains("/backup"), "{w}x{h}\n{screen}");
        for chip in ["2xx", "3xx", "401/403", "5xx", "new"] {
            assert!(screen.contains(chip), "{w}x{h} {chip}\n{screen}");
        }
        // UA2: the table takes the tree's place at every width (at 200
        // the classic Services tree never shows beside it).
        assert!(!screen.contains("Services · "), "{w}x{h}\n{screen}");
        // UA2 fix round: the lens's own words in the crumb, and the way
        // back stays in the footer at every size.
        assert!(
            screen.contains("Map › 192.0.2.10:443 › URLs"),
            "{w}x{h}\n{screen}"
        );
        assert!(!screen.contains("Services ›"), "{w}x{h}\n{screen}");
        let footer = screen.lines().last().unwrap_or_default();
        assert!(footer.contains("Esc back"), "{w}x{h}\n{footer}");
        assert_screen!(a, "map_urls_ua1");
        // Space marks the row.
        a.keys("space");
        a.settle();
        assert!(a.screen().contains("1 marked"), "{w}x{h}\n{}", a.screen());
        // Esc: the tree again, on the service row.
        a.keys("esc");
        a.settle();
        let screen = a.screen();
        assert!(!screen.contains("1 marked"), "{w}x{h}\n{screen}");
        assert!(screen.contains("• visited"), "{w}x{h}\n{screen}");
        assert_eq!(
            a.chain().first(),
            Some(&crate::keymap::Context::MapTree),
            "{w}x{h}"
        );
        let t = a.state.tools[ToolId::Target.index()]
            .as_any()
            .and_then(|t| t.downcast_ref::<Target>())
            .expect("the Target tool");
        assert_eq!(
            t.surface.selected_row().map(|r| r.label.as_str()),
            Some("443 https")
        );
    }
}
