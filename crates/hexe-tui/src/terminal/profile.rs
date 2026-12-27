//! Which terminal hexe runs in, and what that suggests (Q9,
//! `docs/ux/onboarding.md` §6).
//!
//! [`detect`] is a **pure function** from an injected [`Snapshot`] (a
//! handful of plain environment variables, read once by
//! [`Snapshot::from_env`]) and the A6 probe's answers already collected
//! ([`ProbeFacts`]) to a [`Detection`]: the terminal, the multiplexer it
//! runs under (a modifier, not an environment) and how sure it is. It asks
//! the terminal nothing, reads no file and cannot block: detection is
//! evidence, not proof, and the row says which evidence it used.
//!
//! A [`Profile`] is the small table of defaults a terminal suggests (does it
//! expect the kitty keyboard protocol, which picture protocol, glyphs,
//! colour depth, the Option-as-Meta note). A [`Multiplexer`] adds the keys
//! it takes before hexe sees them ([`Multiplexer::grabs`]). The profile
//! changes **defaults and hints only** (the chord shown first, `auto`
//! values); never the keymap, the bytes hexe sends or scope.
//!
//! Precedence (§6.2, decided): an explicit `[ui]`/`[render]` key beats the
//! profile, `[ui] terminal = "<id>"` beats detection, and the probe keeps
//! the last word on the keyboard protocol and on pictures: choosing kitty
//! never makes a kitty-only chord count as deliverable when the terminal
//! did not negotiate the protocol ([`TerminalState::keyboard_disagrees`]).

use crate::keymap::chord::{Key, KeyChord};
use crate::shell::glyphs::Glyphs;
use crate::theme::Depth;

/// Longest environment value kept (characters); a longer one is cut. A
/// hostile or garbage value can never grow detection's work or the text it
/// draws.
const MAX_VALUE_CHARS: usize = 64;

/// A terminal hexe can tell apart (or the user can pick).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TerminalId {
    /// kitty.
    Kitty,
    /// WezTerm.
    WezTerm,
    /// Ghostty.
    Ghostty,
    /// Alacritty.
    Alacritty,
    /// foot.
    Foot,
    /// iTerm2.
    Iterm2,
    /// macOS Terminal.app.
    TerminalApp,
    /// Windows Terminal.
    WindowsTerminal,
    /// GNOME Terminal and the other VTE terminals.
    Gnome,
    /// Konsole.
    Konsole,
    /// xterm.
    Xterm,
    /// The Linux virtual console.
    LinuxConsole,
    /// None of the above (or hexe cannot tell).
    #[default]
    Other,
}

impl TerminalId {
    /// Every terminal, in the step's row order.
    pub const ALL: [TerminalId; 13] = [
        TerminalId::Kitty,
        TerminalId::WezTerm,
        TerminalId::Ghostty,
        TerminalId::Alacritty,
        TerminalId::Foot,
        TerminalId::Iterm2,
        TerminalId::TerminalApp,
        TerminalId::WindowsTerminal,
        TerminalId::Gnome,
        TerminalId::Konsole,
        TerminalId::Xterm,
        TerminalId::LinuxConsole,
        TerminalId::Other,
    ];

    /// The `[ui] terminal` spelling.
    pub fn id(self) -> &'static str {
        match self {
            TerminalId::Kitty => "kitty",
            TerminalId::WezTerm => "wezterm",
            TerminalId::Ghostty => "ghostty",
            TerminalId::Alacritty => "alacritty",
            TerminalId::Foot => "foot",
            TerminalId::Iterm2 => "iterm2",
            TerminalId::TerminalApp => "terminal-app",
            TerminalId::WindowsTerminal => "windows-terminal",
            TerminalId::Gnome => "gnome",
            TerminalId::Konsole => "konsole",
            TerminalId::Xterm => "xterm",
            TerminalId::LinuxConsole => "linux-console",
            TerminalId::Other => "other",
        }
    }

    /// The name shown in the step, Settings and help.
    pub fn title(self) -> &'static str {
        match self {
            TerminalId::Kitty => "kitty",
            TerminalId::WezTerm => "WezTerm",
            TerminalId::Ghostty => "Ghostty",
            TerminalId::Alacritty => "Alacritty",
            TerminalId::Foot => "foot",
            TerminalId::Iterm2 => "iTerm2",
            TerminalId::TerminalApp => "Terminal.app",
            TerminalId::WindowsTerminal => "Windows Terminal",
            TerminalId::Gnome => "GNOME Terminal / VTE",
            TerminalId::Konsole => "Konsole",
            TerminalId::Xterm => "xterm",
            TerminalId::LinuxConsole => "Linux console",
            TerminalId::Other => "Other",
        }
    }

    /// Parses a `[ui] terminal` id (not `auto`).
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.id() == s)
    }

    /// Zero-based row of the step.
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|t| *t == self).unwrap_or(0)
    }
}

/// A terminal multiplexer between hexe and the terminal (a modifier).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Multiplexer {
    /// tmux.
    Tmux,
    /// zellij.
    Zellij,
    /// GNU screen.
    Screen,
}

impl Multiplexer {
    /// Every multiplexer, in the step's box order.
    pub const ALL: [Multiplexer; 3] = [Multiplexer::Tmux, Multiplexer::Zellij, Multiplexer::Screen];

    /// The `[ui] multiplexer` spelling.
    pub fn id(self) -> &'static str {
        match self {
            Multiplexer::Tmux => "tmux",
            Multiplexer::Zellij => "zellij",
            Multiplexer::Screen => "screen",
        }
    }

    /// Display name.
    pub fn title(self) -> &'static str {
        self.id()
    }

    /// Parses a `[ui] multiplexer` id (not `auto` or `none`).
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.id() == s)
    }

    /// True if this multiplexer's default bindings take `chord` before hexe
    /// sees it. `enhanced`: the kitty keyboard protocol is on, so a
    /// `Ctrl+Shift+letter` arrives as itself instead of collapsing onto
    /// `Ctrl+letter`.
    ///
    /// zellij (default, unlocked mode; checked against zellij 0.40–0.43):
    /// `Ctrl+G` lock, `Ctrl+P` pane, `Ctrl+T` tab, `Ctrl+N` resize,
    /// `Ctrl+H` move, `Ctrl+S` scroll, `Ctrl+O` session, `Ctrl+Q` quit.
    /// tmux: its default prefix `Ctrl+B`. screen: its prefix `Ctrl+A`. A
    /// user who rebound them knows; the help note says how to get through.
    pub fn grabs(self, chord: &KeyChord, enhanced: bool) -> bool {
        let m = chord.mods;
        if !m.ctrl || m.alt || m.super_ || (m.shift && enhanced) {
            return false;
        }
        let Key::Char(c) = chord.key else {
            return false;
        };
        let keys: &[char] = match self {
            Multiplexer::Zellij => &['g', 'p', 't', 'n', 'h', 's', 'o', 'q'],
            Multiplexer::Tmux => &['b'],
            Multiplexer::Screen => &['a'],
        };
        keys.contains(&c.to_ascii_lowercase())
    }

    /// The one help/step note about it.
    pub fn note(self) -> &'static str {
        match self {
            Multiplexer::Zellij => "zellij takes some Ctrl keys · lock it or use the palette",
            Multiplexer::Tmux => {
                "tmux may hide some keys and pictures: modified keys need its extended-keys \
                 option, pictures its allow-passthrough (HEXE never sets either)"
            }
            Multiplexer::Screen => {
                "screen may hide some keys and pictures: it takes its prefix key and passes \
                 no pictures"
            }
        }
    }
}

/// True if Konsole's default shortcuts take `chord` before hexe sees it
/// (each pressed in Konsole 25.04 with one tab and one view). A user who
/// changed them knows; only the order and mark of a label depend on this.
pub fn konsole_grabs(chord: &KeyChord) -> bool {
    let m = chord.mods;
    if m.alt || m.super_ {
        return false;
    }
    match chord.key {
        Key::Menu => true,
        Key::F(10) => m.shift && !m.ctrl,
        Key::F(11) => !m.shift && !m.ctrl,
        Key::Tab | Key::BackTab => m.ctrl,
        Key::Char(c) if m.ctrl && m.shift => "abcdfimnpqstvw".contains(c),
        // Punctuation is stored as the character produced: `<` is
        // `Ctrl+Shift+,`.
        Key::Char(c) if m.ctrl => "<>?()*+-=".contains(c),
        _ => false,
    }
}

/// Which picture protocol a profile suggests for `[render] protocol = auto`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pictures {
    /// The kitty graphics protocol (only once the probe confirms it).
    Kitty,
    /// iTerm2 inline images.
    Iterm2,
    /// Sixel (only once the probe confirms it).
    Sixel,
    /// Unicode half blocks.
    HalfBlocks,
}

impl Pictures {
    /// Short name for the "This sets" line.
    pub fn title(self) -> &'static str {
        match self {
            Pictures::Kitty => "kitty",
            Pictures::Iterm2 => "iTerm2",
            Pictures::Sixel => "Sixel",
            Pictures::HalfBlocks => "half blocks",
        }
    }
}

/// The defaults one terminal suggests (§6.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Profile {
    /// It speaks the kitty keyboard protocol (the push stays probe-gated).
    pub kitty_keyboard: bool,
    /// The picture protocol to suggest.
    pub pictures: Pictures,
    /// The glyph set for `[ui] glyphs = auto`.
    pub glyphs: Glyphs,
    /// The colour depth for `[ui] color = auto`.
    pub depth: Depth,
    /// Alt chords need "Option as Meta" (macOS terminals).
    pub option_meta_note: bool,
}

impl TerminalId {
    /// This terminal's profile; `None` for [`TerminalId::Other`] (nothing
    /// is suggested: every `auto` follows the environment as before).
    pub fn profile(self) -> Option<Profile> {
        use Pictures as P;
        let p = |kitty_keyboard, pictures, depth| Profile {
            kitty_keyboard,
            pictures,
            glyphs: Glyphs::Unicode,
            depth,
            option_meta_note: false,
        };
        Some(match self {
            TerminalId::Kitty => p(true, P::Kitty, Depth::TrueColor),
            TerminalId::WezTerm => p(true, P::Iterm2, Depth::TrueColor),
            TerminalId::Ghostty => p(true, P::HalfBlocks, Depth::TrueColor),
            TerminalId::Alacritty => p(true, P::HalfBlocks, Depth::TrueColor),
            TerminalId::Foot => p(true, P::Sixel, Depth::TrueColor),
            TerminalId::Iterm2 => Profile {
                option_meta_note: true,
                ..p(true, P::Iterm2, Depth::TrueColor)
            },
            TerminalId::TerminalApp => Profile {
                option_meta_note: true,
                ..p(false, P::HalfBlocks, Depth::C256)
            },
            TerminalId::WindowsTerminal => p(false, P::Sixel, Depth::TrueColor),
            TerminalId::Gnome => p(false, P::HalfBlocks, Depth::TrueColor),
            TerminalId::Konsole => p(false, P::Sixel, Depth::TrueColor),
            TerminalId::Xterm => p(false, P::Sixel, Depth::C256),
            TerminalId::LinuxConsole => Profile {
                glyphs: Glyphs::Plain,
                ..p(false, P::HalfBlocks, Depth::C16)
            },
            TerminalId::Other => return None,
        })
    }
}

/// The environment variables detection reads, captured once. Every value
/// is cut to [`MAX_VALUE_CHARS`]; a non-UTF-8 value is read lossily.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// `TERM`.
    pub term: Option<String>,
    /// `TERM_PROGRAM`.
    pub term_program: Option<String>,
    /// `LC_TERMINAL` (iTerm2).
    pub lc_terminal: Option<String>,
    /// `KITTY_WINDOW_ID`.
    pub kitty_window_id: Option<String>,
    /// `WT_SESSION` (Windows Terminal; also forwarded into WSL).
    pub wt_session: Option<String>,
    /// `VTE_VERSION` (GNOME Terminal and other VTE terminals).
    pub vte_version: Option<String>,
    /// `KONSOLE_VERSION`.
    pub konsole_version: Option<String>,
    /// `XTERM_VERSION`.
    pub xterm_version: Option<String>,
    /// `TMUX` (the server socket while inside tmux).
    pub tmux: Option<String>,
    /// `ZELLIJ`.
    pub zellij: Option<String>,
    /// `STY` (GNU screen's session name).
    pub sty: Option<String>,
    /// `WEZTERM_PANE` (WezTerm; only confirms its pictures, QA-1702).
    pub wezterm_pane: Option<String>,
    /// `HEXE_KEYS` (HEXE's Konsole profile sets it to `csi-u`).
    pub hexe_keys: Option<String>,
}

impl Snapshot {
    /// Reads the process environment (plain variable reads; no I/O).
    pub fn from_env() -> Self {
        Self::from_lookup(|name| std::env::var_os(name))
    }

    /// Builds a snapshot from `lookup` (tests inject a map).
    pub fn from_lookup(mut lookup: impl FnMut(&str) -> Option<std::ffi::OsString>) -> Self {
        let mut get = |name: &str| lookup(name).map(|v| clip(&v.to_string_lossy()));
        Self {
            term: get("TERM"),
            term_program: get("TERM_PROGRAM"),
            lc_terminal: get("LC_TERMINAL"),
            kitty_window_id: get("KITTY_WINDOW_ID"),
            wt_session: get("WT_SESSION"),
            vte_version: get("VTE_VERSION"),
            konsole_version: get("KONSOLE_VERSION"),
            xterm_version: get("XTERM_VERSION"),
            tmux: get("TMUX"),
            zellij: get("ZELLIJ"),
            sty: get("STY"),
            wezterm_pane: get("WEZTERM_PANE"),
            hexe_keys: get(crate::launch::konsole::KEYS_ENV),
        }
    }
}

/// `s` cut to [`MAX_VALUE_CHARS`] characters.
fn clip(s: &str) -> String {
    s.chars().take(MAX_VALUE_CHARS).collect()
}

/// What the A6 probe answered (already collected; detection asks nothing).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProbeFacts {
    /// The kitty keyboard query: `None` until it answered or timed out.
    pub keyboard: Option<bool>,
}

/// How sure detection is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Confidence {
    /// Nothing matched: [`TerminalId::Other`].
    None,
    /// Signals contradict each other (one of them was inherited).
    Low,
    /// A terminal's own variable, which a child terminal can inherit, or a
    /// `TERM` seen through a multiplexer.
    Medium,
    /// The terminal's own `TERM` or `TERM_PROGRAM`, outside a multiplexer.
    High,
}

/// What detection found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detection {
    /// The terminal.
    pub terminal: TerminalId,
    /// The multiplexer hexe runs under, if any.
    pub multiplexer: Option<Multiplexer>,
    /// How sure.
    pub confidence: Confidence,
    /// The evidence, as `NAME=value` (raw; drawn through an escaper).
    pub evidence: Vec<String>,
}

impl Detection {
    /// The evidence joined, plus the keyboard answer (raw: draw it through
    /// an escaper).
    pub fn evidence_text(&self, probe: ProbeFacts) -> String {
        let mut parts = self.evidence.clone();
        if probe.keyboard == Some(true) {
            parts.push("keyboard protocol on".to_owned());
        }
        parts.join(", ")
    }

    /// True if the evidence is the terminal's own variable
    /// (`KITTY_WINDOW_ID`, `WT_SESSION`, `TERM_PROGRAM`, …); a `TERM`-only
    /// match is a guess (a remote login or another terminal can set the
    /// same `TERM`).
    pub fn definite(&self) -> bool {
        self.terminal != TerminalId::Other
            && self
                .evidence
                .first()
                .is_some_and(|e| !e.starts_with("TERM="))
    }

    /// The row's mark, without parentheses (§6.3): `detected · <evidence>`
    /// for definite evidence, `guess · TERM=…` for a `TERM`-only match,
    /// `best guess` (with its evidence, if any) for Other. Raw: draw it
    /// through an escaper.
    pub fn mark(&self, probe: ProbeFacts) -> String {
        let evidence = self.evidence_text(probe);
        let word = if self.terminal == TerminalId::Other {
            "best guess"
        } else if self.definite() {
            "detected"
        } else {
            "guess"
        };
        if evidence.is_empty() {
            word.to_owned()
        } else {
            format!("{word} · {evidence}")
        }
    }
}

/// Which terminal and multiplexer `env` points at. Pure: reads nothing but
/// its arguments, never panics, whatever the values hold.
///
/// Order: a terminal-specific `TERM` (set by the terminal hexe runs in),
/// then `TERM_PROGRAM` (set by the terminal itself; an unlisted one such as
/// `vscode` means Other), then the terminals' own variables, which a
/// terminal started from another inherits (so more than one lowers the
/// confidence), then `TERM=linux`.
pub fn detect(env: &Snapshot) -> Detection {
    let set = |v: &Option<String>| v.as_deref().is_some_and(|s| !s.is_empty());
    let term = env.term.as_deref().unwrap_or("");
    let program = env.term_program.as_deref().unwrap_or("");
    let ev = |name: &str, value: &str| format!("{name}={value}");

    // The multiplexer: its own variable, or its TERM / TERM_PROGRAM.
    let tmux = set(&env.tmux) || term.starts_with("tmux") || program == "tmux";
    let multiplexer = if set(&env.zellij) {
        Some(Multiplexer::Zellij)
    } else if tmux {
        Some(Multiplexer::Tmux)
    } else if set(&env.sty) || term.starts_with("screen") {
        Some(Multiplexer::Screen)
    } else {
        None
    };
    let inside = multiplexer.is_some();
    let top = if inside {
        Confidence::Medium
    } else {
        Confidence::High
    };

    // 1. TERM naming the terminal.
    let by_term = match term {
        "xterm-kitty" => Some(TerminalId::Kitty),
        "xterm-ghostty" => Some(TerminalId::Ghostty),
        "alacritty" | "alacritty-direct" => Some(TerminalId::Alacritty),
        t if t == "foot" || t.starts_with("foot-") => Some(TerminalId::Foot),
        "wezterm" => Some(TerminalId::WezTerm),
        _ => None,
    };
    if let Some(terminal) = by_term {
        return Detection {
            terminal,
            multiplexer,
            confidence: top,
            evidence: vec![ev("TERM", term)],
        };
    }

    // 2. TERM_PROGRAM, set by the terminal itself (tmux sets its own).
    let by_program = match program {
        "WezTerm" => Some(TerminalId::WezTerm),
        "ghostty" => Some(TerminalId::Ghostty),
        "iTerm.app" => Some(TerminalId::Iterm2),
        "Apple_Terminal" => Some(TerminalId::TerminalApp),
        "Alacritty" => Some(TerminalId::Alacritty),
        "" | "tmux" | "screen" | "zellij" => None,
        _ => Some(TerminalId::Other),
    };
    if let Some(terminal) = by_program {
        let confidence = if terminal == TerminalId::Other {
            Confidence::None
        } else {
            top
        };
        return Detection {
            terminal,
            multiplexer,
            confidence,
            evidence: vec![ev("TERM_PROGRAM", program)],
        };
    }

    // 3. The terminals' own variables (inheritable).
    let mut own: Vec<(TerminalId, String)> = Vec::new();
    if set(&env.kitty_window_id) {
        own.push((TerminalId::Kitty, "KITTY_WINDOW_ID".to_owned()));
    }
    if env.lc_terminal.as_deref().is_some_and(|t| t == "iTerm2") {
        own.push((TerminalId::Iterm2, ev("LC_TERMINAL", "iTerm2")));
    }
    if set(&env.wt_session) {
        own.push((TerminalId::WindowsTerminal, "WT_SESSION".to_owned()));
    }
    if set(&env.konsole_version) {
        own.push((
            TerminalId::Konsole,
            ev(
                "KONSOLE_VERSION",
                env.konsole_version.as_deref().unwrap_or(""),
            ),
        ));
    }
    if set(&env.vte_version) {
        own.push((
            TerminalId::Gnome,
            ev("VTE_VERSION", env.vte_version.as_deref().unwrap_or("")),
        ));
    }
    if set(&env.xterm_version) {
        own.push((TerminalId::Xterm, "XTERM_VERSION".to_owned()));
    }
    if let Some((terminal, evidence)) = own.first().cloned() {
        let confidence = if own.len() > 1 {
            Confidence::Low
        } else {
            Confidence::Medium
        };
        return Detection {
            terminal,
            multiplexer,
            confidence,
            evidence: vec![evidence],
        };
    }

    // 4. The Linux console.
    if term == "linux" && !inside {
        return Detection {
            terminal: TerminalId::LinuxConsole,
            multiplexer,
            confidence: Confidence::High,
            evidence: vec![ev("TERM", term)],
        };
    }
    Detection {
        terminal: TerminalId::Other,
        multiplexer,
        confidence: Confidence::None,
        evidence: Vec::new(),
    }
}

/// `[ui] terminal`: follow detection, or a terminal the user chose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TerminalSetting {
    /// Follow detection.
    #[default]
    Auto,
    /// The user's choice.
    Fixed(TerminalId),
}

/// The accepted `[ui] terminal` spellings, for messages.
pub const TERMINAL_VALUES: &str = "auto, kitty, wezterm, ghostty, alacritty, foot, iterm2, \
     terminal-app, windows-terminal, gnome, konsole, xterm, linux-console or other";

impl TerminalSetting {
    /// Parses `auto` or a terminal id; `None` for anything else.
    pub fn parse(s: &str) -> Option<Self> {
        if s == "auto" {
            return Some(Self::Auto);
        }
        TerminalId::parse(s).map(Self::Fixed)
    }

    /// The `config.toml` spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Fixed(t) => t.id(),
        }
    }
}

/// `[ui] multiplexer`: follow detection, none, or one the user named.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MultiplexerSetting {
    /// Follow detection.
    #[default]
    Auto,
    /// Not inside one (whatever the environment says).
    None,
    /// The user's choice.
    Fixed(Multiplexer),
}

/// The accepted `[ui] multiplexer` spellings, for messages.
pub const MULTIPLEXER_VALUES: &str = "auto, none, tmux, zellij or screen";

impl MultiplexerSetting {
    /// Parses `auto`, `none` or a multiplexer id; `None` for anything else.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "auto" => Some(Self::Auto),
            "none" => Some(Self::None),
            other => Multiplexer::parse(other).map(Self::Fixed),
        }
    }

    /// The `config.toml` spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::None => "none",
            Self::Fixed(m) => m.id(),
        }
    }

    /// The spelling for an explicit `Option<Multiplexer>`.
    pub fn explicit(m: Option<Multiplexer>) -> Self {
        m.map_or(Self::None, Self::Fixed)
    }
}

/// The profile hints the theme reads (`[ui] color`/`glyphs` when `auto`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ThemeHints {
    /// The user chose the terminal: its depth replaces environment
    /// detection (`NO_COLOR` and an explicit `[ui] color` still win).
    pub depth: Option<Depth>,
    /// Detection found the terminal (no multiplexer): its depth is used
    /// only where the environment says nothing (no `COLORTERM`, no
    /// `256color` in `TERM`).
    pub depth_if_unknown: Option<Depth>,
    /// The user chose the terminal: its glyph set (a non-UTF-8 locale still
    /// draws plain).
    pub glyphs: Option<Glyphs>,
}

/// The terminal facts and settings the app keeps (one per app).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TerminalState {
    /// The environment, read once at startup.
    pub env: Snapshot,
    /// `[ui] terminal`.
    pub terminal: TerminalSetting,
    /// `[ui] multiplexer`.
    pub multiplexer: MultiplexerSetting,
    /// What the input layer can rely on (the probe's answer, `hexe launch`).
    pub caps: InputCaps,
}

/// What the keymap and input layer can rely on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InputCaps {
    /// The kitty keyboard flags are pushed (`terminal::KEYBOARD_FLAGS`):
    /// releases, repeats and modifier keys alone are reported.
    pub enhanced: bool,
    /// Started by `hexe launch` (`HEXE_LAUNCHED=1`): the terminal's own
    /// shortcuts are cleared, so its chords reach hexe.
    pub launched: bool,
}

impl InputCaps {
    /// Caps from the probe's answer and the value of `HEXE_LAUNCHED`.
    pub fn new(enhanced: bool, launched_env: Option<&std::ffi::OsStr>) -> Self {
        Self {
            enhanced,
            launched: crate::launch::launched_from(launched_env),
        }
    }
}

impl TerminalState {
    /// What detection says (env only; recomputed on demand, it is cheap).
    pub fn detection(&self) -> Detection {
        detect(&self.env)
    }

    /// The terminal in effect: the user's choice, else detection.
    pub fn effective(&self) -> TerminalId {
        match self.terminal {
            TerminalSetting::Fixed(t) => t,
            TerminalSetting::Auto => self.detection().terminal,
        }
    }

    /// The multiplexer in effect: the user's choice, else detection.
    pub fn effective_multiplexer(&self) -> Option<Multiplexer> {
        match self.multiplexer {
            MultiplexerSetting::Auto => self.detection().multiplexer,
            MultiplexerSetting::None => None,
            MultiplexerSetting::Fixed(m) => Some(m),
        }
    }

    /// HEXE's Konsole profile is in use: its key table sends the chords a
    /// legacy terminal cannot tell apart, though the terminal answered no
    /// kitty keyboard query. The variable is inherited, so another terminal
    /// opened from that window (or a multiplexer in it) does not count.
    pub fn csi_u_keys(&self) -> bool {
        let d = self.detection();
        self.env.hexe_keys.as_deref() == Some(crate::launch::konsole::KEYS_CSI_U)
            && d.terminal == TerminalId::Konsole
            && d.confidence == Confidence::Medium
            && self.effective_multiplexer().is_none()
    }

    /// Konsole runs hexe with its own shortcuts in force (not opened by
    /// `hexe launch`), so it takes [`konsole_grabs`]' chords first.
    pub fn konsole_shortcuts(&self) -> bool {
        self.effective() == TerminalId::Konsole && !self.caps.launched
    }

    /// The profile in effect (`None`: Other).
    pub fn profile(&self) -> Option<Profile> {
        self.effective().profile()
    }

    /// True if the user chose the terminal (`[ui] terminal = "<id>"`).
    pub fn chosen(&self) -> bool {
        matches!(self.terminal, TerminalSetting::Fixed(_))
    }

    /// The theme's hints (see [`ThemeHints`]).
    pub fn theme_hints(&self) -> ThemeHints {
        let profile = self.profile();
        if self.chosen() {
            return ThemeHints {
                depth: profile.map(|p| p.depth),
                depth_if_unknown: None,
                glyphs: profile.map(|p| p.glyphs),
            };
        }
        ThemeHints {
            depth: None,
            depth_if_unknown: profile
                .filter(|_| self.effective_multiplexer().is_none())
                .map(|p| p.depth),
            glyphs: None,
        }
    }

    /// The iTerm2-picture decision for `[render] protocol = auto` when the
    /// user chose the terminal (`None`: follow the environment list as
    /// before). Kitty and Sixel stay probe-confirmed either way.
    pub fn iterm2_pictures(&self) -> Option<bool> {
        self.chosen().then(|| {
            self.profile()
                .is_some_and(|p| p.pictures == Pictures::Iterm2)
        })
    }

    /// The Option-as-Meta note applies (Terminal.app, iTerm2).
    pub fn option_meta_note(&self) -> bool {
        self.profile().is_some_and(|p| p.option_meta_note)
    }

    /// The profile expects the kitty keyboard protocol but the probe said
    /// no: the fallback chords stay first and the note says so.
    pub fn keyboard_disagrees(&self, probe: ProbeFacts) -> bool {
        probe.keyboard == Some(false) && self.profile().is_some_and(|p| p.kitty_keyboard)
    }
}

#[cfg(test)]
mod tests;
