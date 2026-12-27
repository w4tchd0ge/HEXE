//! Detection table, profiles and precedence (Q9, `onboarding.md` §6).

use std::collections::HashMap;
use std::ffi::OsString;

use super::*;

/// A snapshot from `NAME=value` pairs.
fn snap(vars: &[(&str, &str)]) -> Snapshot {
    let map: HashMap<String, OsString> = vars
        .iter()
        .map(|(k, v)| ((*k).to_owned(), OsString::from(*v)))
        .collect();
    Snapshot::from_lookup(|name| map.get(name).cloned())
}

fn det(vars: &[(&str, &str)]) -> Detection {
    detect(&snap(vars))
}

/// An environment, the terminal it means and how sure detection is.
type Case<'a> = (&'a [(&'a str, &'a str)], TerminalId, Confidence);

#[test]
fn every_listed_terminal_is_detected_from_a_realistic_environment() {
    use TerminalId as T;
    let cases: &[Case] = &[
        (
            &[("TERM", "xterm-kitty"), ("KITTY_WINDOW_ID", "1")],
            T::Kitty,
            Confidence::High,
        ),
        (
            &[("TERM", "xterm-256color"), ("TERM_PROGRAM", "WezTerm")],
            T::WezTerm,
            Confidence::High,
        ),
        (
            &[("TERM", "xterm-ghostty"), ("TERM_PROGRAM", "ghostty")],
            T::Ghostty,
            Confidence::High,
        ),
        (
            &[("TERM", "xterm-256color"), ("TERM_PROGRAM", "ghostty")],
            T::Ghostty,
            Confidence::High,
        ),
        (&[("TERM", "alacritty")], T::Alacritty, Confidence::High),
        (&[("TERM", "foot")], T::Foot, Confidence::High),
        (&[("TERM", "foot-extra")], T::Foot, Confidence::High),
        (
            &[("TERM", "xterm-256color"), ("TERM_PROGRAM", "iTerm.app")],
            T::Iterm2,
            Confidence::High,
        ),
        (
            &[("TERM", "xterm-256color"), ("LC_TERMINAL", "iTerm2")],
            T::Iterm2,
            Confidence::Medium,
        ),
        (
            &[
                ("TERM", "xterm-256color"),
                ("TERM_PROGRAM", "Apple_Terminal"),
            ],
            T::TerminalApp,
            Confidence::High,
        ),
        (
            &[("TERM", "xterm-256color"), ("WT_SESSION", "8c1f…")],
            T::WindowsTerminal,
            Confidence::Medium,
        ),
        (
            &[("TERM", "xterm-256color"), ("VTE_VERSION", "7600")],
            T::Gnome,
            Confidence::Medium,
        ),
        (
            &[("TERM", "xterm-256color"), ("KONSOLE_VERSION", "230804")],
            T::Konsole,
            Confidence::Medium,
        ),
        (
            &[("TERM", "xterm"), ("XTERM_VERSION", "XTerm(390)")],
            T::Xterm,
            Confidence::Medium,
        ),
        (&[("TERM", "linux")], T::LinuxConsole, Confidence::High),
        (&[("TERM", "xterm-256color")], T::Other, Confidence::None),
    ];
    for (vars, want, conf) in cases {
        let d = det(vars);
        assert_eq!(d.terminal, *want, "{vars:?}");
        assert_eq!(d.confidence, *conf, "{vars:?}");
        assert_eq!(d.multiplexer, None, "{vars:?}");
        if *want != T::Other {
            assert!(!d.evidence.is_empty(), "{vars:?}");
        }
    }
}

#[test]
fn multiplexers_are_a_modifier_over_any_terminal() {
    let tmux_in_kitty = det(&[
        ("TERM", "tmux-256color"),
        ("TERM_PROGRAM", "tmux"),
        ("TMUX", "/tmp/tmux-1000/default,1,0"),
        ("KITTY_WINDOW_ID", "3"),
    ]);
    assert_eq!(tmux_in_kitty.terminal, TerminalId::Kitty);
    assert_eq!(tmux_in_kitty.multiplexer, Some(Multiplexer::Tmux));
    assert_eq!(tmux_in_kitty.confidence, Confidence::Medium);

    // An older tmux's `screen-256color` TERM with `TMUX` set is tmux.
    let old_tmux = det(&[("TERM", "screen-256color"), ("TMUX", "/tmp/x,1,0")]);
    assert_eq!(old_tmux.multiplexer, Some(Multiplexer::Tmux));
    assert_eq!(old_tmux.terminal, TerminalId::Other);

    let zellij_in_wezterm = det(&[
        ("TERM", "xterm-256color"),
        ("TERM_PROGRAM", "WezTerm"),
        ("ZELLIJ", "0"),
    ]);
    assert_eq!(zellij_in_wezterm.terminal, TerminalId::WezTerm);
    assert_eq!(zellij_in_wezterm.multiplexer, Some(Multiplexer::Zellij));
    assert_eq!(zellij_in_wezterm.confidence, Confidence::Medium);

    let screen_in_gnome = det(&[
        ("TERM", "screen.xterm-256color"),
        ("STY", "1234.pts-0.host"),
        ("VTE_VERSION", "7600"),
    ]);
    assert_eq!(screen_in_gnome.terminal, TerminalId::Gnome);
    assert_eq!(screen_in_gnome.multiplexer, Some(Multiplexer::Screen));

    // The Linux console through tmux cannot be claimed from TERM.
    let tmux_on_console = det(&[("TERM", "tmux"), ("TMUX", "/s,1,0")]);
    assert_eq!(tmux_on_console.terminal, TerminalId::Other);
}

#[test]
fn contradictory_or_inherited_signals_are_resolved_and_marked() {
    // TERM=xterm-256color inside tmux inside kitty: kitty's own variable,
    // seen through tmux.
    let d = det(&[
        ("TERM", "xterm-256color"),
        ("TMUX", "/tmp/s,1,0"),
        ("KITTY_WINDOW_ID", "1"),
    ]);
    assert_eq!(
        (d.terminal, d.multiplexer),
        (TerminalId::Kitty, Some(Multiplexer::Tmux))
    );
    // kitty started from GNOME Terminal inherits VTE_VERSION: kitty's TERM
    // wins.
    let d = det(&[("TERM", "xterm-kitty"), ("VTE_VERSION", "7600")]);
    assert_eq!(d.terminal, TerminalId::Kitty);
    assert_eq!(d.confidence, Confidence::High);
    // kitty started from WezTerm inherits TERM_PROGRAM: TERM wins.
    let d = det(&[("TERM", "xterm-kitty"), ("TERM_PROGRAM", "WezTerm")]);
    assert_eq!(d.terminal, TerminalId::Kitty);
    // Two terminals' own variables: one was inherited, low confidence.
    let d = det(&[
        ("TERM", "xterm-256color"),
        ("KONSOLE_VERSION", "230804"),
        ("VTE_VERSION", "7600"),
    ]);
    assert_eq!(d.terminal, TerminalId::Konsole);
    assert_eq!(d.confidence, Confidence::Low);
    // An unlisted terminal with its own TERM_PROGRAM is Other, not the VTE
    // terminal it was started from.
    let d = det(&[("TERM_PROGRAM", "vscode"), ("VTE_VERSION", "7600")]);
    assert_eq!(d.terminal, TerminalId::Other);
    assert_eq!(d.confidence, Confidence::None);
    // `ZELLIJ=` (empty) is not zellij.
    assert_eq!(det(&[("ZELLIJ", "")]).multiplexer, None);
}

#[test]
fn an_empty_environment_is_other_with_no_multiplexer() {
    let d = detect(&Snapshot::default());
    assert_eq!(d.terminal, TerminalId::Other);
    assert_eq!(d.multiplexer, None);
    assert_eq!(d.confidence, Confidence::None);
    assert!(d.evidence.is_empty());
    assert_eq!(d.evidence_text(ProbeFacts::default()), "");
}

#[test]
fn garbage_huge_and_non_utf8_values_never_panic_and_are_capped() {
    let huge = "x".repeat(1 << 20);
    let d = det(&[
        ("TERM", &huge),
        ("TERM_PROGRAM", &huge),
        ("VTE_VERSION", &huge),
    ]);
    assert_eq!(d.terminal, TerminalId::Other);
    assert!(d.evidence.iter().all(|e| e.chars().count() <= 80), "{d:?}");
    let hostile = "\u{1b}[2J\u{202e}\u{0}\u{7}kitty";
    let d = det(&[("TERM", hostile), ("KONSOLE_VERSION", hostile)]);
    assert_eq!(d.terminal, TerminalId::Konsole);
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        let bad = OsString::from_vec(vec![0x66, 0x6f, 0xff, 0xfe, 0x6f]);
        let s = Snapshot::from_lookup(|n| (n == "TERM").then(|| bad.clone()));
        assert_eq!(detect(&s).terminal, TerminalId::Other);
        assert!(s.term.is_some_and(|t| t.contains('\u{fffd}')));
    }
}

/// Detection reads nothing but the injected snapshot: the same snapshot
/// gives the same answer whatever the process environment holds, and the
/// lookup is asked only for the documented variables, each once.
#[test]
fn detection_does_no_io_beyond_the_injected_snapshot() {
    let mut asked = Vec::new();
    let s = Snapshot::from_lookup(|n| {
        asked.push(n.to_owned());
        None
    });
    assert_eq!(asked.len(), 13, "{asked:?}");
    let mut uniq = asked.clone();
    uniq.sort();
    uniq.dedup();
    assert_eq!(uniq.len(), asked.len());
    for var in [
        "TERM",
        "TERM_PROGRAM",
        "LC_TERMINAL",
        "KITTY_WINDOW_ID",
        "WT_SESSION",
        "VTE_VERSION",
        "KONSOLE_VERSION",
        "XTERM_VERSION",
        "TMUX",
        "ZELLIJ",
        "STY",
        "WEZTERM_PANE",
    ] {
        assert!(asked.iter().any(|a| a == var), "{var}");
    }
    let started = crate::testkit::cpu::Work::start();
    for _ in 0..1000 {
        assert_eq!(detect(&s), detect(&Snapshot::default()));
    }
    // A pure function over a dozen strings: far below a frame.
    assert!(started.cpu() < std::time::Duration::from_secs(1));
}

#[test]
fn ids_round_trip_and_settings_parse() {
    for t in TerminalId::ALL {
        assert_eq!(TerminalId::parse(t.id()), Some(t));
        assert_eq!(
            TerminalSetting::parse(t.id()),
            Some(TerminalSetting::Fixed(t))
        );
        assert_eq!(TerminalId::ALL.get(t.index()), Some(&t));
    }
    assert_eq!(TerminalSetting::parse("auto"), Some(TerminalSetting::Auto));
    assert_eq!(TerminalSetting::parse("Kitty"), None);
    assert_eq!(TerminalSetting::parse(""), None);
    for m in Multiplexer::ALL {
        assert_eq!(
            MultiplexerSetting::parse(m.id()),
            Some(MultiplexerSetting::Fixed(m))
        );
    }
    assert_eq!(
        MultiplexerSetting::parse("none"),
        Some(MultiplexerSetting::None)
    );
    assert_eq!(
        MultiplexerSetting::parse("auto"),
        Some(MultiplexerSetting::Auto)
    );
    assert_eq!(MultiplexerSetting::parse("byobu"), None);
    assert_eq!(MultiplexerSetting::explicit(None).as_str(), "none");
}

#[test]
fn profiles_follow_the_spec_table() {
    use TerminalId as T;
    let kitty = T::Kitty.profile();
    assert!(kitty.is_some_and(|p| p.kitty_keyboard && p.pictures == Pictures::Kitty));
    for t in [T::WezTerm, T::Iterm2] {
        assert_eq!(
            t.profile().map(|p| p.pictures),
            Some(Pictures::Iterm2),
            "{t:?}"
        );
    }
    for t in [
        T::TerminalApp,
        T::Gnome,
        T::Konsole,
        T::Xterm,
        T::LinuxConsole,
    ] {
        assert!(t.profile().is_some_and(|p| !p.kitty_keyboard), "{t:?}");
    }
    for t in [
        T::Kitty,
        T::WezTerm,
        T::Ghostty,
        T::Foot,
        T::Alacritty,
        T::Iterm2,
    ] {
        assert!(t.profile().is_some_and(|p| p.kitty_keyboard), "{t:?}");
    }
    assert_eq!(T::Xterm.profile().map(|p| p.depth), Some(Depth::C256));
    assert_eq!(T::TerminalApp.profile().map(|p| p.depth), Some(Depth::C256));
    let console = T::LinuxConsole.profile();
    assert_eq!(
        console.map(|p| (p.depth, p.glyphs)),
        Some((Depth::C16, Glyphs::Plain))
    );
    assert!(T::TerminalApp.profile().is_some_and(|p| p.option_meta_note));
    assert!(T::Iterm2.profile().is_some_and(|p| p.option_meta_note));
    assert_eq!(T::Other.profile(), None);
}

fn state(vars: &[(&str, &str)], t: TerminalSetting, m: MultiplexerSetting) -> TerminalState {
    TerminalState {
        env: snap(vars),
        terminal: t,
        multiplexer: m,
        ..TerminalState::default()
    }
}

/// `hexe launch`: `launched` comes from `HEXE_LAUNCHED=1` only; `enhanced`
/// is the probe's answer, whatever the terminal setting says.
#[test]
fn input_caps_read_the_launch_marker_and_the_probe() {
    use std::ffi::OsStr;
    assert_eq!(
        InputCaps::default(),
        InputCaps {
            enhanced: false,
            launched: false
        }
    );
    for (value, launched) in [
        (None, false),
        (Some("1"), true),
        (Some("0"), false),
        (Some(""), false),
        (Some("yes"), false),
    ] {
        let caps = InputCaps::new(true, value.map(OsStr::new));
        assert_eq!(
            caps,
            InputCaps {
                enhanced: true,
                launched
            },
            "{value:?}"
        );
    }
    let mut s = state(
        &[],
        TerminalSetting::Fixed(TerminalId::Kitty),
        MultiplexerSetting::Auto,
    );
    assert!(!s.caps.enhanced);
    s.caps.enhanced = true;
    assert!(s.caps.enhanced && !s.caps.launched);
}

#[test]
fn an_explicit_choice_beats_detection_and_auto_follows_it() {
    let env = [("TERM", "xterm-kitty")];
    let auto = state(&env, TerminalSetting::Auto, MultiplexerSetting::Auto);
    assert_eq!(auto.effective(), TerminalId::Kitty);
    assert!(!auto.chosen());
    let chosen = state(
        &env,
        TerminalSetting::Fixed(TerminalId::Xterm),
        MultiplexerSetting::Auto,
    );
    assert_eq!(chosen.effective(), TerminalId::Xterm);
    assert!(chosen.chosen());

    let tmux = [("TERM", "tmux-256color"), ("TMUX", "/s,1,0")];
    let auto = state(&tmux, TerminalSetting::Auto, MultiplexerSetting::Auto);
    assert_eq!(auto.effective_multiplexer(), Some(Multiplexer::Tmux));
    let none = state(&tmux, TerminalSetting::Auto, MultiplexerSetting::None);
    assert_eq!(none.effective_multiplexer(), None);
    let zj = state(
        &[],
        TerminalSetting::Auto,
        MultiplexerSetting::Fixed(Multiplexer::Zellij),
    );
    assert_eq!(zj.effective_multiplexer(), Some(Multiplexer::Zellij));
}

#[test]
fn theme_hints_follow_precedence() {
    // Auto, detected, no multiplexer: the depth only fills a gap.
    let auto = state(
        &[("TERM", "xterm-kitty")],
        TerminalSetting::Auto,
        MultiplexerSetting::Auto,
    );
    let h = auto.theme_hints();
    assert_eq!(h.depth, None);
    assert_eq!(h.depth_if_unknown, Some(Depth::TrueColor));
    assert_eq!(h.glyphs, None);
    // Inside a multiplexer the detected depth is not assumed.
    let inside = state(
        &[("TERM", "xterm-kitty"), ("ZELLIJ", "0")],
        TerminalSetting::Auto,
        MultiplexerSetting::Auto,
    );
    assert_eq!(inside.theme_hints(), ThemeHints::default());
    // Chosen: the profile replaces detection.
    let chosen = state(
        &[("TERM", "xterm-kitty")],
        TerminalSetting::Fixed(TerminalId::LinuxConsole),
        MultiplexerSetting::Auto,
    );
    let h = chosen.theme_hints();
    assert_eq!(h.depth, Some(Depth::C16));
    assert_eq!(h.glyphs, Some(Glyphs::Plain));
    // Other: nothing.
    let other = state(
        &[],
        TerminalSetting::Fixed(TerminalId::Other),
        MultiplexerSetting::Auto,
    );
    assert_eq!(other.theme_hints(), ThemeHints::default());
    assert_eq!(
        state(&[], TerminalSetting::Auto, MultiplexerSetting::Auto).theme_hints(),
        ThemeHints::default()
    );
}

#[test]
fn pictures_follow_the_choice_but_never_unconfirmed_protocols() {
    let auto = state(
        &[("TERM_PROGRAM", "WezTerm")],
        TerminalSetting::Auto,
        MultiplexerSetting::Auto,
    );
    assert_eq!(auto.iterm2_pictures(), None);
    let iterm = state(
        &[],
        TerminalSetting::Fixed(TerminalId::Iterm2),
        MultiplexerSetting::Auto,
    );
    assert_eq!(iterm.iterm2_pictures(), Some(true));
    // Chose kitty: no iTerm2, and kitty itself waits for the probe (the
    // graphics detector only uses it on a kitty graphics reply).
    let kitty = state(
        &[("TERM_PROGRAM", "WezTerm")],
        TerminalSetting::Fixed(TerminalId::Kitty),
        MultiplexerSetting::Auto,
    );
    assert_eq!(kitty.iterm2_pictures(), Some(false));
}

#[test]
fn kitty_chosen_but_not_negotiated_disagrees() {
    let kitty = state(
        &[],
        TerminalSetting::Fixed(TerminalId::Kitty),
        MultiplexerSetting::Auto,
    );
    assert!(kitty.keyboard_disagrees(ProbeFacts {
        keyboard: Some(false)
    }));
    // Not answered yet: no claim either way.
    assert!(!kitty.keyboard_disagrees(ProbeFacts { keyboard: None }));
    assert!(!kitty.keyboard_disagrees(ProbeFacts {
        keyboard: Some(true)
    }));
    let xterm = state(
        &[],
        TerminalSetting::Fixed(TerminalId::Xterm),
        MultiplexerSetting::Auto,
    );
    assert!(!xterm.keyboard_disagrees(ProbeFacts {
        keyboard: Some(false)
    }));
}

#[test]
fn multiplexer_grabs_are_the_documented_keys() {
    let p = |s: &str| -> KeyChord {
        match s.parse() {
            Ok(c) => c,
            Err(e) => panic!("{s}: {e}"),
        }
    };
    let z = Multiplexer::Zellij;
    for k in [
        "ctrl+g", "ctrl+p", "ctrl+t", "ctrl+n", "ctrl+h", "ctrl+s", "ctrl+o", "ctrl+q",
    ] {
        assert!(z.grabs(&p(k), false), "{k}");
    }
    for k in ["ctrl+r", "alt+p", "f5", "p", "ctrl+alt+p"] {
        assert!(!z.grabs(&p(k), false), "{k}");
    }
    // A legacy terminal collapses ctrl+shift+p onto ctrl+p: taken too; with
    // the kitty protocol it arrives as itself.
    assert!(z.grabs(&p("ctrl+shift+p"), false));
    assert!(!z.grabs(&p("ctrl+shift+p"), true));
    assert!(Multiplexer::Tmux.grabs(&p("ctrl+b"), false));
    assert!(!Multiplexer::Tmux.grabs(&p("ctrl+p"), false));
    assert!(Multiplexer::Screen.grabs(&p("ctrl+a"), false));
}

/// The row's mark is honest about how sure detection is (Q9 review): the
/// terminal's own variable is `detected`, a `TERM`-only match a `guess`,
/// Other a `best guess`.
#[test]
fn the_mark_names_its_confidence() {
    let none = ProbeFacts::default();
    let on = ProbeFacts {
        keyboard: Some(true),
    };
    assert_eq!(
        det(&[("KITTY_WINDOW_ID", "1")]).mark(none),
        "detected · KITTY_WINDOW_ID"
    );
    assert_eq!(
        det(&[("TERM_PROGRAM", "WezTerm")]).mark(none),
        "detected · TERM_PROGRAM=WezTerm"
    );
    assert_eq!(
        det(&[("WT_SESSION", "x")]).mark(none),
        "detected · WT_SESSION"
    );
    let term_only = det(&[("TERM", "xterm-kitty")]);
    assert!(!term_only.definite());
    assert_eq!(
        term_only.mark(on),
        "guess · TERM=xterm-kitty, keyboard protocol on"
    );
    assert_eq!(det(&[("TERM", "linux")]).mark(none), "guess · TERM=linux");
    assert_eq!(det(&[]).mark(none), "best guess");
    assert_eq!(
        det(&[("TERM_PROGRAM", "vscode")]).mark(none),
        "best guess · TERM_PROGRAM=vscode"
    );
}

/// The multiplexer notes say what may happen, not a key of their own.
#[test]
fn multiplexer_notes_are_honest() {
    assert!(Multiplexer::Tmux
        .note()
        .starts_with("tmux may hide some keys and pictures"));
    assert!(Multiplexer::Screen
        .note()
        .starts_with("screen may hide some keys and pictures"));
    assert!(Multiplexer::Zellij
        .note()
        .starts_with("zellij takes some Ctrl keys"));
}

/// HEXE's Konsole profile (KONSOLE): its variable counts only where its key
/// table is the one in use.
#[test]
fn the_konsole_key_table_counts_only_in_konsole_itself() {
    let keys = ("HEXE_KEYS", "csi-u");
    let konsole = ("KONSOLE_VERSION", "250402");
    let term = ("TERM", "xterm-256color");
    let on = |vars: &[(&str, &str)]| {
        state(vars, TerminalSetting::Auto, MultiplexerSetting::Auto).csi_u_keys()
    };
    assert!(on(&[term, konsole, keys]));
    assert!(!on(&[term, konsole]), "stock Konsole");
    assert!(!on(&[term, konsole, ("HEXE_KEYS", "1")]));
    assert!(!on(&[term, keys]), "not Konsole");
    // Another terminal opened from that window inherits both variables.
    for other in [
        ("KITTY_WINDOW_ID", "1"),
        ("XTERM_VERSION", "XTerm(390)"),
        ("VTE_VERSION", "7600"),
        ("TERM_PROGRAM", "WezTerm"),
        ("TMUX", "/tmp/tmux-1000/default,1,0"),
        ("ZELLIJ", "0"),
    ] {
        assert!(!on(&[term, konsole, keys, other]), "{other:?}");
    }
}

#[test]
fn konsole_takes_its_shortcuts_unless_launched() {
    let mut s = state(
        &[("KONSOLE_VERSION", "250402")],
        TerminalSetting::Auto,
        MultiplexerSetting::Auto,
    );
    assert!(s.konsole_shortcuts());
    s.caps.launched = true;
    assert!(!s.konsole_shortcuts());
}
