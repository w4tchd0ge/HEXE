//! Terminal graphics for the Render view (R2, design §4.4): which pixel
//! protocol to use and how big a cell is, from the A6 probe's replies
//! ([`GraphicsReplies`]), the environment and `[render] graphics`.
//!
//! Detection never reads the terminal itself: the replies come from A6's
//! single stdin reader (`terminal::probe`), so typed keys are still
//! replayed. `ratatui-image`'s `Picker::from_query_stdio` would be a second
//! reader and is never used (design conflict 1).
//!
//! [`Graphics`] is what both image backends draw with (R3,
//! [`super::image`]): the builtin encoders scale to `cell`, and the
//! optional `ratatui-image` backend builds its `Picker` from it
//! (`Picker::from_fontsize(cell)` plus the protocol), never from a stdio
//! query.

use hexe_core::render::{GraphicsProtocol, RenderEnv};

use crate::config::render::GraphicsChoice;
use crate::terminal::probe::GraphicsReplies;

/// Cell size assumed when the terminal reports none, `(width, height)`.
pub const DEFAULT_CELL: (u16, u16) = (10, 20);

/// The environment variables detection reads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GraphicsEnv {
    /// `TERM`.
    pub term: Option<String>,
    /// `TERM_PROGRAM`.
    pub term_program: Option<String>,
    /// `LC_TERMINAL`.
    pub lc_terminal: Option<String>,
    /// `WEZTERM_PANE` (WezTerm sets it in every pane it starts).
    pub wezterm_pane: Option<String>,
    /// A multiplexer's own variable is set (`TMUX`, `ZELLIJ` or `STY`).
    pub multiplexer_var: bool,
}

impl GraphicsEnv {
    /// Reads the process environment.
    #[allow(dead_code)] // the app reads its startup snapshot; tests read the process
    pub fn from_env() -> Self {
        Self::from_snapshot(&crate::terminal::profile::Snapshot::from_env())
    }

    /// The variables from the startup environment `snapshot` (Q9: one read
    /// at startup, injectable in tests).
    pub fn from_snapshot(snapshot: &crate::terminal::profile::Snapshot) -> Self {
        let set = |v: &Option<String>| v.as_deref().is_some_and(|s| !s.is_empty());
        Self {
            term: snapshot.term.clone(),
            term_program: snapshot.term_program.clone(),
            lc_terminal: snapshot.lc_terminal.clone(),
            wezterm_pane: snapshot.wezterm_pane.clone(),
            multiplexer_var: set(&snapshot.tmux) || set(&snapshot.zellij) || set(&snapshot.sty),
        }
    }

    /// Inside tmux (`TERM` starting with `tmux`, or `TERM_PROGRAM=tmux`):
    /// kitty and iTerm2 then need `allow-passthrough`, which hexe never
    /// turns on itself; `[render] protocol` overrides detection.
    pub fn tmux(&self) -> bool {
        self.term.as_deref().is_some_and(|t| t.starts_with("tmux"))
            || self.term_program.as_deref() == Some("tmux")
    }

    /// Inside any multiplexer (tmux, zellij, screen): an inline picture
    /// would need passthrough, which hexe never turns on itself.
    fn multiplexed(&self) -> bool {
        self.multiplexer_var
            || self.tmux()
            || self
                .term
                .as_deref()
                .is_some_and(|t| t.starts_with("screen"))
    }

    /// Positive evidence that this really is iTerm2 or WezTerm, the two
    /// terminals a *chosen* profile may turn OSC 1337 pictures on for (Q9,
    /// QA-1702): their own variables (`TERM_PROGRAM`, `LC_TERMINAL`,
    /// `WEZTERM_PANE`) are present, `TERM` is not the Linux console, and no
    /// multiplexer sits in between. The user's pick alone is never enough:
    /// a terminal without OSC 1337 prints the base64 payload as text.
    pub fn iterm2_confirmed(&self) -> bool {
        let program = self
            .term_program
            .as_deref()
            .is_some_and(|p| p == "iTerm.app" || p == "WezTerm");
        let lc = self.lc_terminal.as_deref() == Some("iTerm2");
        let wez = self.wezterm_pane.as_deref().is_some_and(|v| !v.is_empty());
        (program || lc || wez) && self.term.as_deref() != Some("linux") && !self.multiplexed()
    }

    /// iTerm2's inline images, by the terminal's own variables.
    fn iterm2(&self) -> bool {
        const PROGRAMS: [&str; 9] = [
            "iTerm",
            "WezTerm",
            "mintty",
            "vscode",
            "Tabby",
            "Hyper",
            "rio",
            "Bobcat",
            "WarpTerminal",
        ];
        self.term_program
            .as_deref()
            .is_some_and(|p| PROGRAMS.iter().any(|n| p.contains(n)))
            || self
                .lc_terminal
                .as_deref()
                .is_some_and(|t| t.contains("iTerm"))
    }
}

/// How the Render view draws pixels here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Graphics {
    /// The protocol in use.
    pub protocol: GraphicsProtocol,
    /// One cell in pixels, `(width, height)` (`Picker::from_fontsize`).
    pub cell: (u16, u16),
    /// Where the protocol came from (`detected`, `[render] graphics`).
    pub source: &'static str,
    /// Where `cell` came from: `[render] cell_px`, `reported` (the
    /// probe's cell-size reply), `window` (window pixels ÷ cells) or
    /// `default` ([`DEFAULT_CELL`]).
    pub cell_source: &'static str,
    /// Running inside tmux.
    pub tmux: bool,
    /// The chosen terminal suggests iTerm2 pictures but the environment
    /// did not confirm them, so half blocks (or the probe's answer) are
    /// used instead (Q9, QA-1702; the app says so once).
    pub iterm2_unconfirmed: bool,
}

impl Default for Graphics {
    fn default() -> Self {
        Self {
            protocol: GraphicsProtocol::Halfblocks,
            cell: DEFAULT_CELL,
            source: "not probed",
            cell_source: "default",
            tmux: false,
            iterm2_unconfirmed: false,
        }
    }
}

impl Graphics {
    /// What the engine's renderers may assume.
    pub fn env(&self) -> RenderEnv {
        RenderEnv {
            graphics: self.protocol,
            cell_px: self.cell,
        }
    }
}

/// The protocol and cell size from the probe `replies` (`None`: not
/// probed), `env`, the terminal's size in cells and the `[render]
/// graphics` choice. Order for `auto`: kitty graphics reply → iTerm2
/// variables → Sixel in DA1 → half blocks.
#[allow(dead_code)] // the app calls `detect_with`; tests and R2 callers use this
pub fn detect(
    replies: Option<&GraphicsReplies>,
    env: &GraphicsEnv,
    cells: Option<(u16, u16)>,
    choice: GraphicsChoice,
) -> Graphics {
    detect_with(replies, env, cells, choice, None, None)
}

/// [`detect`] with the iTerm2 decision of a terminal the user chose (Q9,
/// `onboarding.md` §6.2): `Some(_)` replaces the environment list (the
/// choice beats detection); kitty and Sixel stay probe-confirmed, and
/// iTerm2 pictures are only turned on by a choice when the environment
/// confirms them ([`GraphicsEnv::iterm2_confirmed`]), so a choice never
/// makes hexe send a protocol the terminal cannot take.
///
/// `cell_px` is `[render] cell_px`: when set it wins over the probe's
/// cell-size reply and the window-derived size (the user set it on
/// purpose, and tmux can answer wrongly); `None` keeps reply → window →
/// [`DEFAULT_CELL`].
pub fn detect_with(
    replies: Option<&GraphicsReplies>,
    env: &GraphicsEnv,
    cells: Option<(u16, u16)>,
    choice: GraphicsChoice,
    iterm2: Option<bool>,
    cell_px: Option<(u16, u16)>,
) -> Graphics {
    let r = replies.copied().unwrap_or_default();
    let wanted = iterm2 == Some(true) && choice == GraphicsChoice::Auto;
    let iterm2 = match iterm2 {
        Some(true) => env.iterm2_confirmed(),
        Some(false) => false,
        None => env.iterm2(),
    };
    let (protocol, source) = match choice {
        GraphicsChoice::Fixed(p) => (p, "[render] protocol"),
        GraphicsChoice::Auto if r.kitty => (GraphicsProtocol::Kitty, "detected"),
        GraphicsChoice::Auto if iterm2 => (GraphicsProtocol::Iterm2, "detected"),
        GraphicsChoice::Auto if r.sixel => (GraphicsProtocol::Sixel, "detected"),
        GraphicsChoice::Auto if replies.is_some() => (GraphicsProtocol::Halfblocks, "detected"),
        GraphicsChoice::Auto => (GraphicsProtocol::Halfblocks, "not probed"),
    };
    let from_window = r.window.zip(cells).and_then(|((pw, ph), (cw, ch))| {
        let w = pw.checked_div(cw)?;
        let h = ph.checked_div(ch)?;
        (w > 0 && h > 0).then_some((w, h))
    });
    let (cell, cell_source) = match (cell_px, r.cell, from_window) {
        (Some(c), _, _) => (c, "[render] cell_px"),
        (None, Some(c), _) => (c, "reported"),
        (None, None, Some(c)) => (c, "window"),
        (None, None, None) => (DEFAULT_CELL, "default"),
    };
    Graphics {
        protocol,
        cell,
        source,
        cell_source,
        tmux: env.tmux(),
        iterm2_unconfirmed: wanted && !iterm2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use GraphicsProtocol as G;

    fn env(term: &str, program: Option<&str>) -> GraphicsEnv {
        GraphicsEnv {
            term: Some(term.into()),
            term_program: program.map(Into::into),
            ..GraphicsEnv::default()
        }
    }

    #[test]
    fn auto_prefers_kitty_then_iterm2_then_sixel() {
        let xterm = env("xterm-256color", None);
        let kitty = GraphicsReplies {
            kitty: true,
            sixel: true,
            ..GraphicsReplies::default()
        };
        let g = detect(Some(&kitty), &xterm, None, GraphicsChoice::Auto);
        assert_eq!((g.protocol, g.source), (G::Kitty, "detected"));
        let sixel = GraphicsReplies {
            sixel: true,
            ..GraphicsReplies::default()
        };
        assert_eq!(
            detect(Some(&sixel), &xterm, None, GraphicsChoice::Auto).protocol,
            G::Sixel
        );
        let wez = env("xterm-256color", Some("WezTerm"));
        assert_eq!(
            detect(Some(&sixel), &wez, None, GraphicsChoice::Auto).protocol,
            G::Iterm2
        );
        let mut lc = xterm.clone();
        lc.lc_terminal = Some("iTerm2".into());
        assert_eq!(
            detect(None, &lc, None, GraphicsChoice::Auto).protocol,
            G::Iterm2
        );
        let none = detect(
            Some(&GraphicsReplies::default()),
            &xterm,
            None,
            GraphicsChoice::Auto,
        );
        assert_eq!((none.protocol, none.source), (G::Halfblocks, "detected"));
        assert!(!none.env().has_pixels());
        assert_eq!(
            detect(None, &xterm, None, GraphicsChoice::Auto).source,
            "not probed"
        );
    }

    #[test]
    fn the_setting_overrides_detection() {
        let r = GraphicsReplies {
            kitty: true,
            ..GraphicsReplies::default()
        };
        let g = detect(
            Some(&r),
            &env("xterm", None),
            None,
            GraphicsChoice::Fixed(G::Halfblocks),
        );
        assert_eq!((g.protocol, g.source), (G::Halfblocks, "[render] protocol"));
        let g = detect(
            None,
            &env("tmux-256color", None),
            None,
            GraphicsChoice::Fixed(G::Sixel),
        );
        assert_eq!(g.protocol, G::Sixel);
        assert!(g.tmux && g.env().has_pixels());
    }

    /// `[render] cell_px` wins over the probe's reply and the window
    /// size; auto (`None`) keeps reply → window → default.
    #[test]
    fn configured_cell_wins_over_the_probe() {
        let x = env("tmux-256color", None);
        let both = GraphicsReplies {
            kitty: true,
            cell: Some((10, 20)),
            window: Some((800, 600)),
            ..GraphicsReplies::default()
        };
        let auto = GraphicsChoice::Auto;
        let g = detect_with(Some(&both), &x, Some((80, 24)), auto, None, Some((20, 40)));
        assert_eq!((g.cell, g.cell_source), ((20, 40), "[render] cell_px"));
        assert_eq!(g.env().cell_px, (20, 40), "what Chromium sizes from");
        let window = GraphicsReplies {
            window: Some((800, 600)),
            ..GraphicsReplies::default()
        };
        let g = detect_with(Some(&window), &x, Some((80, 24)), auto, None, Some((7, 14)));
        assert_eq!(g.cell, (7, 14));
        let g = detect_with(None, &x, None, auto, None, Some((7, 14)));
        assert_eq!((g.cell, g.cell_source), ((7, 14), "[render] cell_px"));
        // Auto: today's precedence, with its source.
        let g = detect_with(Some(&both), &x, Some((80, 24)), auto, None, None);
        assert_eq!((g.cell, g.cell_source), ((10, 20), "reported"));
        let g = detect_with(Some(&window), &x, Some((80, 24)), auto, None, None);
        assert_eq!((g.cell, g.cell_source), ((10, 25), "window"));
        let g = detect_with(None, &x, None, auto, None, None);
        assert_eq!((g.cell, g.cell_source), (DEFAULT_CELL, "default"));
    }

    #[test]
    fn cell_size_from_reply_window_or_default() {
        let x = env("xterm", None);
        let r = GraphicsReplies {
            cell: Some((9, 18)),
            window: Some((800, 600)),
            ..GraphicsReplies::default()
        };
        assert_eq!(
            detect(Some(&r), &x, Some((80, 24)), GraphicsChoice::Auto).cell,
            (9, 18)
        );
        let r = GraphicsReplies {
            window: Some((800, 600)),
            ..GraphicsReplies::default()
        };
        assert_eq!(
            detect(Some(&r), &x, Some((80, 24)), GraphicsChoice::Auto).cell,
            (10, 25)
        );
        // No size in cells, or a zero one: the default.
        assert_eq!(
            detect(Some(&r), &x, Some((0, 0)), GraphicsChoice::Auto).cell,
            DEFAULT_CELL
        );
        assert_eq!(
            detect(Some(&r), &x, None, GraphicsChoice::Auto).cell,
            DEFAULT_CELL
        );
    }

    /// QA-1702: a chosen iTerm2/WezTerm profile turns OSC 1337 on only with
    /// the terminal's own variables present, never on a plain `xterm` or the
    /// Linux console, never inside a multiplexer.
    #[test]
    fn a_chosen_iterm2_needs_the_environment_to_confirm_it() {
        let none = Some(&GraphicsReplies::default());
        for plain in [
            env("xterm", None),
            env("linux", None),
            env("xterm-256color", None),
        ] {
            let g = detect_with(none, &plain, None, GraphicsChoice::Auto, Some(true), None);
            assert_eq!(g.protocol, G::Halfblocks, "{plain:?}");
            assert!(g.iterm2_unconfirmed);
        }
        // The terminal's own variables confirm it.
        let iterm = env("xterm-256color", Some("iTerm.app"));
        let g = detect_with(none, &iterm, None, GraphicsChoice::Auto, Some(true), None);
        assert_eq!(g.protocol, G::Iterm2);
        assert!(!g.iterm2_unconfirmed);
        let mut wez = env("xterm-256color", None);
        wez.wezterm_pane = Some("0".into());
        assert_eq!(
            detect_with(none, &wez, None, GraphicsChoice::Auto, Some(true), None).protocol,
            G::Iterm2
        );
        let mut lc = env("xterm-256color", None);
        lc.lc_terminal = Some("iTerm2".into());
        assert!(lc.iterm2_confirmed());
        // Not on the Linux console, not inside a multiplexer.
        let mut linux = env("linux", Some("iTerm.app"));
        assert!(!linux.iterm2_confirmed());
        linux.term = Some("xterm-256color".into());
        linux.multiplexer_var = true;
        assert!(!linux.iterm2_confirmed());
        assert!(!env("screen-256color", Some("WezTerm")).iterm2_confirmed());
        // A probe answer still decides kitty/Sixel; an explicit protocol
        // is the user's own word (no note).
        let sixel = GraphicsReplies {
            sixel: true,
            ..GraphicsReplies::default()
        };
        let g = detect_with(
            Some(&sixel),
            &env("xterm", None),
            None,
            GraphicsChoice::Auto,
            Some(true),
            None,
        );
        assert_eq!(g.protocol, G::Sixel);
        let g = detect_with(
            none,
            &env("xterm", None),
            None,
            GraphicsChoice::Fixed(G::Iterm2),
            Some(true),
            None,
        );
        assert_eq!(g.protocol, G::Iterm2);
        assert!(!g.iterm2_unconfirmed);
    }

    #[test]
    fn tmux_is_recognised() {
        assert!(env("tmux-256color", None).tmux());
        assert!(env("screen", Some("tmux")).tmux());
        assert!(!env("xterm", Some("iTerm.app")).tmux());
    }
}
