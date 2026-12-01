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
