//! Text captures and a frame-time report for the lens shell at the three
//! review sizes. Not a regression test: it asserts nothing about content
//! and is ignored by default. Run it by hand:
//!
//! ```text
//! HEXE_CAPTURE_DIR=/some/dir cargo test -p hexe-tui lens_shell_captures \
//!     -- --ignored --nocapture
//! ```
//!
//! It writes one `<view>_<w>x<h>.txt` per view and size into that
//! directory (plus `findings_menu_<w>x<h>.txt`, Traffic with the findings
//! menu open, where the menu exists), and `frame-times.txt` with the median
//! time of one `ui::render` call (the call the event loop makes) per view
//! and size.

use std::sync::Arc;
use std::time::{Duration, Instant};

use ratatui::backend::TestBackend;
use ratatui::Terminal;

use super::stats_bar::TestFeed;
use crate::action::Action;
use crate::testkit::App;
use crate::tools::ToolId;

/// The review sizes.
const SIZES: [(u16, u16); 3] = [(80, 24), (120, 40), (200, 60)];

/// Frames drawn before timing starts.
const WARMUP: usize = 20;

/// Frames timed per view and size.
const FRAMES: usize = 300;

/// The views captured: a file stem and the tool shown.
const VIEWS: [(&str, ToolId); 4] = [
    ("traffic", ToolId::Proxy),
    ("recast", ToolId::Recast),
    ("ritual", ToolId::Ritual),
    ("scanner", ToolId::Scanner),
];

/// The lens shell at `w`x`h` showing `tool`, with the stats bar filled the
/// way a running session fills it: project `acme-shop`, 182 MB resident and
/// six one-second samples of a traffic ramp ending at 1.2 Mb/s.
fn shown(tool: ToolId, w: u16, h: u16) -> App {
    let mut app = App::sized(w, h);
    app.lens();
    let feed = Arc::new(TestFeed::default());
    set(&feed.resident, Some(182_000_000));
    app.state.stats.feed = Some(feed.clone());
    app.state.project.name = "acme-shop".into();
    app.tick(0);
    app.state.stats_arm();
    let mut total = 0u64;
    for step in [0u64, 20_000, 60_000, 150_000, 150_000, 150_000] {
        total += step;
        set(&feed.bytes, (total, 0));
        app.tick(1000);
    }
    app.act(Action::SelectTab(tool.tab()));
    app.state.dirty = true;
    app.settle();
    app
}

/// Stores `value` in one of the test feed's cells.
fn set<T>(cell: &std::sync::Mutex<T>, value: T) {
    *cell
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = value;
}

/// Median time of one `ui::render` of `app`'s state at its size.
fn median_frame(app: &App) -> Duration {
    let (w, h) = app.size();
    let mut term = match Terminal::new(TestBackend::new(w, h)) {
        Ok(t) => t,
        Err(e) => panic!("test terminal: {e}"),
    };
    let mut times = Vec::with_capacity(FRAMES);
    for i in 0..WARMUP + FRAMES {
        let start = Instant::now();
        if let Err(e) = term.draw(|f| {
            let _ = crate::ui::render(&app.state, f);
        }) {
            panic!("draw: {e}");
        }
        if i >= WARMUP {
            times.push(start.elapsed());
        }
    }
    times.sort();
    times[times.len() / 2]
}

#[test]
#[ignore = "writes captures and timings; run by hand with HEXE_CAPTURE_DIR set"]
fn lens_shell_captures() {
    let Some(dir) = std::env::var_os("HEXE_CAPTURE_DIR") else {
        panic!("set HEXE_CAPTURE_DIR to the directory the captures go to");
    };
    let dir = std::path::PathBuf::from(dir);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        panic!("{}: {e}", dir.display());
    }
    let mut report = String::new();
    for (stem, tool) in VIEWS {
        for (w, h) in SIZES {
            let app = shown(tool, w, h);
            let file = dir.join(format!("{stem}_{w}x{h}.txt"));
            if let Err(e) = std::fs::write(&file, app.screen()) {
                panic!("{}: {e}", file.display());
            }
            let median = median_frame(&app);
            report.push_str(&format!(
                "{stem:<8} {w:>3}x{h:<2}  median {:>7.1} us over {FRAMES} frames\n",
                median.as_secs_f64() * 1e6
            ));
        }
    }
    for (w, h) in SIZES {
        let mut app = shown(ToolId::Proxy, w, h);
        app.act(Action::Shell(
            crate::shell::quick_menu::ShellCmd::FindingsMenu,
        ));
        app.settle();
        let file = dir.join(format!("findings_menu_{w}x{h}.txt"));
        if let Err(e) = std::fs::write(&file, app.screen()) {
            panic!("{}: {e}", file.display());
        }
        let median = median_frame(&app);
        report.push_str(&format!(
            "{:<8} {w:>3}x{h:<2}  median {:>7.1} us over {FRAMES} frames\n",
            "menu",
            median.as_secs_f64() * 1e6
        ));
    }
    print!("{report}");
    let file = dir.join("frame-times.txt");
    if let Err(e) = std::fs::write(&file, &report) {
        panic!("{}: {e}", file.display());
    }
}
