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

/// The cell assumed for a page drawn as half blocks when the terminal
/// measured nothing and `[render] cell_px` is unset (renderer audit D3):
/// an 80-column pane then asks Chromium for a 640 px wide page. The
/// picture is laid out with the same cell, so it fills the pane.
pub const HALFBLOCK_CELL: (u16, u16) = (8, 16);

/// `[render] cell_px` further than this from the measured cell (either
/// side, in percent of the measured one) is reported as a mismatch.
pub const MISMATCH_PERCENT: u32 = 15;

/// True when `configured` is more than [`MISMATCH_PERCENT`] away from
/// `measured` in width or height.
pub fn mismatch(configured: (u16, u16), measured: (u16, u16)) -> bool {
    let off = |c: u16, m: u16| {
        let (c, m) = (u32::from(c), u32::from(m.max(1)));
        c.abs_diff(m) * 100 > m * MISMATCH_PERCENT
    };
    off(configured.0, measured.0) || off(configured.1, measured.1)
}

/// Why pictures are half blocks inside tmux although a pixel protocol
/// was wanted (the footer's reason, [`Graphics::passthrough_off`]).
pub const PASSTHROUGH_OFF: &str = "tmux passthrough off";

/// The one-time note for [`Graphics::passthrough_off`] (a toast: 48
/// cells).
pub const PASSTHROUGH_OFF_NOTE: &str = "Pictures need tmux: set -g allow-passthrough on";

/// Why pictures are half blocks although the terminal around tmux
/// answered the kitty graphics query: it is not one known to draw kitty
/// Unicode placeholders (the footer's reason,
/// [`Graphics::placeholders_unconfirmed`]).
pub const PLACEHOLDERS_UNCONFIRMED: &str = "kitty placeholders unconfirmed";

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
    /// `TMUX` is set (tmux's server socket: this is a tmux pane, whatever
    /// `TERM` was set to).
    pub tmux_var: bool,
    /// Not a variable: `[render] kitty_placeholders` is on, the user's
    /// word that this terminal draws kitty Unicode placeholders (the app
    /// sets it; run 3 S1).
    pub kitty_placeholders: bool,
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
            tmux_var: set(&snapshot.tmux),
            kitty_placeholders: false,
        }
    }

    /// Inside tmux (`TMUX` set, `TERM` starting with `tmux`, or
    /// `TERM_PROGRAM=tmux`): kitty and iTerm2 then need
    /// `allow-passthrough`, which hexe never turns on itself; `[render]
    /// protocol` overrides detection.
    pub fn tmux(&self) -> bool {
        self.tmux_var
            || self.term.as_deref().is_some_and(|t| t.starts_with("tmux"))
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
    /// Where `cell` came from: `reported` (the terminal's cell-size
    /// reply), `window` (its window pixels ÷ cells), `tty` (the tty's
    /// `TIOCGWINSZ` pixels ÷ cells), `[render] cell_px` or `default`
    /// ([`DEFAULT_CELL`]).
    pub cell_source: &'static str,
    /// The cell the terminal measured (reply → window → tty), whatever
    /// `cell` ended up as; `None` when it told us nothing.
    pub measured: Option<(u16, u16)>,
    /// `[render] cell_px` when it is set and more than
    /// [`MISMATCH_PERCENT`] away from `measured` (the app says so once).
    pub cell_mismatch: Option<(u16, u16)>,
    /// Running inside tmux.
    pub tmux: bool,
    /// Inside tmux a kitty or iTerm2 picture cannot reach the terminal
    /// because `allow-passthrough` is off (tmux said so, or the terminal
    /// around it never answered through it): half blocks are used
    /// instead, and the app says so once ([`PASSTHROUGH_OFF_NOTE`]).
    pub passthrough_off: bool,
    /// Inside tmux the terminal around it answered the kitty graphics
    /// query, but it is not known to draw Unicode placeholders (the only
    /// kitty placement that works through tmux) and nothing else was
    /// found: half blocks are used instead (run 3 S1; the footer says
    /// [`PLACEHOLDERS_UNCONFIRMED`]).
    pub placeholders_unconfirmed: bool,
    /// The chosen terminal suggests iTerm2 pictures but the environment
    /// did not confirm them, so half blocks (or the probe's answer) are
    /// used instead (Q9, QA-1702; the app says so once).
    pub iterm2_unconfirmed: bool,
}

impl Default for Graphics {
    fn default() -> Self {
        Self {
            protocol: GraphicsProtocol::Halfblocks,
            // What `detect` answers when nothing is known (so the first
            // detection of such a terminal changes nothing).
            cell: HALFBLOCK_CELL,
            source: "not probed",
            cell_source: "default",
            measured: None,
            cell_mismatch: None,
            tmux: false,
            passthrough_off: false,
            placeholders_unconfirmed: false,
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

    /// Why another protocol than the one asked for or detected draws (the
    /// Render footer's reason), if any.
    pub fn why(&self) -> Option<&'static str> {
        if self.passthrough_off {
            Some(PASSTHROUGH_OFF)
        } else if self.placeholders_unconfirmed {
            Some(PLACEHOLDERS_UNCONFIRMED)
        } else {
            None
        }
    }
}

/// One cell in pixels from an area's pixels and its size in cells; `None`
/// when either is missing or zero.
pub fn per_cell(px: Option<(u16, u16)>, cells: Option<(u16, u16)>) -> Option<(u16, u16)> {
    let ((pw, ph), (cw, ch)) = px.zip(cells)?;
    let w = pw.checked_div(cw)?;
    let h = ph.checked_div(ch)?;
    (w > 0 && h > 0).then_some((w, h))
}

/// The protocol and cell size from the probe `replies` (`None`: not
/// probed), `env`, the terminal's size in cells and the `[render]
/// graphics` choice. Order for `auto`: kitty graphics reply (inside tmux:
/// the outer terminal's, through passthrough, when that terminal is known
/// to draw placeholders) → iTerm2 variables (inside tmux also: tmux says
/// its client is WezTerm or iTerm2) → Sixel in DA1 (inside tmux: tmux's
/// own Sixel and its client's) → half blocks.
#[allow(dead_code)] // the app calls `detect_with`; tests and R2 callers use this
pub fn detect(
    replies: Option<&GraphicsReplies>,
    env: &GraphicsEnv,
    cells: Option<(u16, u16)>,
    choice: GraphicsChoice,
) -> Graphics {
    detect_with(replies, env, cells, choice, None, None, None)
}

/// [`detect`] with the iTerm2 decision of a terminal the user chose (Q9,
/// `onboarding.md` §6.2): `Some(_)` replaces the environment list (the
/// choice beats detection); kitty and Sixel stay probe-confirmed, and
/// iTerm2 pictures are only turned on by a choice when the environment
/// confirms them ([`GraphicsEnv::iterm2_confirmed`]), so a choice never
/// makes hexe send a protocol the terminal cannot take.
///
/// The cell size (renderer audit D2): what the terminal **measured** wins
/// over `[render] cell_px`, because a picture sized from a wrong cell is
/// squeezed (kitty, iTerm2) or overflows its pane and scrolls the screen
/// (Sixel). Measured is the cell-size reply (`CSI 16 t`), else the window
/// pixels (`CSI 14 t`) ÷ `cells` (the size in cells when that reply
/// came), else `tty_cell` (the tty's own `TIOCGWINSZ` pixels ÷ cells,
/// [`per_cell`]). `cell_px` is the fallback when nothing was measured,
/// then [`DEFAULT_CELL`].
///
/// One exception: inside tmux with kitty or iTerm2 pictures the reply is
/// tmux's own guess, not the outer terminal that draws the passthrough
/// picture, so a set `cell_px` still wins there (what it was added for).
/// Sixel always uses the measured cell: whoever answered the query (the
/// terminal, or tmux) is who parses the Sixel and lays it out in cells.
///
/// Inside tmux (renderer audit D4, run 3 S1): kitty is chosen when the
/// terminal around tmux answered the query sent through passthrough
/// **and** is known to draw Unicode placeholders, the only kitty
/// placement that works through tmux: tmux says its client is kitty
/// ≥ 0.28 or Ghostty ([`crate::terminal::tmux::Outer`]), or the user says
/// so (`[render] kitty_placeholders`). WezTerm answers the query but
/// draws a virtual placement at the cursor, over the UI: for WezTerm (and
/// iTerm2) the iTerm2 protocol is chosen instead, which passthrough places
/// correctly. Any other or unknown terminal that answered gets no kitty
/// picture under `auto`: Sixel if there is, else half blocks with
/// [`Graphics::placeholders_unconfirmed`]. A forced `protocol = "kitty"`
/// is the user's word and is not second-guessed. A **direct** kitty answer
/// means there is no tmux in between, whatever the environment says (a
/// terminal started from a tmux pane inherits `$TMUX`). Sixel stays
/// tmux's own business (it parses and re-emits it), and is chosen when
/// both ends can (run 3 S5): tmux's DA1 lists Sixel (`?1;2;4c`, which it
/// answers whatever terminal is around it) **and** tmux says its client
/// has the `sixel` feature ([`crate::terminal::tmux::Client::sixel`]:
/// xterm as a VT340, foot, WezTerm, …; a plain xterm has not). A kitty or iTerm2
/// picture that cannot get through because tmux says `allow-passthrough`
/// is off becomes half blocks, also when `[render] protocol` forces it
/// (the escapes would be dropped and only the underlay would show); under
/// `auto`, no answer through tmux counts as off too unless tmux says it is
/// on (then the terminal simply has no kitty graphics). Either way
/// [`Graphics::passthrough_off`] is set.
pub fn detect_with(
    replies: Option<&GraphicsReplies>,
    env: &GraphicsEnv,
    cells: Option<(u16, u16)>,
    choice: GraphicsChoice,
    iterm2: Option<bool>,
    cell_px: Option<(u16, u16)>,
    tty_cell: Option<(u16, u16)>,
) -> Graphics {
    let r = replies.copied().unwrap_or_default();
    let profile = iterm2;
    let wanted = iterm2 == Some(true) && choice == GraphicsChoice::Auto;
    let iterm2 = match iterm2 {
        Some(true) => env.iterm2_confirmed(),
        Some(false) => false,
        None => env.iterm2(),
    };
    // tmux drops the direct query, so a direct answer is the terminal's
    // own: the environment's tmux is not in between (an inherited `$TMUX`).
    // Run 4 R4-5: nor is it when the server `$TMUX` names is dead or none
    // of its panes is hexe's terminal (a Sixel terminal has no kitty
    // answer to tell).
    let tmux = env.tmux() && !r.kitty && r.tmux_pane != Some(false);
    let outer = r.tmux_client.map(|c| c.terminal).filter(|_| tmux);
    // The terminal around tmux has kitty graphics; hexe may only use them
    // through placeholders there.
    let through = tmux && r.kitty_passthrough;
    let placeholders = env.kitty_placeholders
        || outer.is_some_and(crate::terminal::tmux::Outer::kitty_placeholders);
    // tmux's client draws iTerm2 pictures and passthrough reaches it. A
    // chosen terminal profile without them still says no.
    let outer_iterm2 = profile != Some(false)
        && outer.is_some_and(crate::terminal::tmux::Outer::iterm2)
        && (r.kitty_passthrough || r.tmux_passthrough == Some(true));
    // Run 3 S5: tmux's own DA1 lists Sixel whatever terminal is around it,
    // so inside tmux it counts only when tmux also says its client draws
    // Sixel (then tmux hands the picture on).
    let sixel = r.sixel || (tmux && r.tmux_sixel && r.tmux_client.is_some_and(|c| c.sixel));
    let (protocol, source) = match choice {
        GraphicsChoice::Fixed(p) => (p, "[render] protocol"),
        GraphicsChoice::Auto if r.kitty || (through && placeholders) => {
            (GraphicsProtocol::Kitty, "detected")
        }
        GraphicsChoice::Auto if iterm2 || outer_iterm2 => (GraphicsProtocol::Iterm2, "detected"),
        GraphicsChoice::Auto if sixel => (GraphicsProtocol::Sixel, "detected"),
        GraphicsChoice::Auto if replies.is_some() => (GraphicsProtocol::Halfblocks, "detected"),
        GraphicsChoice::Auto => (GraphicsProtocol::Halfblocks, "not probed"),
    };
    let measured = r
        .cell
        .map(|c| (c, "reported"))
        .or_else(|| per_cell(r.window, cells).map(|c| (c, "window")))
        .or_else(|| tty_cell.map(|c| (c, "tty")));
    // Inside tmux, asked: what is known about passthrough.
    let asked = tmux && replies.is_some();
    let known_off = asked && r.tmux_passthrough == Some(false);
    let silent = asked && r.tmux_passthrough.is_none() && !r.kitty_passthrough;
    let needs = matches!(protocol, GraphicsProtocol::Kitty | GraphicsProtocol::Iterm2);
    let passthrough_off = match choice {
        _ if needs => known_off,
        GraphicsChoice::Auto => protocol == GraphicsProtocol::Halfblocks && (known_off || silent),
        GraphicsChoice::Fixed(_) => false,
    };
    // Run 3 S1: kitty answered through tmux, but placeholders are not
    // known to work there and nothing else was found.
    let placeholders_unconfirmed = choice == GraphicsChoice::Auto
        && through
        && !placeholders
        && protocol == GraphicsProtocol::Halfblocks
        && !passthrough_off;
    let (protocol, source) = if passthrough_off && needs {
        (GraphicsProtocol::Halfblocks, PASSTHROUGH_OFF)
    } else if placeholders_unconfirmed {
        (protocol, PLACEHOLDERS_UNCONFIRMED)
    } else {
        (protocol, source)
    };
    let passthrough =
        tmux && matches!(protocol, GraphicsProtocol::Kitty | GraphicsProtocol::Iterm2);
    let (cell, cell_source) = match (measured, cell_px) {
        (Some(_), Some(c)) if passthrough => (c, "[render] cell_px"),
        (Some((m, from)), _) => (m, from),
        (None, Some(c)) => (c, "[render] cell_px"),
        // Nothing known: half blocks lay a page out for 8 × 16 cells (the
        // picture and Chromium's viewport use the same cell).
        (None, None) if protocol == GraphicsProtocol::Halfblocks => (HALFBLOCK_CELL, "default"),
        (None, None) => (DEFAULT_CELL, "default"),
    };
    let measured = measured.map(|(m, _)| m);
    Graphics {
        protocol,
        cell,
        source,
        cell_source,
        measured,
        cell_mismatch: cell_px
            .zip(measured)
            .and_then(|(c, m)| mismatch(c, m).then_some(c)),
        tmux,
        passthrough_off,
        placeholders_unconfirmed,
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

    /// Audit D3: a page for a half-block terminal is sized from the
    /// measured (or configured) cell, else from an assumed 8 × 16 one;
    /// pixel protocols keep the default cell.
    #[test]
    fn half_block_pages_assume_an_8_by_16_cell() {
        let x = env("xterm-256color", None);
        let none = GraphicsReplies::default();
        let auto = GraphicsChoice::Auto;
        let g = detect_with(Some(&none), &x, None, auto, None, None, None);
        assert_eq!((g.protocol, g.cell), (G::Halfblocks, HALFBLOCK_CELL));
        assert_eq!(g.env().cell_px, HALFBLOCK_CELL, "Chromium's viewport");
        assert!(!g.env().has_pixels());
        // Measured or configured: that cell.
        let g = detect_with(Some(&none), &x, None, auto, None, None, Some((9, 18)));
        assert_eq!(g.env().cell_px, (9, 18));
        let g = detect_with(Some(&none), &x, None, auto, None, Some((12, 24)), None);
        assert_eq!(g.env().cell_px, (12, 24));
        // tmux without a detected protocol is the same case.
        let t = env("tmux-256color", None);
        let g = detect_with(Some(&none), &t, None, auto, None, None, None);
        assert_eq!(
            (g.protocol, g.env().cell_px),
            (G::Halfblocks, HALFBLOCK_CELL)
        );
        // A pixel protocol with nothing measured keeps the default.
        let sixel = GraphicsChoice::Fixed(G::Sixel);
        let g = detect_with(Some(&none), &x, None, sixel, None, None, None);
        assert_eq!(g.env().cell_px, DEFAULT_CELL);
    }

    /// Audit D2: a measured cell (reply → window → tty) wins over
    /// `[render] cell_px`, which is the fallback when nothing was
    /// measured; then the default.
    #[test]
    fn the_measured_cell_wins_over_the_configured_one() {
        let x = env("xterm-256color", None);
        let auto = GraphicsChoice::Auto;
        let cells = Some((80, 24));
        let both = GraphicsReplies {
            kitty: true,
            cell: Some((10, 20)),
            window: Some((800, 600)),
            ..GraphicsReplies::default()
        };
        let cfg = Some((64, 64));
        let tty = per_cell(Some((640, 384)), cells);
        let g = detect_with(Some(&both), &x, cells, auto, None, cfg, tty);
        assert_eq!((g.cell, g.cell_source), ((10, 20), "reported"));
        assert_eq!(g.env().cell_px, (10, 20), "what Chromium sizes from");
        assert_eq!(g.measured, Some((10, 20)));
        let window = GraphicsReplies {
            window: Some((800, 600)),
            ..GraphicsReplies::default()
        };
        let g = detect_with(Some(&window), &x, cells, auto, None, cfg, tty);
        assert_eq!((g.cell, g.cell_source), ((10, 25), "window"));
        // Neither reply: the tty's own pixels (TIOCGWINSZ).
        let none = GraphicsReplies::default();
        let g = detect_with(Some(&none), &x, cells, auto, None, cfg, tty);
        assert_eq!((g.cell, g.cell_source), ((8, 16), "tty"));
        // Zero pixels (most ssh and tmux ttys) are no measurement.
        for px in [None, Some((0, 0)), Some((640, 0)), Some((40, 384))] {
            let tty = per_cell(px, cells);
            let g = detect_with(Some(&none), &x, cells, auto, None, cfg, tty);
            assert_eq!((g.cell, g.cell_source), ((64, 64), "[render] cell_px"));
            assert_eq!((g.measured, g.cell_mismatch), (None, None));
        }
        let g = detect_with(None, &x, None, auto, None, Some((7, 14)), None);
        assert_eq!((g.cell, g.cell_source), ((7, 14), "[render] cell_px"));
        // Auto: reply → window → default.
        let g = detect_with(Some(&both), &x, cells, auto, None, None, None);
        assert_eq!((g.cell, g.cell_source), ((10, 20), "reported"));
        let g = detect_with(Some(&window), &x, cells, auto, None, None, None);
        assert_eq!((g.cell, g.cell_source), ((10, 25), "window"));
        let g = detect_with(None, &x, None, auto, None, None, None);
        assert_eq!((g.cell, g.cell_source), (HALFBLOCK_CELL, "default"));
        let kitty = GraphicsChoice::Fixed(G::Kitty);
        let g = detect_with(None, &x, None, kitty, None, None, None);
        assert_eq!((g.cell, g.cell_source), (DEFAULT_CELL, "default"));
    }

    /// Audit D2: `cell_px` more than 15 % off the measured cell is flagged
    /// (the app warns once); a close one is not.
    #[test]
    fn a_configured_cell_far_from_the_measured_one_is_a_mismatch() {
        assert!(mismatch((64, 64), (8, 16)));
        assert!(!mismatch((6, 12), (6, 13)), "8 % is close enough");
        assert!(mismatch((6, 12), (16, 32)));
        assert!(mismatch((8, 19), (8, 16)), "one side is enough");
        assert!(!mismatch((9, 18), (8, 16)), "12.5 %");
        assert!(
            !mismatch((1, 1), (0, 0)),
            "a zero measurement never divides"
        );
        let x = env("xterm-256color", None);
        let r = GraphicsReplies {
            cell: Some((8, 16)),
            ..GraphicsReplies::default()
        };
        let auto = GraphicsChoice::Auto;
        let g = detect_with(Some(&r), &x, None, auto, None, Some((64, 64)), None);
        assert_eq!(g.cell_mismatch, Some((64, 64)));
        let g = detect_with(Some(&r), &x, None, auto, None, Some((8, 17)), None);
        assert_eq!(g.cell_mismatch, None);
        let g = detect_with(Some(&r), &x, None, auto, None, None, None);
        assert_eq!(g.cell_mismatch, None);
    }

    /// Inside tmux the reply is tmux's own guess: a set `cell_px` still
    /// wins for the passthrough protocols (kitty, iTerm2), but Sixel, which
    /// tmux itself parses and lays out, always uses the measured cell.
    #[test]
    fn tmux_keeps_the_configured_cell_for_passthrough_pictures_only() {
        let t = env("tmux-256color", None);
        let r = GraphicsReplies {
            cell: Some((16, 32)),
            ..GraphicsReplies::default()
        };
        let cfg = Some((8, 16));
        for p in [G::Kitty, G::Iterm2] {
            let g = detect_with(
                Some(&r),
                &t,
                None,
                GraphicsChoice::Fixed(p),
                None,
                cfg,
                None,
            );
            assert_eq!((g.cell, g.cell_source), ((8, 16), "[render] cell_px"));
            assert_eq!(g.cell_mismatch, cfg, "still said once");
        }
        for p in [G::Sixel, G::Halfblocks] {
            let g = detect_with(
                Some(&r),
                &t,
                None,
                GraphicsChoice::Fixed(p),
                None,
                cfg,
                None,
            );
            assert_eq!((g.cell, g.cell_source), ((16, 32), "reported"), "{p:?}");
        }
        let g = detect_with(Some(&r), &t, None, GraphicsChoice::Auto, None, None, None);
        assert_eq!((g.cell, g.cell_source), ((16, 32), "reported"));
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
        // No size in cells, or a zero one: the default (half blocks here,
        // as nothing answered for a pixel protocol).
        assert_eq!(
            detect(Some(&r), &x, Some((0, 0)), GraphicsChoice::Auto).cell,
            HALFBLOCK_CELL
        );
        assert_eq!(
            detect(Some(&r), &x, None, GraphicsChoice::Auto).cell,
            HALFBLOCK_CELL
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
            let g = detect_with(
                none,
                &plain,
                None,
                GraphicsChoice::Auto,
                Some(true),
                None,
                None,
            );
            assert_eq!(g.protocol, G::Halfblocks, "{plain:?}");
            assert!(g.iterm2_unconfirmed);
        }
        // The terminal's own variables confirm it.
        let iterm = env("xterm-256color", Some("iTerm.app"));
        let g = detect_with(
            none,
            &iterm,
            None,
            GraphicsChoice::Auto,
            Some(true),
            None,
            None,
        );
        assert_eq!(g.protocol, G::Iterm2);
        assert!(!g.iterm2_unconfirmed);
        let mut wez = env("xterm-256color", None);
        wez.wezterm_pane = Some("0".into());
        assert_eq!(
            detect_with(
                none,
                &wez,
                None,
                GraphicsChoice::Auto,
                Some(true),
                None,
                None
            )
            .protocol,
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
        // Audit D4: `$TMUX` alone is enough (TERM overridden in tmux.conf).
        let snapshot = crate::terminal::profile::Snapshot {
            term: Some("xterm-256color".into()),
            tmux: Some("/tmp/tmux-1000/default,4242,0".into()),
            ..Default::default()
        };
        let e = GraphicsEnv::from_snapshot(&snapshot);
        assert!(e.tmux_var && e.tmux());
        // Another multiplexer's variable is not tmux; an empty one is unset.
        let snapshot = crate::terminal::profile::Snapshot {
            term: Some("xterm-256color".into()),
            zellij: Some("0".into()),
            tmux: Some(String::new()),
            ..Default::default()
        };
        let e = GraphicsEnv::from_snapshot(&snapshot);
        assert!(e.multiplexer_var && !e.tmux_var && !e.tmux());
    }

    fn in_tmux() -> GraphicsEnv {
        GraphicsEnv {
            tmux_var: true,
            multiplexer_var: true,
            ..env("xterm-256color", None)
        }
    }

    fn client(terminal: crate::terminal::tmux::Outer) -> Option<crate::terminal::tmux::Client> {
        Some(crate::terminal::tmux::Client {
            terminal,
            sixel: false,
        })
    }

    /// Run 3 S5: tmux answers DA1 with `?1;2;4c` in every terminal, so
    /// `auto` inside tmux picks Sixel only when tmux also says its client
    /// draws it: foot and xterm as a VT340 do, a plain xterm does not.
    #[test]
    fn inside_tmux_sixel_needs_tmux_and_its_client_to_have_it() {
        use crate::terminal::tmux::{Client, Outer};
        let auto = GraphicsChoice::Auto;
        let t = in_tmux();
        let replies = |tmux_sixel: bool, client: Option<bool>| GraphicsReplies {
            tmux_sixel,
            tmux_passthrough: Some(false),
            tmux_client: client.map(|sixel| Client {
                terminal: Outer::Other,
                sixel,
            }),
            cell: Some((9, 18)),
            ..GraphicsReplies::default()
        };
        // foot, xterm -ti vt340: Sixel, at tmux's measured cell, and no
        // word about passthrough (Sixel needs none).
        let g = detect(Some(&replies(true, Some(true))), &t, None, auto);
        assert_eq!((g.protocol, g.source), (G::Sixel, "detected"));
        assert_eq!((g.cell, g.cell_source), ((9, 18), "reported"));
        assert!(g.tmux && !g.passthrough_off && g.why().is_none());
        assert!(g.env().has_pixels());
        // Plain xterm (tmux still says `?1;2;4c`), a tmux that cannot be
        // asked, a tmux built without Sixel: half blocks.
        for (tmux_sixel, client) in [
            (true, Some(false)),
            (true, None),
            (false, Some(true)),
            (false, None),
        ] {
            let g = detect(Some(&replies(tmux_sixel, client)), &t, None, auto);
            assert_eq!(g.protocol, G::Halfblocks, "{tmux_sixel} {client:?}");
        }
        // Outside tmux that reply and that client mean nothing.
        let x = env("xterm-256color", None);
        let g = detect(Some(&replies(true, Some(true))), &x, None, auto);
        assert_eq!(g.protocol, G::Halfblocks);
        // kitty with placeholders still comes first; WezTerm's iTerm2 too,
        // and with passthrough off WezTerm gets Sixel instead of half
        // blocks.
        let kitty = GraphicsReplies {
            kitty_passthrough: true,
            tmux_passthrough: Some(true),
            tmux_client: Some(Client {
                terminal: Outer::Kitty,
                sixel: true,
            }),
            ..replies(true, None)
        };
        assert_eq!(detect(Some(&kitty), &t, None, auto).protocol, G::Kitty);
        let wezterm = GraphicsReplies {
            tmux_client: Some(Client {
                terminal: Outer::WezTerm,
                sixel: true,
            }),
            ..kitty
        };
        assert_eq!(detect(Some(&wezterm), &t, None, auto).protocol, G::Iterm2);
        let off = GraphicsReplies {
            kitty_passthrough: false,
            tmux_passthrough: Some(false),
            ..wezterm
        };
        let g = detect(Some(&off), &t, None, auto);
        assert_eq!((g.protocol, g.passthrough_off), (G::Sixel, false));
        // A forced protocol is the user's word.
        let forced = GraphicsChoice::Fixed(G::Sixel);
        let g = detect(Some(&replies(false, None)), &t, None, forced);
        assert_eq!(g.protocol, G::Sixel);
    }

    /// Audit D4, precedence inside tmux under `auto`: the outer terminal's
    /// kitty answer (through passthrough; run 3 S1: when tmux says it is
    /// a terminal with placeholders) → Sixel (tmux's own) → half blocks;
    /// outside tmux that answer means nothing.
    #[test]
    fn inside_tmux_auto_picks_kitty_from_the_passthrough_answer() {
        use crate::terminal::tmux::Outer;
        let auto = GraphicsChoice::Auto;
        let t = in_tmux();
        let through = GraphicsReplies {
            kitty_passthrough: true,
            tmux_passthrough: Some(true),
            tmux_client: client(Outer::Kitty),
            sixel: true,
            cell: Some((9, 18)),
            ..GraphicsReplies::default()
        };
        let g = detect(Some(&through), &t, None, auto);
        assert_eq!((g.protocol, g.source), (G::Kitty, "detected"));
        assert!(g.tmux && !g.passthrough_off && g.why().is_none());
        let ghostty = GraphicsReplies {
            tmux_client: client(Outer::Ghostty),
            ..through
        };
        assert_eq!(detect(Some(&ghostty), &t, None, auto).protocol, G::Kitty);
        // tmux's setting unknown (before 3.3): the answer is enough.
        let unknown = GraphicsReplies {
            tmux_passthrough: None,
            ..through
        };
        let g = detect(Some(&unknown), &t, None, auto);
        assert_eq!((g.protocol, g.passthrough_off), (G::Kitty, false));
        // No kitty outside, tmux has Sixel: tmux's native Sixel, no note.
        for setting in [Some(true), Some(false), None] {
            let sixel = GraphicsReplies {
                sixel: true,
                tmux_passthrough: setting,
                ..GraphicsReplies::default()
            };
            let g = detect(Some(&sixel), &t, None, auto);
            assert_eq!((g.protocol, g.passthrough_off), (G::Sixel, false));
        }
        // Not inside tmux: an id-32 answer is not believed.
        let x = env("xterm-256color", None);
        let g = detect(Some(&through), &x, None, auto);
        assert_eq!(g.protocol, G::Sixel);
        // A forced protocol still wins over the answer.
        let g = detect(Some(&through), &t, None, GraphicsChoice::Fixed(G::Sixel));
        assert_eq!((g.protocol, g.passthrough_off), (G::Sixel, false));
    }

    /// Run 3 S1: WezTerm 20240203 answers the kitty query through tmux but
    /// draws a virtual placement at the cursor, over the UI. Under `auto`
    /// kitty is only picked through tmux for a terminal known to draw
    /// placeholders; WezTerm gets iTerm2 pictures; an unknown terminal
    /// gets no passthrough picture at all.
    #[test]
    fn inside_tmux_kitty_needs_a_terminal_known_for_placeholders() {
        use crate::terminal::tmux::Outer;
        let auto = GraphicsChoice::Auto;
        let t = in_tmux();
        let answered = |terminal: Option<Outer>| GraphicsReplies {
            kitty_passthrough: true,
            tmux_passthrough: Some(true),
            tmux_client: terminal.and_then(client),
            cell: Some((9, 18)),
            ..GraphicsReplies::default()
        };
        // WezTerm (the audit's case) and iTerm2: iTerm2 through passthrough.
        for outer in [Outer::WezTerm, Outer::Iterm2] {
            let g = detect(Some(&answered(Some(outer))), &t, None, auto);
            assert_eq!((g.protocol, g.source), (G::Iterm2, "detected"), "{outer:?}");
            assert!(g.tmux && g.why().is_none() && !g.placeholders_unconfirmed);
        }
        // WezTerm with its kitty graphics turned off: tmux saying that
        // passthrough is on is enough for iTerm2 pictures.
        let quiet = GraphicsReplies {
            kitty_passthrough: false,
            ..answered(Some(Outer::WezTerm))
        };
        assert_eq!(detect(Some(&quiet), &t, None, auto).protocol, G::Iterm2);
        // Passthrough off or unknown: nothing would arrive.
        for setting in [Some(false), None] {
            let off = GraphicsReplies {
                tmux_passthrough: setting,
                ..quiet
            };
            let g = detect(Some(&off), &t, None, auto);
            assert_eq!((g.protocol, g.passthrough_off), (G::Halfblocks, true));
        }
        // A chosen terminal profile without iTerm2 pictures still says no.
        let g = detect_with(
            Some(&answered(Some(Outer::WezTerm))),
            &t,
            None,
            auto,
            Some(false),
            None,
            None,
        );
        assert_eq!(g.protocol, G::Halfblocks);
        assert!(g.placeholders_unconfirmed);
        // Another terminal, or tmux could not say which (ssh into a host
        // without this tmux server, no client attached): the safe choice,
        // which never draws over the UI, and the footer's reason.
        for outer in [Some(Outer::Other), None] {
            let g = detect(Some(&answered(outer)), &t, None, auto);
            assert_eq!(
                (g.protocol, g.source),
                (G::Halfblocks, PLACEHOLDERS_UNCONFIRMED),
                "{outer:?}"
            );
            assert!(g.placeholders_unconfirmed && !g.passthrough_off);
            assert_eq!(g.why(), Some("kitty placeholders unconfirmed"));
            assert!(!g.env().has_pixels());
            // The cell is tmux's measurement (no passthrough picture).
            assert_eq!((g.cell, g.cell_source), ((9, 18), "reported"));
            // Sixel, when there is, needs no reason.
            let sixel = GraphicsReplies {
                sixel: true,
                ..answered(outer)
            };
            let g = detect(Some(&sixel), &t, None, auto);
            assert_eq!((g.protocol, g.source), (G::Sixel, "detected"));
            assert!(!g.placeholders_unconfirmed && g.why().is_none());
            // The user's word: `kitty_placeholders = true`, or a forced
            // protocol, stay as set.
            let said = GraphicsEnv {
                kitty_placeholders: true,
                ..in_tmux()
            };
            let g = detect(Some(&answered(outer)), &said, None, auto);
            assert_eq!((g.protocol, g.source), (G::Kitty, "detected"));
            let forced = GraphicsChoice::Fixed(G::Kitty);
            let g = detect(Some(&answered(outer)), &t, None, forced);
            assert_eq!((g.protocol, g.source), (G::Kitty, "[render] protocol"));
            assert!(!g.placeholders_unconfirmed);
        }
        // The setting alone finds no kitty where nothing answered.
        let said = GraphicsEnv {
            kitty_placeholders: true,
            ..in_tmux()
        };
        let none = GraphicsReplies {
            tmux_passthrough: Some(true),
            ..GraphicsReplies::default()
        };
        assert_eq!(
            detect(Some(&none), &said, None, auto).protocol,
            G::Halfblocks
        );
        // Outside tmux nothing changes: WezTerm's direct answer is kitty,
        // placed directly.
        let direct = GraphicsReplies {
            kitty: true,
            ..GraphicsReplies::default()
        };
        let wez = env("xterm-256color", Some("WezTerm"));
        let g = detect(Some(&direct), &wez, None, auto);
        assert_eq!((g.protocol, g.tmux), (G::Kitty, false));
        assert!(PLACEHOLDERS_UNCONFIRMED.chars().count() <= 32);
    }

    /// Run 3 S1: a terminal started from a tmux pane inherits `$TMUX`. Its
    /// direct answer to the kitty query (tmux drops that query) shows
    /// there is no tmux in between: no placeholders, no passthrough
    /// wrapping.
    #[test]
    fn a_direct_kitty_answer_means_no_tmux_in_between() {
        let direct = GraphicsReplies {
            kitty: true,
            cell: Some((9, 18)),
            ..GraphicsReplies::default()
        };
        for choice in [GraphicsChoice::Auto, GraphicsChoice::Fixed(G::Kitty)] {
            let g = detect_with(
                Some(&direct),
                &in_tmux(),
                None,
                choice,
                None,
                Some((7, 14)),
                None,
            );
            assert_eq!((g.protocol, g.tmux), (G::Kitty, false));
            assert_eq!((g.cell, g.cell_source), ((9, 18), "reported"));
            assert!(!g.passthrough_off);
        }
        // Not probed, or no direct answer: the environment decides.
        assert!(detect(None, &in_tmux(), None, GraphicsChoice::Auto).tmux);
        let none = GraphicsReplies::default();
        assert!(detect(Some(&none), &in_tmux(), None, GraphicsChoice::Auto).tmux);
    }

    /// Run 4, R4-5: foot started from a tmux pane inherits `$TMUX` (and
    /// `TERM_PROGRAM=tmux`); its own DA1 says Sixel and nothing answers
    /// the kitty query. The server `$TMUX` names is dead, or lists no pane
    /// on hexe's terminal: not inside tmux, so the Sixel is not cut to
    /// tmux's bands. A server that lists hexe's tty, or no answer from it
    /// in time, keeps the environment's word.
    #[test]
    fn an_inherited_tmux_without_hexe_in_a_pane_is_no_tmux() {
        let foot = GraphicsReplies {
            sixel: true,
            cell: Some((9, 18)),
            ..GraphicsReplies::default()
        };
        let env = GraphicsEnv {
            tmux_var: true,
            multiplexer_var: true,
            ..env("foot", Some("tmux"))
        };
        let with = |tmux_pane| GraphicsReplies { tmux_pane, ..foot };
        let g = detect(Some(&with(Some(false))), &env, None, GraphicsChoice::Auto);
        assert_eq!((g.protocol, g.tmux), (G::Sixel, false));
        assert!(!g.passthrough_off && g.why().is_none());
        for pane in [Some(true), None] {
            let g = detect(Some(&with(pane)), &env, None, GraphicsChoice::Auto);
            assert!(g.tmux, "{pane:?}");
        }
    }

    /// Audit D4: with passthrough off pictures are half blocks and the
    /// flag for the one-time note is set: tmux says off (also against a
    /// forced kitty or iTerm2), or under `auto` nothing answered through
    /// tmux and tmux did not say it is on.
    #[test]
    fn passthrough_off_falls_back_to_half_blocks() {
        let auto = GraphicsChoice::Auto;
        let t = in_tmux();
        let off = GraphicsReplies {
            tmux_passthrough: Some(false),
            cell: Some((9, 18)),
            ..GraphicsReplies::default()
        };
        let g = detect(Some(&off), &t, None, auto);
        assert_eq!((g.protocol, g.passthrough_off), (G::Halfblocks, true));
        assert!(!g.env().has_pixels());
        for forced in [G::Kitty, G::Iterm2] {
            let g = detect(Some(&off), &t, None, GraphicsChoice::Fixed(forced));
            assert_eq!(
                (g.protocol, g.source, g.passthrough_off),
                (G::Halfblocks, PASSTHROUGH_OFF, true),
                "{forced:?}"
            );
            // The cell is tmux's measurement again (no passthrough picture).
            let g = detect_with(
                Some(&off),
                &t,
                None,
                GraphicsChoice::Fixed(forced),
                None,
                Some((7, 14)),
                None,
            );
            assert_eq!((g.cell, g.cell_source), ((9, 18), "reported"));
        }
        // Forced Sixel or half blocks need no passthrough: nothing to say.
        for forced in [G::Sixel, G::Halfblocks] {
            let g = detect(Some(&off), &t, None, GraphicsChoice::Fixed(forced));
            assert_eq!((g.protocol, g.passthrough_off), (forced, false));
        }
        // tmux could not be asked and nothing came through: off, under
        // auto; a forced protocol is the user's word then.
        let silent = GraphicsReplies::default();
        let g = detect(Some(&silent), &t, None, auto);
        assert_eq!((g.protocol, g.passthrough_off), (G::Halfblocks, true));
        let g = detect(Some(&silent), &t, None, GraphicsChoice::Fixed(G::Kitty));
        assert_eq!((g.protocol, g.passthrough_off), (G::Kitty, false));
        // tmux says on and nothing came through: the terminal has no
        // kitty graphics; passthrough is not the reason.
        let on = GraphicsReplies {
            tmux_passthrough: Some(true),
            ..GraphicsReplies::default()
        };
        let g = detect(Some(&on), &t, None, auto);
        assert_eq!((g.protocol, g.passthrough_off), (G::Halfblocks, false));
        let g = detect(Some(&on), &t, None, GraphicsChoice::Fixed(G::Kitty));
        assert_eq!((g.protocol, g.passthrough_off), (G::Kitty, false));
        // Not probed (graphics not asked about), or not inside tmux: never.
        let g = detect(None, &t, None, GraphicsChoice::Fixed(G::Kitty));
        assert_eq!((g.protocol, g.passthrough_off), (G::Kitty, false));
        let x = env("xterm-256color", None);
        let g = detect(Some(&off), &x, None, GraphicsChoice::Fixed(G::Kitty));
        assert_eq!((g.protocol, g.passthrough_off), (G::Kitty, false));
        let g = detect(Some(&silent), &x, None, auto);
        assert!(!g.passthrough_off);
        assert!(PASSTHROUGH_OFF_NOTE.contains("set -g allow-passthrough on"));
        assert!(PASSTHROUGH_OFF_NOTE.chars().count() <= 48);
    }
}
