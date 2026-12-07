//! ux-loop iteration 2 (UX-02-03): toasts that name a place are links,
//! stale toasts go when what they describe ends, progress is an indicator.

use crate::action::Action;
use crate::engine::{EngineNotice, ScanUpdate};
use crate::hit::HitTarget;
use crate::testkit::App;
use crate::toast::ToastLevel;
use crate::tools::{AppRequest, ToolId};

/// `Created F-1 · <key> goes there` opens Findings in one click.
#[test]
fn a_toast_that_names_a_place_is_a_link() {
    for (w, h) in [(80, 24), (120, 40)] {
        let mut app = App::sized(w, h);
        app.lens();
        app.request(AppRequest::ToastWithKeys(
            "Created F-1 · {findings.show} goes there".into(),
            ToastLevel::Success,
        ));
        app.settle();
        assert!(app.toast().starts_with("Created F-1"), "{}", app.toast());
        let link = Action::from_id("findings.show").unwrap_or_else(|| panic!("no action"));
        let (x, y) = app.find(|t| matches!(t, HitTarget::Button(a) if **a == link));
        // UX-03-01: a link that just appeared settles first.
        app.tick(700);
        app.click(x, y);
        assert_eq!(app.active(), ToolId::Findings, "{w}x{h}");
    }
}

/// `Scanning…` goes when its scan ends; a lens change drops a stale toast.
#[test]
fn stale_toasts_go_when_their_event_ends() {
    let mut app = App::sized(120, 40);
    app.lens();
    app.request(AppRequest::Toast(
        "Scanning… · Ctrl+Shift+S watches results".into(),
        ToastLevel::Info,
    ));
    app.settle();
    assert!(app.toast().starts_with("Scanning"));
    app.notice(EngineNotice::Scan {
        scan: 1,
        update: ScanUpdate::Rejected("out of scope".into()),
    });
    app.settle();
    assert!(!app.toast().starts_with("Scanning"), "{}", app.toast());
    app.request(AppRequest::Toast(
        "Read-only message".into(),
        ToastLevel::Info,
    ));
    app.settle();
    app.act(Action::GoLens(crate::shell::lens::Lens::Findings));
    app.settle();
    assert!(
        !app.toast().contains("Read-only message"),
        "{}",
        app.toast()
    );
}

/// Progress is a muted indicator on the left, not a toast: the hints stay.
#[test]
fn progress_is_an_indicator_not_a_toast() {
    let mut app = App::sized(120, 40);
    app.lens();
    app.state.progress = Some("Recording the example session…".into());
    app.state.dirty = true;
    app.settle();
    let screen = app.screen();
    let last = screen.lines().last().unwrap_or_default().to_owned();
    assert!(last.contains("Recording the example session…"), "{last}");
    assert!(last.contains("go to") && last.contains("palette"), "{last}");
    assert!(app.state.toast.is_none());
}

/// UX-03-01 (replaces UX-02-03's give-way): a long toast is ellipsized
/// beside the whole anchor cluster; `^G go to`, `^P palette` and `Space
/// menu` all stay.
#[test]
fn a_long_toast_is_cut_and_every_anchor_stays() {
    for (w, h) in [(80, 24), (100, 30)] {
        let mut app = App::sized(w, h);
        app.lens();
        let text = "config.toml loads again · applied";
        app.request(AppRequest::Toast(text.into(), ToastLevel::Info));
        app.settle();
        let screen = app.screen();
        let last = screen.lines().last().unwrap_or_default();
        assert!(last.contains("config.toml"), "{w}: {last}");
        assert!(last.contains("go to"), "{w}: {last}");
        assert!(last.contains("palette"), "{w}: {last}");
        assert!(last.contains("menu"), "{w}: {last}");
    }
}
