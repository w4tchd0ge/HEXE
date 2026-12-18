//! QA regressions for the prompt line (AP6 step 8): what is sent is what
//! is shown.

use crate::app::Overlay;
use crate::engine::apprentice::{ApprenticeSnapshot, DriverState, DriverView};
use crate::testkit::App;

fn ready() -> ApprenticeSnapshot {
    ApprenticeSnapshot {
        running: true,
        addr: Some("127.0.0.1:8072".parse().expect("addr")),
        driver: DriverView {
            state: DriverState::Ready,
            endpoint_label: Some("127.0.0.1:11434".into()),
            model: Some("qwen".into()),
            ..DriverView::default()
        },
        ..ApprenticeSnapshot::default()
    }
}

/// QA-1821: a long request path (attacker-chosen traffic) must not push the
/// attached selection or node off the `about` line: everything `ask_with`
/// sends is named on screen at every width.
#[test]
fn a_long_request_path_never_hides_the_attached_selection() {
    let path = format!("/{}", "a".repeat(400));
    for (w, h) in [(60, 16), (80, 24), (120, 40), (160, 45)] {
        let mut app = App::sized(w, h);
        app.state.set_apprentice_snapshot(ready());
        app.keys("ctrl+shift+a");
        assert!(matches!(app.state.overlay, Some(Overlay::Apprentice(_))));
        app.state.apprentice.about = crate::apprentice::About {
            request: Some((23, format!("POST {path}"))),
            node: Some(("cookie:sid".into(), "cookie sid".into())),
            selection: Some((b"-3".to_vec(), "secretpick".into())),
            node_in_selection: false,
        };
        app.state.dirty = true;
        app.settle();
        let screen = app.screen();
        let line = screen
            .lines()
            .find(|l| l.contains("about  #23"))
            .unwrap_or_else(|| panic!("{w}×{h}: no about line:\n{screen}"));
        assert!(line.contains("selection secretpick"), "{w}×{h}: {line}");
        assert!(line.contains("cookie sid"), "{w}×{h}: {line}");
    }
}

/// UX-02-03 (ux-loop iter 2): under the lens shell `^G go to`, `^P palette`
/// and `Space menu` are a fixed cluster: the same cells at each width in the
/// initial state, beside a toast, beside the progress indicator and with
/// the Apprentice window open; a click on the palette cell never halts the
/// Apprentice (F-MC-02), and `halt` is the window's `[ Halt ]` button.
#[test]
fn the_anchor_cluster_never_moves_and_never_halts() {
    use crate::action::Action;
    use crate::hit::HitTarget;
    use crate::shell::quick_menu::ShellCmd;
    use crate::toast::ToastLevel;
    use crate::tools::AppRequest;
    let anchors = |app: &App| -> Vec<(u16, u16)> {
        let (_, h) = app.size();
        [
            Action::Shell(ShellCmd::GoMenu),
            Action::CommandPalette,
            Action::Shell(ShellCmd::SpaceMenu),
        ]
        .iter()
        .map(|want| {
            app.hits()
                .regions()
                .iter()
                .rev()
                .find(|(r, t)| r.y == h - 1 && matches!(t, HitTarget::Button(a) if **a == *want))
                .map_or((0, 0), |(r, _)| (r.x, r.width))
        })
        .collect()
    };
    for (w, h) in [(80, 24), (100, 30), (120, 40), (160, 45)] {
        let mut app = App::sized(w, h);
        app.lens();
        app.state.set_apprentice_snapshot(ready());
        app.state.dirty = true;
        app.settle();
        // QA-2757 (ST0 ruling): below 100 columns `^G go to` gives way to
        // the pane's own hints where that shows more of them, so there
        // `^P palette` and the menu are the fixed anchors (their cells
        // never move); from 100 all three are.
        let fixed = |v: Vec<(u16, u16)>| -> Vec<(u16, u16)> {
            v.into_iter().skip(usize::from(w < 100)).collect()
        };
        let first = anchors(&app);
        assert!(
            fixed(first.clone()).iter().take(2).all(|(_, w)| *w > 0),
            "{w}x{h}: {first:?}"
        );
        app.request(AppRequest::Toast("Saved".into(), ToastLevel::Info));
        app.settle();
        assert_eq!(
            fixed(anchors(&app)),
            fixed(first.clone()),
            "{w}x{h}: beside a toast"
        );
        app.state.toast = None;
        app.state.progress = Some("Recording the example session…".into());
        app.state.dirty = true;
        app.settle();
        assert_eq!(
            fixed(anchors(&app)),
            fixed(first.clone()),
            "{w}x{h}: beside progress"
        );
        app.state.progress = None;
        app.keys("ctrl+shift+a");
        assert!(matches!(app.state.overlay, Some(Overlay::Apprentice(_))));
        assert_eq!(
            fixed(anchors(&app)),
            fixed(first.clone()),
            "{w}x{h}: the window open"
        );
        // The palette cell opens the palette, never halts.
        let (x, _) = first[1];
        app.click(x, h - 1);
        assert!(app.state.apprentice_snapshot.running, "{w}x{h}: not halted");
        assert!(
            !app.actions()
                .contains(&Action::Apprentice(crate::apprentice::ApprenticeCmd::Halt)),
            "{w}x{h}"
        );
        // The status line's `halt` is text; the button is in the window.
        let halts: Vec<_> = app
            .hits()
            .regions()
            .iter()
            .filter(|(_, t)| {
                matches!(t, HitTarget::Button(a)
                    if **a == Action::Apprentice(crate::apprentice::ApprenticeCmd::Halt))
            })
            .map(|(r, _)| r.y)
            .collect();
        assert!(halts.iter().all(|y| *y != h - 1), "{w}x{h}: {halts:?}");
    }
}
