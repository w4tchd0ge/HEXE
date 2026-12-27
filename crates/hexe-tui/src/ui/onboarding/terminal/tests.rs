//! Q9: "Your terminal" through the real input path (keyboard and mouse),
//! its snapshots at 80×24 and 60×16 in colour, 16 colours and none, the
//! first-start order after the statement, the existing-user path,
//! `terminal.choose` and the write into `config.toml`.

use std::ffi::OsString;

use super::*;
use crate::app::Overlay;
use crate::onboarding::terminal::Focus;
use crate::terminal::profile::{MultiplexerSetting, Snapshot, TerminalSetting};
use crate::testkit::App;
use crate::theme::Depth;

fn env(vars: &[(&str, &str)]) -> Snapshot {
    let vars: Vec<(String, OsString)> = vars
        .iter()
        .map(|(k, v)| ((*k).to_owned(), OsString::from(*v)))
        .collect();
    Snapshot::from_lookup(|n| vars.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone()))
}

fn app_in(w: u16, h: u16, vars: &[(&str, &str)]) -> App {
    let mut app = App::sized(w, h);
    app.state.terminal.env = env(vars);
    app.state.dirty = true;
    app.settle();
    app
}

fn choice(app: &App) -> &TerminalChoice {
    match &app.state.overlay {
        Some(Overlay::Terminal(t)) => t,
        other => panic!("no terminal step: {other:?}"),
    }
}

/// The first start: the statement acknowledged, the step up.
fn first_start(w: u16, h: u16, vars: &[(&str, &str)]) -> App {
    let mut app = app_in(w, h, vars);
    app.state.chain_before_setup = true;
    app.state.start_walkthrough(true);
    app.settle();
    app.keys("enter");
    app
}

const KITTY_TMUX: &[(&str, &str)] = &[
    ("TERM", "tmux-256color"),
    ("TMUX", "/tmp/tmux-1000/default,1,0"),
    ("KITTY_WINDOW_ID", "1"),
];

#[cfg(target_os = "linux")]
#[test]
fn snapshots_at_80x24_and_60x16_in_colour_16_and_none() {
    for (w, h) in [(80, 24), (60, 16)] {
        let mut app = first_start(w, h, KITTY_TMUX);
        insta::assert_snapshot!(format!("terminal_step_{w}x{h}"), app.screen());
        for (tag, depth) in [("16", Depth::C16), ("none", Depth::None)] {
            insta::assert_snapshot!(
                format!("terminal_step_{w}x{h}_styled_{tag}"),
                app.styled_at(depth)
            );
        }
        insta::assert_snapshot!(format!("terminal_step_{w}x{h}_styled"), app.styled());
    }
    // Nothing detected: Other preselected, the could-not-tell line.
    let app = first_start(80, 24, &[]);
    insta::assert_snapshot!("terminal_step_other_80x24", app.screen());
    // Scrolled at 60×16: both cues in the border, the hints shortened to
    // fit beside them.
    let mut app = first_start(60, 16, KITTY_TMUX);
    app.keys("down down down down down down down");
    let screen = app.screen();
    assert!(screen.contains("↑ 3 above"), "{screen}");
    assert!(screen.contains("↓ 5 more"), "{screen}");
    insta::assert_snapshot!("terminal_step_scrolled_60x16", screen);
    // A reopen (terminal.choose): `Use auto`, `Esc close`, no first start.
    let mut app = app_in(80, 24, KITTY_TMUX);
    app.act(Action::Terminal(TermCmd::Choose));
    insta::assert_snapshot!("terminal_step_reopen_80x24", app.screen());
}

/// The intro says why the step is there at every size (one muted line at
/// least at 60×16), with the live Esc key; Other has its own copy.
#[test]
fn the_step_explains_itself_at_every_size() {
    let app = first_start(80, 24, KITTY_TMUX);
    let screen = app.screen();
    assert!(
        screen.contains("HEXE thinks this is kitty. Is that right? This only picks which"),
        "{screen}"
    );
    assert!(screen.contains("Esc keeps auto."), "{screen}");
    assert!(!screen.contains("Settings"), "{screen}");
    let app = first_start(60, 16, KITTY_TMUX);
    let screen = app.screen();
    assert!(
        screen.contains("HEXE thinks this is kitty. Is that right?"),
        "{screen}"
    );
    assert!(screen.contains("pictures to show first."), "{screen}");
    let app = first_start(80, 24, &[]);
    let screen = app.screen();
    assert!(
        screen
            .contains("HEXE could not tell which terminal this is. Pick yours, or choose Other if"),
        "{screen}"
    );
    assert!(screen.contains("(best guess)"), "{screen}");
    // The Esc sentence reads the live key: unbound, it is left out.
    let t = choice(&app);
    let with = intro_parts(t, Some("Ctrl+G"));
    let kitty = first_start(80, 24, KITTY_TMUX);
    let t = choice(&kitty);
    assert_eq!(
        intro_parts(t, Some("Ctrl+G")).last().map(String::as_str),
        Some("Ctrl+G keeps auto.")
    );
    assert_eq!(intro_parts(t, None).len(), 2);
    assert_eq!(with.len(), 2, "Other has no Esc sentence");
}

/// No line of the step is cut inside a word at any width from 60 to 200
/// (QA: `ta…`, `col…` at 60×16), with each multiplexer ticked.
#[test]
fn no_word_is_cut_at_any_width() {
    let envs: [&[(&str, &str)]; 4] = [
        KITTY_TMUX,
        &[("ZELLIJ", "0"), ("TERM", "linux")],
        &[("STY", "1.pts"), ("TERM_PROGRAM", "WezTerm")],
        &[],
    ];
    for vars in envs {
        // QA-1884: every odd width from 60 to 80 too.
        for w in (60..=200)
            .step_by(7)
            .chain((61..=79).step_by(2))
            .chain([60, 80, 81, 200])
        {
            for h in [16, 24] {
                let mut app = first_start(w, h, vars);
                for _ in 0..2 {
                    // The lens filter placeholder (`/ filter…`) is no cut word.
                    let screen = app.screen().replace("filter…", "filter ");
                    let lines: Vec<&str> = screen.lines().collect();
                    // The dialog's rows (the status line is the shell's).
                    for line in lines.iter().take(lines.len().saturating_sub(1)) {
                        let mut prev = ' ';
                        for c in line.chars() {
                            assert!(
                                !(c == '…' && prev.is_alphanumeric()),
                                "{w}x{h} {vars:?}: cut word in\n{screen}"
                            );
                            prev = c;
                        }
                    }
                    app.keys("end");
                }
            }
        }
    }
}

/// QA-1884: a terminal chosen by hand with nothing detected says HEXE could
/// not tell (never `HEXE detected Other`), whole words at 60..80 columns,
/// and below 60×16 the too-small screen stands in for the step.
#[test]
fn a_choice_without_a_detection_never_says_detected_other() {
    let reopened = |w: u16, h: u16| {
        let mut app = app_in(w, h, &[]);
        app.state.terminal.terminal = TerminalSetting::Fixed(TerminalId::Iterm2);
        app.act(Action::Terminal(TermCmd::Choose));
        app.settle();
        app
    };
    let app = reopened(80, 24);
    let parts = intro_parts(choice(&app), Some("Esc"));
    assert_eq!(
        parts,
        [
            "Set to iTerm2 (your choice).",
            "HEXE could not tell which terminal this is.",
            "Pick yours, or choose Other if it isn't listed.",
        ]
    );
    let screen = app.screen();
    assert!(!screen.contains("detected Other"), "{screen}");
    assert!(screen.contains("Set to iTerm2 (your choice)."), "{screen}");
    let line = app.state.terminal_note().line.unwrap_or_default();
    assert!(line.contains("HEXE could not tell"), "{line}");
    assert!(!line.contains("detected Other"), "{line}");
    for w in (60..=80).chain([100, 200]) {
        for h in [16, 24] {
            let app = reopened(w, h);
            // The lens filter placeholder (`/ filter…`) is no cut word.
            let screen = app.screen().replace("filter…", "filter ");
            assert!(!screen.contains("detected Other"), "{w}x{h}\n{screen}");
            let lines: Vec<&str> = screen.lines().collect();
            for line in lines.iter().take(lines.len().saturating_sub(1)) {
                let mut prev = ' ';
                for c in line.chars() {
                    assert!(
                        !(c == '…' && prev.is_alphanumeric()),
                        "{w}x{h}: cut word in\n{screen}"
                    );
                    prev = c;
                }
            }
        }
    }
    // Below the minimum: the too-small screen, the step kept behind it.
    for (w, h) in [(40, 12), (59, 16), (60, 15)] {
        let mut app = reopened(80, 24);
        app.resize(w, h);
        app.settle();
        let screen = app.screen();
        assert!(screen.contains("Terminal too small"), "{w}x{h}\n{screen}");
        assert!(!screen.contains("Your terminal"), "{w}x{h}\n{screen}");
        assert!(matches!(app.state.overlay, Some(Overlay::Terminal(_))));
        app.resize(80, 24);
        app.settle();
        assert!(app.screen().contains("Your terminal"), "{}", app.screen());
    }
}

/// Honest confidence (§6.3): the terminal's own variable is `detected`, a
/// `TERM`-only match a `guess`, Other a `best guess` with its evidence.
#[test]
fn the_mark_says_how_sure_it_is() {
    let app = first_start(80, 24, &[("TERM", "xterm-kitty")]);
    assert!(
        app.screen().contains("(guess · TERM=xterm-kitty)"),
        "{}",
        app.screen()
    );
    let app = first_start(80, 24, &[("WT_SESSION", "abc")]);
    assert!(app.screen().contains("(detected · WT_SESSION)"));
    let app = first_start(80, 24, &[("TERM_PROGRAM", "vscode")]);
    assert!(
        app.screen().contains("(best guess · TERM_PROGRAM=vscode)"),
        "{}",
        app.screen()
    );
    let app = first_start(80, 24, &[("TERM", "linux")]);
    assert!(app.screen().contains("(guess · TERM=linux)"));
    // A long hostile value is escaped and bounded on its row.
    let long = format!("x\u{1b}]1337;{}", "A".repeat(200));
    let app = first_start(80, 24, &[("TERM_PROGRAM", long.as_str())]);
    let screen = app.screen();
    assert!(!screen.contains('\u{1b}'), "{screen}");
    assert!(screen.lines().all(|l| l.chars().count() <= 80), "{screen}");
}

/// The multiplexer note is honest and sits on its own row (§6.3, QA).
#[test]
fn the_multiplexer_note_is_honest() {
    for (w, h) in [(80, 24), (60, 16)] {
        let app = first_start(w, h, KITTY_TMUX);
        let screen = app.screen();
        assert!(
            screen.contains("tmux may hide some keys and pictures"),
            "{screen}"
        );
        assert!(!screen.contains("prefix"), "{screen}");
    }
}

/// The dialog covers an 80-column screen edge to edge: no pane border
/// shows beside it (QA: `┌┃` at columns 0 and 79).
#[test]
fn the_backdrop_does_not_leak_beside_the_step() {
    let app = first_start(80, 24, KITTY_TMUX);
    let screen = app.screen();
    let lines: Vec<&str> = screen.lines().collect();
    for line in lines.iter().take(23).skip(1) {
        let first = line.chars().next().unwrap_or(' ');
        let last = line.chars().last().unwrap_or(' ');
        assert!("┏┃┗".contains(first), "{screen}");
        assert!("┓┃┛".contains(last), "{screen}");
    }
}

/// QA-1702: picking iTerm2 on a plain `xterm` (or the Linux console) never
/// turns on OSC 1337: no inline-picture bytes are ever encoded, and the app
/// says so once. With iTerm2's own variable present the pick is honoured.
#[test]
fn a_chosen_iterm2_without_evidence_sends_no_inline_pictures() {
    use crate::render_view::image::{encode, ImageKey};
    use hexe_core::render::{GraphicsProtocol, PixelPage};
    let page = PixelPage {
        id: 7,
        width: 2,
        height: 2,
        rgba: vec![255; 16],
        format: "PNG",
        source: (2, 2),
        text_not_drawn: false,
        page: None,
    };
    for term in ["xterm", "linux", "xterm-256color"] {
        let mut app = first_start(80, 24, &[("TERM", term)]);
        app.state.set_graphics(Some(Default::default()));
        app.act(Action::Terminal(TermCmd::Select(TerminalId::Iterm2)));
        app.act(Action::Terminal(TermCmd::Use));
        assert_eq!(
            app.state.terminal.terminal,
            TerminalSetting::Fixed(TerminalId::Iterm2)
        );
        let mode = app.state.image_cx().mode;
        assert_ne!(mode.protocol, GraphicsProtocol::Iterm2, "{term}");
        let e = encode(
            &page,
            &ImageKey {
                id: page.id,
                cols: 2,
                rows: 1,
                mode,
                crop: None,
                clip: None,
            },
        );
        let bytes = e.escape.unwrap_or_default();
        assert!(
            !bytes.windows(6).any(|w| w == b"\x1b]1337"),
            "{term}: OSC 1337 sent"
        );
        assert!(
            app.toast()
                .starts_with("Your terminal did not confirm iTerm2 pictures"),
            "{}",
            app.toast()
        );
        // Once per session.
        app.state.set_graphics(Some(Default::default()));
        app.state.toast = None;
        app.state.set_graphics(Some(Default::default()));
        assert!(app.state.toast.is_none());
    }
    // The terminal's own variable confirms it (WezTerm, iTerm2 chosen).
    let mut app = first_start(
        80,
        24,
        &[("TERM", "xterm-256color"), ("TERM_PROGRAM", "WezTerm")],
    );
    app.state.set_graphics(Some(Default::default()));
    app.act(Action::Terminal(TermCmd::Select(TerminalId::Iterm2)));
    app.act(Action::Terminal(TermCmd::Use));
    assert_eq!(
        app.state.terminal.terminal,
        TerminalSetting::Fixed(TerminalId::Iterm2)
    );
    assert_eq!(app.state.image_cx().mode.protocol, GraphicsProtocol::Iterm2);
    assert!(!app.toast().contains("did not confirm"), "{}", app.toast());
}

/// QA-1703: the step's wording follows how it was opened. A reopen while
/// `terminal_seen` is still false is not the first start.
#[test]
fn a_reopen_is_not_the_first_start() {
    let mut app = app_in(80, 24, KITTY_TMUX);
    assert!(!app.state.terminal_seen);
    app.act(Action::Terminal(TermCmd::Choose));
    let screen = app.screen();
    assert!(!screen.contains("first start"), "{screen}");
    assert!(screen.contains("[ Use auto ]"), "{screen}");
    assert!(!screen.contains("[ Skip ]"), "{screen}");
    assert!(screen.contains("Esc close"), "{screen}");
    let app = first_start(80, 24, KITTY_TMUX);
    let screen = app.screen();
    assert!(screen.contains("[ Skip ]"), "{screen}");
    assert!(screen.contains("Terminal │ first start"), "{screen}");
}

/// The status line names the step, not the tool beneath it, at every size:
/// `Terminal │ first start` at the first start (kept at 60×16), `Terminal`
/// and `Esc close` on a reopen; the keys come from the live keymap.
#[test]
fn the_status_line_names_the_step() {
    let last = |app: &App| app.screen().lines().last().unwrap_or_default().to_owned();
    for (w, h) in [(80, 24), (60, 16)] {
        let app = first_start(w, h, KITTY_TMUX);
        let line = last(&app);
        assert!(
            line.starts_with(" Terminal │ first start"),
            "{w}x{h}: {line}"
        );
        assert!(!line.contains("Proxy"), "{line}");
        assert!(line.trim_end().ends_with("Esc keep auto"), "{line}");
        let mut app = app_in(w, h, KITTY_TMUX);
        app.act(Action::Terminal(TermCmd::Choose));
        let line = last(&app);
        assert!(line.starts_with(" Terminal │"), "{w}x{h}: {line}");
        assert!(!line.contains("first start"), "{line}");
        assert!(line.trim_end().ends_with("Esc close"), "{line}");
    }
    // A rebound Cancel shows in the hint.
    let mut app = first_start(80, 24, KITTY_TMUX);
    let file = crate::keymap::KeymapFile::parse("[global]\n\"nav.cancel\" = \"f7\"\n");
    match file.map(|f| app.state.keymap.merge(&f)) {
        Ok(Ok(())) => {}
        other => panic!("{other:?}"),
    }
    app.state.dirty = true;
    app.settle();
    let line = last(&app);
    assert!(line.contains("F7 keep auto"), "{line}");
    assert!(!line.contains("Esc keep auto"), "{line}");
}

#[test]
fn the_step_follows_the_statement_and_resumes_the_walkthrough() {
    let mut app = first_start(80, 24, KITTY_TMUX);
    let t = choice(&app);
    assert!(t.first_start);
    assert_eq!(t.cursor, TerminalId::Kitty);
    assert_eq!(t.multiplexer, Some(Multiplexer::Tmux));
    let screen = app.screen();
    assert!(screen.contains("HEXE thinks this is kitty"), "{screen}");
    assert!(screen.contains("(detected · KITTY_WINDOW_ID"), "{screen}");
    assert!(screen.contains("[x] tmux"), "{screen}");
    assert!(screen.contains("Terminal │ first start"), "{screen}");
    // Live key names in the border and status line.
    assert!(screen.contains("Enter use"), "{screen}");
    assert!(screen.contains("Esc skip (auto)"), "{screen}");
    assert!(app.state.walkthrough_seen);
    // Enter accepts the detected row: only "seen", back to step 2.
    app.keys("enter");
    match &app.state.overlay {
        Some(Overlay::Walkthrough(w)) => {
            assert_eq!(w.step, crate::onboarding::Step::TrustCa)
        }
        other => panic!("{other:?}"),
    }
    assert!(app.state.terminal_seen);
    assert_eq!(app.state.terminal.terminal, TerminalSetting::Auto);
}

#[test]
fn esc_keeps_auto_and_the_step_never_returns() {
    let mut app = first_start(80, 24, KITTY_TMUX);
    app.keys("down down esc");
    assert!(matches!(app.state.overlay, Some(Overlay::Walkthrough(_))));
    assert!(app.state.terminal_seen);
    assert_eq!(app.state.terminal.terminal, TerminalSetting::Auto);
    assert_eq!(app.state.terminal.multiplexer, MultiplexerSetting::Auto);
    // A walkthrough reopened and acknowledged again does not ask.
    app.keys("esc");
    assert!(!app.state.terminal_step_due());
}

#[test]
fn keyboard_choice_applies_at_once() {
    let mut app = first_start(80, 24, KITTY_TMUX);
    // To xterm (row 11), untick tmux, use.
    app.keys("end up up");
    assert_eq!(choice(&app).cursor, TerminalId::Xterm);
    assert!(app.screen().contains("This sets: alternate keys first"));
    app.keys("tab enter");
    assert_eq!(choice(&app).multiplexer, None);
    assert_eq!(choice(&app).focus, Focus::Box(Multiplexer::Tmux));
    app.act(Action::Terminal(TermCmd::Use));
    assert_eq!(
        app.state.terminal.terminal,
        TerminalSetting::Fixed(TerminalId::Xterm)
    );
    assert_eq!(app.state.terminal.multiplexer, MultiplexerSetting::None);
    assert!(app.toast().contains("Terminal: xterm"), "{}", app.toast());
    // xterm's 256 colours, chosen, replace detection when [ui] color = auto.
    assert_eq!(app.state.theme.depth(), Depth::C256);
}

#[test]
fn the_mouse_selects_ticks_and_uses() {
    let mut app = first_start(80, 24, KITTY_TMUX);
    let (x, y) = app.find_text("Konsole");
    app.click(x, y);
    assert_eq!(choice(&app).cursor, TerminalId::Konsole);
    let (x, y) = app.find_text("[ ] zellij");
    app.click(x + 1, y);
    assert_eq!(choice(&app).multiplexer, Some(Multiplexer::Zellij));
    assert!(
        app.screen().contains("takes some Ctrl keys"),
        "{}",
        app.screen()
    );
    // A click outside does nothing.
    app.click(0, 23);
    assert!(matches!(app.state.overlay, Some(Overlay::Terminal(_))));
    // Double click uses a row.
    let (x, y) = app.find_text("foot");
    app.dbl(x, y);
    assert!(matches!(app.state.overlay, Some(Overlay::Walkthrough(_))));
    assert_eq!(
        app.state.terminal.terminal,
        TerminalSetting::Fixed(TerminalId::Foot)
    );
    assert_eq!(
        app.state.terminal.multiplexer,
        MultiplexerSetting::Fixed(Multiplexer::Zellij)
    );
    // Buttons fire on release.
    let mut app = first_start(80, 24, KITTY_TMUX);
    let (x, y) = app.find_text("[ Skip ]");
    app.press(x + 2, y);
    assert!(matches!(app.state.overlay, Some(Overlay::Terminal(_))));
    app.release(x + 2, y);
    assert!(app.state.terminal_seen);
    assert_eq!(app.state.terminal.terminal, TerminalSetting::Auto);
}

#[test]
fn a_small_terminal_scrolls_the_list_and_keeps_one_intro() {
    let mut app = first_start(60, 16, &[("TERM", "linux")]);
    let screen = app.screen();
    assert!(
        screen.contains("HEXE thinks this is Linux console"),
        "{screen}"
    );
    assert!(screen.contains("↓"), "{screen}");
    assert!(screen.contains("▸ Linux console"), "{screen}");
    assert!(screen.contains("above"), "{screen}");
    assert!(screen.contains("[ Use this ]"), "{screen}");
    assert!(screen.contains("Also inside"), "{screen}");
    app.keys("home");
    assert!(app.screen().contains("▸ kitty"));
}

/// QA: resizing to nothing and back while the step is open never panics,
/// keeps the question (and its cursor), and the keys still work after.
#[test]
fn resizing_to_tiny_and_back_keeps_the_step() {
    let mut app = first_start(80, 24, KITTY_TMUX);
    app.keys("down");
    let cursor = choice(&app).cursor;
    for (w, h) in [
        (1, 1),
        (0, 0),
        (12, 4),
        (30, 6),
        (200, 3),
        (3, 60),
        (60, 16),
    ] {
        app.resize(w, h);
        app.settle();
        assert_eq!(choice(&app).cursor, cursor, "{w}x{h}");
    }
    app.resize(80, 24);
    app.settle();
    assert!(app.screen().contains("[ Use this ]"), "{}", app.screen());
    app.keys("down");
    assert_ne!(choice(&app).cursor, cursor);
    app.keys("esc");
    assert!(app.state.terminal_seen);
    assert_eq!(app.state.terminal.terminal, TerminalSetting::Auto);
}

#[test]
fn an_existing_user_is_not_interrupted() {
    let mut app = app_in(80, 24, KITTY_TMUX);
    app.state.walkthrough_seen = true;
    app.state.chain_before_setup = true;
    app.state.start_walkthrough(true);
    assert!(app.state.overlay.is_none());
    // A walkthrough reopened by an existing user does not ask either (no
    // acknowledgement happens on a reopen).
    app.act(Action::Walkthrough(crate::onboarding::WalkCmd::Open));
    app.keys("enter");
    assert!(matches!(app.state.overlay, Some(Overlay::Walkthrough(_))));
    // `[ui] terminal` already set: no step at a first start.
    let mut app = app_in(80, 24, KITTY_TMUX);
    app.state.terminal.terminal = TerminalSetting::Fixed(TerminalId::Kitty);
    app.state.chain_before_setup = true;
    app.state.start_walkthrough(true);
    app.keys("enter");
    assert!(matches!(app.state.overlay, Some(Overlay::Walkthrough(_))));
}

#[test]
fn terminal_choose_reopens_from_the_palette_and_help() {
    let mut app = app_in(80, 24, KITTY_TMUX);
    app.act(Action::CommandPalette);
    app.type_text("choose your terminal");
    app.keys("enter");
    let t = choice(&app);
    assert!(!t.first_start);
    assert_eq!(t.cursor, TerminalId::Kitty);
    assert!(app.screen().contains("Terminal"));
    // Esc on a reopen changes nothing and writes nothing.
    app.keys("esc");
    assert!(app.state.overlay.is_none());
    assert!(!app.state.terminal_seen);

    app.act(Action::Help);
    app.type_text("choose your terminal");
    let (x, y) = app.find_text("Choose your terminal");
    app.click(x + 2, y);
    assert!(!choice(&app).first_start);
}

#[test]
fn a_hostile_term_is_escaped_in_the_evidence() {
    let app = first_start(
        80,
        24,
        &[
            ("TERM_PROGRAM", "evil\u{1b}[2J\u{202e}x"),
            ("VTE_VERSION", "1"),
        ],
    );
    let screen = app.screen();
    assert!(!screen.contains('\u{1b}'), "{screen}");
    assert!(!screen.contains('\u{202e}'), "{screen}");
    // An unlisted TERM_PROGRAM is Other (no detected mark on GNOME).
    assert_eq!(choice(&app).cursor, TerminalId::Other);
}

/// The choice goes through the J5 writer into `config.toml` with comments
/// kept; a config loaded from it does not ask again. Real engine.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_choice_is_written_to_config_toml() {
    use crate::app::AppState;
    use crate::testkit::engine::RealEngine;
    let cfg = match tempfile::tempdir() {
        Ok(d) => d,
        Err(e) => panic!("{e}"),
    };
    let file = cfg.path().join(crate::config::CONFIG_FILE);
    if let Err(e) = std::fs::write(&file, "# mine\n[ui]\ntheme = \"dark\" # keep\n") {
        panic!("{e}");
    }
    let config = match crate::config::load(cfg.path()) {
        Ok(c) => c,
        Err(e) => panic!("{e}"),
    };
    let mut app = App::with_state(AppState::from_config(&config), 80, 24);
    app.state.terminal.env = env(KITTY_TMUX);
    app.state.chain_before_setup = true;
    app.state.start_walkthrough(true);
    app.settle();
    app.keys("enter");
    app.act(Action::Terminal(TermCmd::Select(TerminalId::WezTerm)));
    app.keys("enter");
    let mut rig = RealEngine::start().await;
    app.attach(&rig);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        app.pump(&mut rig, std::time::Duration::from_millis(200))
            .await;
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        if text.contains("terminal_seen = true") && text.contains("terminal = \"wezterm\"") {
            assert!(text.contains("# mine") && text.contains("# keep"), "{text}");
            assert!(text.contains("multiplexer = \"tmux\""), "{text}");
            break;
        }
        assert!(std::time::Instant::now() < deadline, "not written:\n{text}");
    }
    let again = match crate::config::load(cfg.path()) {
        Ok(c) => c,
        Err(e) => panic!("{e}"),
    };
    assert!(again.warnings.is_empty(), "{:?}", again.warnings);
    let next = AppState::from_config(&again);
    assert!(next.terminal_seen);
    assert!(!next.terminal_step_due());
    assert_eq!(
        next.terminal.terminal,
        TerminalSetting::Fixed(TerminalId::WezTerm)
    );
    rig.shutdown(std::time::Duration::from_secs(5)).await;
}

fn load(text: &str) -> crate::config::Config {
    match crate::config::from_sources(
        std::path::Path::new("/nonexistent/hexe-test"),
        &crate::config::Sources {
            config: Some(text.to_owned()),
            keymap: None,
            theme: None,
        },
    ) {
        Ok(c) => c,
        Err(e) => panic!("{e}"),
    }
}

#[test]
fn unknown_values_warn_and_mean_auto() {
    let c = load("[ui]\nterminal = \"Kitty\"\nmultiplexer = \"byobu\"\n");
    assert_eq!(c.settings.ui.terminal(), TerminalSetting::Auto);
    assert_eq!(c.settings.ui.multiplexer(), MultiplexerSetting::Auto);
    let w: Vec<&str> = c.warnings.iter().map(|w| w.message.as_str()).collect();
    assert!(
        w.iter()
            .any(|m| m.starts_with("[ui] terminal `Kitty` is not auto, kitty")),
        "{w:?}"
    );
    assert!(
        w.iter()
            .any(|m| m.starts_with("[ui] multiplexer `byobu` is not auto, none")),
        "{w:?}"
    );
    let ok = load("[ui]\nterminal = \"kitty\"\nmultiplexer = \"zellij\"\n");
    assert!(ok.warnings.is_empty(), "{:?}", ok.warnings);
    assert_eq!(
        ok.settings.ui.terminal(),
        TerminalSetting::Fixed(TerminalId::Kitty)
    );
}

/// Hot reload re-resolves at once: the labeler (multiplexer grabs), the
/// colour and glyph defaults and help's Terminal note. An explicit `[ui]`
/// key beats the profile.
#[test]
fn hot_reload_applies_the_profile_and_explicit_keys_win() {
    use crate::config::watch::ConfigEvent;
    use std::sync::Arc;
    let mut app = app_in(80, 24, &[]);
    let palette = Action::CommandPalette;
    assert_eq!(
        app.state
            .labeler()
            .primary_compact(&palette, &[])
            .as_deref(),
        Some("^P")
    );
    let _ = app
        .state
        .handle_config_event(ConfigEvent::Reloaded(Arc::new(load(
            "[ui]\nterminal = \"linux-console\"\nmultiplexer = \"zellij\"\n",
        ))));
    app.settle();
    assert_eq!(
        app.state.terminal.terminal,
        TerminalSetting::Fixed(TerminalId::LinuxConsole)
    );
    // zellij takes ctrl+p: no deliverable palette key left.
    assert_eq!(app.state.labeler().primary_compact(&palette, &[]), None);
    assert_eq!(app.state.theme.depth(), Depth::C16);
    assert_eq!(app.state.theme.glyphs, crate::shell::glyphs::Glyphs::Plain);
    let note = app.state.terminal_note();
    assert!(
        note.line
            .as_deref()
            .is_some_and(|l| l.starts_with("Terminal: Linux console (your choice")),
        "{note:?}"
    );
    assert_eq!(note.marked, Some("zellij"));
    let _ = app
        .state
        .handle_config_event(ConfigEvent::Reloaded(Arc::new(load(
            "[ui]\nterminal = \"linux-console\"\ncolor = \"truecolor\"\nglyphs = \"unicode\"\n",
        ))));
    app.settle();
    assert_eq!(app.state.theme.depth(), Depth::TrueColor);
    assert_eq!(
        app.state.theme.glyphs,
        crate::shell::glyphs::Glyphs::Unicode
    );
    let note = app.state.terminal_note();
    assert!(
        note.line
            .as_deref()
            .is_some_and(|l| l.contains("[ui] color, [ui] glyphs set explicitly")),
        "{note:?}"
    );
    // Back to auto with nothing detected: the behaviour before Q9.
    let _ = app
        .state
        .handle_config_event(ConfigEvent::Reloaded(Arc::new(load("[ui]\n"))));
    app.settle();
    assert_eq!(app.state.theme.depth(), Depth::C16);
    assert_eq!(
        app.state
            .labeler()
            .primary_compact(&palette, &[])
            .as_deref(),
        Some("^P")
    );
}

/// Choosing kitty on a terminal that did not negotiate the protocol keeps
/// kitty-only chords undeliverable and says so once (§6.2 rule 3).
#[test]
fn kitty_chosen_but_not_negotiated_keeps_the_fallbacks_first() {
    let mut app = app_in(80, 24, &[("TERM", "xterm-256color")]);
    app.state.terminal.terminal = TerminalSetting::Fixed(TerminalId::Kitty);
    assert!(app.state.keyboard_negotiated(false, false));
    assert!(
        app.toast()
            .contains("Your terminal did not confirm the kitty keyboard protocol"),
        "{}",
        app.toast()
    );
    assert_eq!(
        app.state
            .labeler()
            .primary_full(&Action::CommandPalette, &[])
            .as_deref(),
        Some("Ctrl+P")
    );
    let kitty_chord: crate::keymap::KeyChord = match "ctrl+shift+p".parse() {
        Ok(c) => c,
        Err(e) => panic!("{e}"),
    };
    assert!(!app.state.labeler().deliverable(&kitty_chord));
    // Once per session; help keeps the note.
    assert!(!app.state.keyboard_negotiated(false, false));
    assert!(app.state.terminal_note().disagreement.is_some());
    // Not for a terminal that does not expect the protocol.
    let mut app = app_in(80, 24, &[]);
    app.state.terminal.terminal = TerminalSetting::Fixed(TerminalId::Xterm);
    assert!(!app.state.keyboard_negotiated(false, false));
}

/// Help notes the multiplexer and marks the keys it takes.
#[test]
fn help_notes_a_multiplexer_grab() {
    let mut app = app_in(120, 40, &[("ZELLIJ", "0"), ("TERM_PROGRAM", "WezTerm")]);
    app.act(Action::Help);
    app.type_text("zellij");
    let screen = app.screen();
    assert!(screen.contains("zellij takes some Ctrl keys"), "{screen}");
    assert!(screen.contains("(zellij)"), "{screen}");
}

/// Playtest A3 "everywhere": a terminal list taller than its window has a
/// bar on the frame; a drag shows the end and brings the cursor along
/// without counting as a choice.
#[test]
fn a3_the_terminal_list_has_a_bar_that_drags() {
    let mut app = first_start(60, 16, KITTY_TMUX);
    let bar = |app: &App| {
        app.hits()
            .regions()
            .iter()
            .rev()
            .find_map(|(r, t)| match t {
                crate::hit::HitTarget::ScrollBar(b) => Some((*r, **b)),
                _ => None,
            })
    };
    let Some((track, b)) = bar(&app) else {
        panic!("no bar:\n{}", app.screen());
    };
    insta::assert_snapshot!("a3_terminal_bar_60x16", app.screen());
    let t = crate::ui::kit::scrollbar::thumb(track.height, b.total, b.view, b.offset)
        .unwrap_or_else(|| panic!("no thumb"));
    let moved = choice(&app).moved;
    app.drag((track.x, track.y + t.pos), (track.x, 15));
    let (_, end) = bar(&app).unwrap_or_else(|| panic!("no bar"));
    assert_eq!(end.offset + end.view, end.total);
    assert_eq!(choice(&app).moved, moved, "a drag is not a choice");
    assert!(matches!(app.state.overlay, Some(Overlay::Terminal(_))));
}
