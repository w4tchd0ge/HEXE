//! The schema behind the Settings tool (J5, `docs/ux/settings.md` §9): one
//! table naming every editable `config.toml` key with its section, label,
//! widget kind, unit, range and step, choices (each with a one-line doc),
//! when it applies, the safety guard and a one-line doc.
//!
//! Defaults are **not** copied here: they come from the embedded
//! `config.default.toml` ([`defaults`]). Validation is not copied either:
//! the Settings tool dry-runs the real loader ([`super::from_sources`]) on
//! the candidate file, so the messages are the loader's own.

use std::sync::OnceLock;

/// One entry of the Sections list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SectionId {
    /// Every error and warning of the last load (shown only when any).
    Problems,
    /// `[proxy]`
    Proxy,
    /// `[upstream_proxy]`: the proxy HEXE itself uses.
    UpstreamProxy,
    /// `[scope]` (SCOPE-MAN)
    Scope,
    /// `[browser]` (Q10)
    Browser,
    /// `[ui]`
    Display,
    /// `[mouse]`
    Mouse,
    /// `[clipboard]`
    Clipboard,
    /// `[editor]`: the message editor.
    Editor,
    /// `[editors]` (read-only in J5).
    Editors,
    /// `[render]` and its sub-tables.
    Render,
    /// `[oracle]`
    Oracle,
    /// `[apprentice]`
    Apprentice,
    /// `[scanner]`
    Scanner,
    /// `[jobs]`
    Jobs,
    /// `[findings]`
    Findings,
    /// `[target]` (L7)
    Target,
    /// `[wordlists]` (read-only in J5).
    Wordlists,
    /// `[startup]`
    Startup,
    /// `[tutorial]` (Q8): the mode, the tips, the tutorial's buttons.
    Tutorial,
    /// `[logging]`
    Logging,
    /// `[tools.<id>]` (read-only).
    Tools,
    /// `[[actions]]` (read-only).
    Actions,
    /// The open project's settings (read-only).
    Project,
    /// `keymap.toml` (read-only until J2).
    Keymap,
    /// The config directory and its three files.
    Files,
}

impl SectionId {
    /// Every section in list order (Problems first; shown only when any).
    pub const ALL: [SectionId; 26] = [
        SectionId::Problems,
        SectionId::Proxy,
        SectionId::UpstreamProxy,
        SectionId::Scope,
        SectionId::Browser,
        SectionId::Display,
        SectionId::Mouse,
        SectionId::Clipboard,
        SectionId::Editor,
        SectionId::Editors,
        SectionId::Render,
        SectionId::Oracle,
        SectionId::Apprentice,
        SectionId::Scanner,
        SectionId::Jobs,
        SectionId::Findings,
        SectionId::Target,
        SectionId::Wordlists,
        SectionId::Startup,
        SectionId::Tutorial,
        SectionId::Logging,
        SectionId::Tools,
        SectionId::Actions,
        SectionId::Project,
        SectionId::Keymap,
        SectionId::Files,
    ];

    /// Name in the Sections list.
    pub fn title(self) -> &'static str {
        match self {
            SectionId::Problems => "Problems",
            SectionId::Proxy => "Proxy",
            SectionId::UpstreamProxy => "Upstream proxy",
            SectionId::Scope => "Scope",
            SectionId::Browser => "Browser",
            SectionId::Display => "Display",
            SectionId::Mouse => "Mouse",
            SectionId::Clipboard => "Clipboard",
            SectionId::Editor => "Message editor",
            SectionId::Editors => "Editors",
            SectionId::Render => "Render",
            SectionId::Oracle => "Oracle",
            SectionId::Apprentice => "Apprentice",
            SectionId::Scanner => "Scanner",
            SectionId::Jobs => "Jobs",
            SectionId::Findings => "Findings",
            SectionId::Target => "Target",
            SectionId::Wordlists => "Wordlists",
            SectionId::Startup => "Startup",
            SectionId::Tutorial => "Tutorial",
            SectionId::Logging => "Logging",
            SectionId::Tools => "Tools",
            SectionId::Actions => "Actions",
            SectionId::Project => "Project",
            SectionId::Keymap => "Keymap",
            SectionId::Files => "Files",
        }
    }

    /// The `config.toml` table it shows (`[mouse]`), if it is one.
    pub fn table(self) -> Option<&'static str> {
        Some(match self {
            SectionId::Proxy => "[proxy]",
            SectionId::UpstreamProxy => "[upstream_proxy]",
            SectionId::Scope => "[scope]",
            SectionId::Browser => "[browser]",
            SectionId::Display => "[ui]",
            SectionId::Mouse => "[mouse]",
            SectionId::Clipboard => "[clipboard]",
            SectionId::Editor => "[editor]",
            SectionId::Editors => "[editors]",
            SectionId::Render => "[render]",
            SectionId::Oracle => "[oracle]",
            SectionId::Apprentice => "[apprentice]",
            SectionId::Scanner => "[scanner]",
            SectionId::Jobs => "[jobs]",
            SectionId::Findings => "[findings]",
            SectionId::Target => "[target]",
            SectionId::Wordlists => "[wordlists]",
            SectionId::Startup => "[startup]",
            SectionId::Tutorial => "[tutorial]",
            SectionId::Logging => "[logging]",
            SectionId::Tools => "[tools.*]",
            SectionId::Actions => "[[actions]]",
            _ => return None,
        })
    }

    /// The top-level `config.toml` key of the section, if it has one.
    pub fn root_key(self) -> Option<&'static str> {
        Some(match self {
            SectionId::Proxy => "proxy",
            SectionId::UpstreamProxy => "upstream_proxy",
            SectionId::Scope => "scope",
            SectionId::Browser => "browser",
            SectionId::Display => "ui",
            SectionId::Mouse => "mouse",
            SectionId::Clipboard => "clipboard",
            SectionId::Editor => "editor",
            SectionId::Editors => "editors",
            SectionId::Render => "render",
            SectionId::Oracle => "oracle",
            SectionId::Apprentice => "apprentice",
            SectionId::Scanner => "scanner",
            SectionId::Jobs => "jobs",
            SectionId::Findings => "findings",
            SectionId::Target => "target",
            SectionId::Wordlists => "wordlists",
            SectionId::Startup => "startup",
            SectionId::Tutorial => "tutorial",
            SectionId::Logging => "logging",
            SectionId::Tools => "tools",
            SectionId::Actions => "actions",
            _ => return None,
        })
    }

    /// True for sections whose keys Settings edits (J5); the rest are
    /// listed after the `read-only` separator.
    pub fn editable(self) -> bool {
        !matches!(
            self,
            SectionId::Problems
                | SectionId::Editors
                | SectionId::Wordlists
                | SectionId::Tools
                | SectionId::Actions
                | SectionId::Project
                | SectionId::Keymap
                | SectionId::Files
        )
    }

    /// True if every key of the section applies only at startup.
    pub fn restart(self) -> bool {
        let mut keys = settings_in(self).peekable();
        keys.peek().is_some() && keys.all(|s| s.applies == Applies::Restart)
    }
}

/// When a change takes effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applies {
    /// On the reload that follows the write.
    Now,
    /// At the next start of hexe.
    Restart,
}

/// A value that weakens a security property and asks first (§5.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Guard {
    /// `[proxy] listen` on an address that is not loopback.
    NonLoopback,
    /// `[proxy] upstream_tls_verify = false`.
    StopVerifying,
    /// `[upstream_proxy] allow_unchecked_names = true`.
    UncheckedNames,
    /// `[oracle] accept_invalid_certs = true`.
    SkipCertChecks,
    /// `[oracle] server_url` with plain http to another machine.
    PlainHttp,
    /// `[render] allow_tmux_passthrough = true`.
    TmuxPassthrough,
    /// `[apprentice] allow_remote` / `allow_remote_plaintext = true`: the
    /// built-in model may live on (or be reached unencrypted from) another
    /// machine (AP6).
    RemoteModel,
    /// `[apprentice] observe_remote = true`: the observer uploads traffic
    /// digests and memory to a remote model in the background (AP6 §15).
    RemoteObserve,
}

/// One choice of an enum setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice {
    /// The value written.
    pub value: &'static str,
    /// What it means, one line.
    pub doc: &'static str,
    /// Why it cannot be chosen in this build, if it cannot.
    pub unavailable: Option<&'static str>,
}

const fn choice(value: &'static str, doc: &'static str) -> Choice {
    Choice {
        value,
        doc,
        unavailable: None,
    }
}

/// The widget a setting is edited with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    /// `[x] on` / `[ ] off`.
    Bool,
    /// One of a fixed list (chips, or a cycler when they do not fit).
    Enum(&'static [Choice]),
    /// An integer with a range and a step.
    Int {
        /// Smallest value.
        min: i64,
        /// Largest value.
        max: i64,
        /// One `→` step.
        step: i64,
        /// Unit after the value (`ms`), or empty.
        unit: &'static str,
        /// A value with a special meaning and its name (`0 · never`).
        special: Option<(i64, &'static str)>,
    },
    /// A float with a range and a step.
    Float {
        /// Smallest value.
        min: f64,
        /// Largest value.
        max: f64,
        /// One `→` step.
        step: f64,
    },
    /// Free text; `hint` names the format (`ip:port`) or is empty.
    Str {
        /// Format hint shown at the right edge.
        hint: &'static str,
    },
    /// A file system path; the status is a `stat` off the UI thread.
    Path {
        /// It names a directory (else a file).
        dir: bool,
    },
    /// A secret (masked; revealed for 30 s on request).
    Secret,
    /// `auto` or a number of pixels (`[render.chromium] viewport`).
    AutoOrInt {
        /// Smallest number.
        min: i64,
        /// Largest number.
        max: i64,
    },
}

/// The hint of a [`Kind::Str`] row whose value is a list of strings
/// (`["a", "b"]`), shown and edited as comma-separated text (SC2:
/// `[scanner] trusted_origins`).
pub const LIST_HINT: &str = "comma-separated";

/// The hint of an upstream proxy row.
pub const PROXY_HINT: &str = "http:// or socks5://";

/// One editable key of `config.toml`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Setting {
    /// The section it is listed in.
    pub section: SectionId,
    /// The table holding it (`["render", "pdf"]`).
    pub path: &'static [&'static str],
    /// The key.
    pub key: &'static str,
    /// Row label.
    pub label: &'static str,
    /// Widget.
    pub kind: Kind,
    /// When a change applies.
    pub applies: Applies,
    /// Values that ask first.
    pub guard: Option<Guard>,
    /// One-line doc (≤ 56 cells).
    pub doc: &'static str,
    /// The key may be absent with a meaning of its own (`unset · …`).
    pub unset: Option<&'static str>,
    /// A sub-table heading drawn above this row (`Renderers`).
    pub heading: Option<&'static str>,
}

impl Setting {
    /// True for a list of strings ([`LIST_HINT`]).
    pub fn is_list(&self) -> bool {
        matches!(self.kind, Kind::Str { hint } if hint == LIST_HINT)
    }

    /// `mouse.scroll_lines`.
    pub fn dotted(&self) -> String {
        let mut s = self.path.join(".");
        s.push('.');
        s.push_str(self.key);
        s
    }

    /// `[mouse] scroll_lines` (the footer's key path).
    pub fn display_path(&self) -> String {
        format!("[{}] {}", self.path.join("."), self.key)
    }

    /// True if `path`/`key` names this setting.
    pub fn is(&self, path: &[&str], key: &str) -> bool {
        self.key == key && self.path == path
    }
}

const fn setting(
    section: SectionId,
    path: &'static [&'static str],
    key: &'static str,
    label: &'static str,
    kind: Kind,
    applies: Applies,
    doc: &'static str,
) -> Setting {
    Setting {
        section,
        path,
        key,
        label,
        kind,
        applies,
        guard: None,
        doc,
        unset: None,
        heading: None,
    }
}

const fn guarded(mut s: Setting, guard: Guard) -> Setting {
    s.guard = Some(guard);
    s
}

const fn unset(mut s: Setting, text: &'static str) -> Setting {
    s.unset = Some(text);
    s
}

const fn heading(mut s: Setting, text: &'static str) -> Setting {
    s.heading = Some(text);
    s
}

const fn int(min: i64, max: i64, step: i64, unit: &'static str) -> Kind {
    Kind::Int {
        min,
        max,
        step,
        unit,
        special: None,
    }
}

const fn int_special(
    min: i64,
    max: i64,
    step: i64,
    unit: &'static str,
    special: (i64, &'static str),
) -> Kind {
    Kind::Int {
        min,
        max,
        step,
        unit,
        special: Some(special),
    }
}

use Applies::{Now, Restart};
use SectionId as S;

const KEY_LABELS: &[Choice] = &[
    choice("physical", "Shifted punctuation as the key: Ctrl+Shift+."),
    choice("produced", "The character the chord produces: Ctrl+>"),
];
// WP-01: `[ui] theme` also accepts graphite, graphite-light, nightshade,
// high-contrast and high-contrast-light (`theme::PaletteId`). Listing them
// here turns the inline choice into a cycler, which changes the Settings
// and tutorial tests owned by WP-19 / WP-17; they add the rows (Q-17).
const THEMES: &[Choice] = &[
    choice("auto", "Dark or light, from the terminal background"),
    choice("dark", "The built-in dark palette"),
    choice("light", "The built-in light palette"),
    choice("ansi", "The terminal's own 16 colours"),
];
const TUTORIAL_MODES: &[Choice] = &[
    choice("full", "The tutorial was offered; tips and tours on"),
    choice("tips", "Live tips and first-visit tours"),
    choice("off", "No tips, no tours; the tutorial on request"),
];

const GLYPHS: &[Choice] = &[
    choice("auto", "Plain on TERM=linux or a non-UTF-8 locale"),
    choice("unicode", "Block and box glyphs (bars, minimap)"),
    choice("plain", "ASCII fallbacks; no minimap"),
];
const TRAFFIC_LAYOUTS: &[Choice] = &[
    choice("auto", "Side by side from 100 columns, else a peek"),
    choice("side", "List and exchange side by side at any width"),
    choice("bottom", "List on top, request │ response under it"),
];
const RECAST_LAYOUTS: &[Choice] = &[
    choice("auto", "By size: side by side, stacked or one"),
    choice("side", "Request │ response at any width"),
    choice("stacked", "Request above response at any width"),
    choice("single", "One at a time, switch in the header"),
];
const EDITOR_MODES: &[Choice] = &[
    choice("hexe", "HEXE's keys: typing types, chords act"),
    choice("vim", "Modal: Normal, Insert and Visual"),
];
const TERMINALS: &[Choice] = &[
    choice("auto", "Detected from TERM, TERM_PROGRAM, …"),
    choice("kitty", "kitty"),
    choice("wezterm", "WezTerm"),
    choice("ghostty", "Ghostty"),
    choice("alacritty", "Alacritty"),
    choice("foot", "foot"),
    choice("iterm2", "iTerm2"),
    choice("terminal-app", "Terminal.app"),
    choice("windows-terminal", "Windows Terminal"),
    choice("gnome", "GNOME Terminal / VTE"),
    choice("konsole", "Konsole"),
    choice("xterm", "xterm"),
    choice("linux-console", "Linux console"),
    choice("other", "No profile: auto follows the environment"),
];
const MULTIPLEXERS: &[Choice] = &[
    choice("auto", "Detected: TMUX, ZELLIJ, STY, TERM"),
    choice("none", "Not inside a multiplexer"),
    choice("tmux", "tmux: may hide some keys and pictures"),
    choice("zellij", "zellij: takes some Ctrl keys"),
    choice("screen", "screen: may hide some keys and pictures"),
];
const COLORS: &[Choice] = &[
    choice("auto", "From NO_COLOR, COLORTERM and TERM"),
    choice("truecolor", "24-bit colour"),
    choice("256", "The 256-colour palette"),
    choice("16", "The 16 ANSI colours"),
    choice("none", "No colours: bold, underline and reverse"),
];
const NATIVE: Option<&str> = if cfg!(feature = "native-clipboard") {
    None
} else {
    Some("not in this build")
};
const CLIPBOARDS: &[Choice] = &[
    choice("auto", "OSC 52, plus native on a local desktop"),
    choice("osc52", "OSC 52 only: the terminal sets it"),
    Choice {
        value: "native",
        doc: "The native clipboard only",
        unavailable: NATIVE,
    },
    choice("internal", "hexe's own clipboard: nothing leaves"),
];
const URL_TEMPLATES: &[Choice] = &[
    choice("session", "Carry a same-origin request's session"),
    choice("plain", "Always a bare GET"),
];
const LEVELS: &[Choice] = &[
    choice("error", "Errors only"),
    choice("warn", "Warnings and errors"),
    choice("info", "The default"),
    choice("debug", "Verbose, hexe's modules only"),
    choice("trace", "Very verbose, hexe's modules only"),
];
const STARTUP_MODES: &[Choice] = &[
    choice("prompt", "Ask: recent, a path, new or temporary"),
    choice("temporary", "A temporary project (like --temp)"),
    choice("last", "The project opened last"),
];
const BACKENDS: &[Choice] = &[
    choice("none", "Oracle off: no server sees anything"),
    choice("interactsh", "An interactsh server at the server URL"),
    choice("hexe-oracle", "Your own hexe-oracle at the server URL"),
];
const BROWSER_PROFILES: &[Choice] = &[
    choice("project", "Kept in the project: logins survive"),
    choice("throwaway", "Fresh per launch, removed on close"),
];
const APPRENTICE_CONFIRM: &[Choice] = &[
    choice("mutations", "Only state-changing sends confirm"),
    choice("all", "Every agent send confirms (safe methods too)"),
    choice("none", "No send confirms (cage still gates scope)"),
];
const APPRENTICE_MEMORY: &[Choice] = &[
    choice("on", "Main thread writes; you review afterwards"),
    choice("review", "Every write waits for your Accept"),
    choice("off", "No memory tools; MEMORY.md is not sent"),
];
const RATATUI_IMAGE: Option<&str> = if crate::render_view::image::RATATUI_IMAGE_COMPILED {
    None
} else {
    Some("not in this build")
};
const IMAGE_BACKENDS: &[Choice] = &[
    choice("builtin", "hexe's own kitty, iTerm2, Sixel encoders"),
    Choice {
        value: "ratatui-image",
        doc: "The ratatui-image crate",
        unavailable: RATATUI_IMAGE,
    },
];
const PROTOCOLS: &[Choice] = &[
    choice("auto", "Detected at startup"),
    choice("kitty", "The kitty graphics protocol"),
    choice("iterm2", "iTerm2 inline images"),
    choice("sixel", "Sixel"),
    choice("halfblocks", "Unicode half blocks; work everywhere"),
];
const HTML: &[Choice] = &[
    choice("auto", "The best renderer available here"),
    choice("off", "Do not render HTML"),
    choice("html.chromium", "A headless Chromium screenshot"),
    choice("html.text", "The page as text"),
    choice("html.source", "The highlighted source"),
    choice("body", "The decoded body as text or hex"),
];
const PDF: &[Choice] = &[
    choice("auto", "The best renderer available here"),
    choice("off", "Do not render PDF"),
    choice("pdf.hayro", "hayro, in pure Rust"),
    choice("pdf.pdfium", "PDFium"),
    choice("pdf.mupdf", "MuPDF"),
    choice("pdf.text", "The PDF's text"),
    choice("body", "The decoded body as text or hex"),
];
const IMAGES: &[Choice] = &[
    choice("auto", "The best renderer available here"),
    choice("off", "Do not render images"),
    choice("image", "The picture"),
    choice("body", "The decoded body as text or hex"),
];
const SVGS: &[Choice] = &[
    choice("auto", "The best renderer available here"),
    choice("off", "Do not render SVG"),
    choice("svg", "The picture, without text"),
    choice("svg.source", "The highlighted source"),
    choice("body", "The decoded body as text or hex"),
];
const HTML_IMAGES: &[Choice] = &[
    choice("none", "No images in rendered HTML"),
    choice("history-only", "From this project's history; no fetch"),
];

/// Every editable setting, in display order within each section.
pub const SETTINGS: &[Setting] = &[
    // [proxy]
    guarded(
        setting(
            S::Proxy,
            &["proxy"],
            "listen",
            "Listen address",
            Kind::Str { hint: "ip:port" },
            Restart,
            "Address the intercepting proxy listens on",
        ),
        Guard::NonLoopback,
    ),
    setting(
        S::Proxy,
        &["proxy"],
        "intercept_on_start",
        "Intercept on start",
        Kind::Bool,
        Restart,
        "Start with interception turned on",
    ),
    guarded(
        setting(
            S::Proxy,
            &["proxy"],
            "upstream_tls_verify",
            "Verify upstream TLS",
            Kind::Bool,
            Restart,
            "Verify the certificates of the servers you test",
        ),
        Guard::StopVerifying,
    ),
    // User request 2026-12-15: the intercept counterpart of Recast's
    // per-tab `Auto length`.
    setting(
        S::Proxy,
        &["proxy"],
        "intercept_update_content_length",
        "Update length on forward",
        Kind::Bool,
        Now,
        "Fix an edited held message's Content-Length on forward",
    ),
    // B8: a list row; an empty one writes `[]` (hide nothing), since the
    // key has a default of its own.
    setting(
        S::Proxy,
        &["proxy"],
        "history_hide",
        "History hides",
        Kind::Str { hint: LIST_HINT },
        Now,
        "image, media, css, font, sourcemap, script; empty: none",
    ),
    // [upstream_proxy]
    unset(
        setting(
            S::UpstreamProxy,
            &["upstream_proxy"],
            "http",
            "HTTP targets",
            Kind::Str { hint: PROXY_HINT },
            Now,
            "The proxy for http targets; a rule below comes first",
        ),
        "direct",
    ),
    unset(
        setting(
            S::UpstreamProxy,
            &["upstream_proxy"],
            "https",
            "HTTPS targets",
            Kind::Str { hint: PROXY_HINT },
            Now,
            "The proxy for https targets; a rule below comes first",
        ),
        "direct",
    ),
    guarded(
        setting(
            S::UpstreamProxy,
            &["upstream_proxy"],
            "allow_unchecked_names",
            "Allow unchecked names",
            Kind::Bool,
            Now,
            "Browser, redirects, replay: the proxy resolves names",
        ),
        Guard::UncheckedNames,
    ),
    // Drawn and edited one row per rule (`tools::settings::upstream`).
    setting(
        S::UpstreamProxy,
        &["upstream_proxy"],
        "rules",
        "Upstream rules",
        Kind::Str { hint: LIST_HINT },
        Now,
        "Which hosts use which proxy; the first match wins",
    ),
    // [scope] (SCOPE-MAN)
    setting(
        S::Scope,
        &["scope"],
        "manual_enforcement",
        "Manual request scope enforcement",
        Kind::Bool,
        Now,
        "A Recast cast or quick scan out of scope asks first",
    ),
    // [browser]
    unset(
        setting(
            S::Browser,
            &["browser"],
            "binary",
            "Binary",
            Kind::Path { dir: false },
            Now,
            "Empty searches PATH · extra flags: config.toml only",
        ),
        "searches PATH",
    ),
    setting(
        S::Browser,
        &["browser"],
        "profile",
        "Profile",
        Kind::Enum(BROWSER_PROFILES),
        Now,
        "Keep the profile with the project, or fresh each launch",
    ),
    setting(
        S::Browser,
        &["browser"],
        "block_out_of_scope",
        "Refuse out of scope",
        Kind::Bool,
        Now,
        "Opt-in: refuse out of scope · excluded: always refused",
    ),
    // [ui]
    setting(
        S::Display,
        &["ui"],
        "key_labels",
        "Key labels",
        Kind::Enum(KEY_LABELS),
        Now,
        "How chords are labelled in the palette, help, menus",
    ),
    setting(
        S::Display,
        &["ui"],
        "theme",
        "Theme",
        Kind::Enum(THEMES),
        Now,
        "Colour theme",
    ),
    setting(
        S::Display,
        &["ui"],
        "color",
        "Colour depth",
        Kind::Enum(COLORS),
        Now,
        "How many colours hexe uses",
    ),
    setting(
        S::Display,
        &["ui"],
        "accent",
        "Accent",
        Kind::Str {
            hint: "name or #rrggbb",
        },
        Now,
        "default, ember, plum, berry, indigo, teal, moss, #hex",
    ),
    setting(
        S::Display,
        &["ui"],
        "glyphs",
        "Glyphs",
        Kind::Enum(GLYPHS),
        Now,
        "Lens shell bars and minimap, or plain ASCII",
    ),
    setting(
        S::Display,
        &["ui"],
        "terminal",
        "Terminal",
        Kind::Enum(TERMINALS),
        Now,
        "Which key shows first; auto colour, glyphs, pictures",
    ),
    setting(
        S::Display,
        &["ui"],
        "multiplexer",
        "Inside",
        Kind::Enum(MULTIPLEXERS),
        Now,
        "Keys a multiplexer takes are shown last",
    ),
    setting(
        S::Display,
        &["ui"],
        "brief_fold_headers",
        "Brief folds",
        Kind::Str {
            hint: "names, * prefix",
        },
        Now,
        "Headers the lens brief view folds into its +N line",
    ),
    setting(
        S::Display,
        &["ui"],
        "traffic_layout",
        "Traffic layout",
        Kind::Enum(TRAFFIC_LAYOUTS),
        Now,
        "Where Traffic shows the exchange beside its list",
    ),
    setting(
        S::Display,
        &["ui"],
        "recast_layout",
        "Recast layout",
        Kind::Enum(RECAST_LAYOUTS),
        Now,
        "How Recast's request and response share its area",
    ),
    setting(
        S::Display,
        &["ui"],
        "set_title",
        "Window title",
        Kind::Bool,
        Now,
        "Show the open project in the terminal's title",
    ),
    setting(
        S::Display,
        &["ui"],
        "eyecandy",
        "Eye candy",
        Kind::Bool,
        Now,
        "Short fades and sweeps on new rows, toasts, focus",
    ),
    setting(
        S::Display,
        &["ui"],
        "reduced_motion",
        "Reduced motion",
        Kind::Bool,
        Now,
        "Keeps eye candy off (so does NO_MOTION)",
    ),
    setting(
        S::Display,
        &["ui"],
        "dim_unfocused",
        "Dim unfocused panes",
        Kind::Bool,
        Now,
        "No effect in 16 colours or no colour",
    ),
    setting(
        S::Display,
        &["ui"],
        "menu_icons",
        "Menu icons",
        Kind::Bool,
        Now,
        "A small icon before common menu rows",
    ),
    setting(
        S::Display,
        &["ui"],
        "tree_watch",
        "Tree watch (local)",
        Kind::Bool,
        Now,
        "hexe ui reads the screen's tree over a local socket",
    ),
    // Not `unset`: it has a default of its own, so emptying it is `[]`
    // (none) and the footer's reset is the way back to the default.
    setting(
        S::Display,
        &["transmutations"],
        "favourites",
        "Recipe favourites",
        Kind::Str { hint: LIST_HINT },
        Now,
        "Operations listed first: ids, commas; empty: none",
    ),
    // [mouse]
    setting(
        S::Mouse,
        &["mouse"],
        "double_click_ms",
        "Double-click",
        int(50, 2000, 50, "ms"),
        Now,
        "Two clicks within this time are a double-click",
    ),
    setting(
        S::Mouse,
        &["mouse"],
        "scroll_lines",
        "Scroll lines",
        int(1, 100, 1, "lines"),
        Now,
        "Lines scrolled per mouse-wheel notch",
    ),
    setting(
        S::Mouse,
        &["mouse"],
        "hover",
        "Hover highlight",
        Kind::Bool,
        Now,
        "Highlight the control under the pointer",
    ),
    // [clipboard]
    setting(
        S::Clipboard,
        &["clipboard"],
        "backend",
        "Clipboard",
        Kind::Enum(CLIPBOARDS),
        Now,
        "Where Copy, Cut and Copy as curl put text",
    ),
    setting(
        S::Clipboard,
        &["clipboard"],
        "osc52_max_bytes",
        "OSC 52 limit",
        int(1024, 10_485_760, 1024, "B"),
        Now,
        "Largest OSC 52 sequence sent; bigger copies stay here",
    ),
    // [editor]
    setting(
        S::Editor,
        &["editor"],
        "mode",
        "Editor mode",
        Kind::Enum(EDITOR_MODES),
        Now,
        "Whose keys the editable messages read (all of them)",
    ),
    // [render]
    setting(
        S::Render,
        &["render"],
        "enabled",
        "Render view",
        Kind::Bool,
        Now,
        "Show the Raw | Render chips on responses",
    ),
    setting(
        S::Render,
        &["render"],
        "image_backend",
        "Image backend",
        Kind::Enum(IMAGE_BACKENDS),
        Now,
        "Who draws pictures (images, SVG)",
    ),
    setting(
        S::Render,
        &["render"],
        "protocol",
        "Protocol",
        Kind::Enum(PROTOCOLS),
        Now,
        "How pictures reach the terminal",
    ),
    guarded(
        setting(
            S::Render,
            &["render"],
            "allow_tmux_passthrough",
            "tmux passthrough",
            Kind::Bool,
            Now,
            "Let ratatui-image turn on tmux allow-passthrough",
        ),
        Guard::TmuxPassthrough,
    ),
    setting(
        S::Render,
        &["render"],
        "cache_mb",
        "Cache",
        int(1, 1024, 1, "MiB"),
        Now,
        "Memory for rendered results",
    ),
    heading(
        setting(
            S::Render,
            &["render", "renderer"],
            "html",
            "HTML",
            Kind::Enum(HTML),
            Now,
            "Renderer for HTML responses",
        ),
        "Renderers",
    ),
    setting(
        S::Render,
        &["render", "renderer"],
        "pdf",
        "PDF",
        Kind::Enum(PDF),
        Now,
        "Renderer for PDF responses",
    ),
    setting(
        S::Render,
        &["render", "renderer"],
        "image",
        "Images",
        Kind::Enum(IMAGES),
        Now,
        "Renderer for raster images",
    ),
    setting(
        S::Render,
        &["render", "renderer"],
        "svg",
        "SVG",
        Kind::Enum(SVGS),
        Now,
        "Renderer for SVG",
    ),
    heading(
        unset(
            setting(
                S::Render,
                &["render", "chromium"],
                "binary",
                "Binary",
                Kind::Path { dir: false },
                Now,
                "Browser for html.chromium; empty searches PATH",
            ),
            "searches PATH",
        ),
        "Chromium",
    ),
    setting(
        S::Render,
        &["render", "chromium"],
        "timeout_secs",
        "Timeout",
        int(1, 30, 1, "s"),
        Now,
        "Seconds before any render is abandoned",
    ),
    setting(
        S::Render,
        &["render", "chromium"],
        "viewport",
        "Viewport",
        Kind::AutoOrInt {
            min: 320,
            max: 2560,
        },
        Now,
        "Screenshot width: auto (pane width) or pixels",
    ),
    setting(
        S::Render,
        &["render", "chromium"],
        "images",
        "Images",
        Kind::Enum(HTML_IMAGES),
        Now,
        "Images in rendered HTML",
    ),
    heading(
        setting(
            S::Render,
            &["render", "pdf"],
            "max_pages",
            "Max pages",
            int(1, 20, 1, ""),
            Now,
            "Pages rendered",
        ),
        "PDF",
    ),
    setting(
        S::Render,
        &["render", "pdf"],
        "dpi",
        "DPI",
        int(36, 200, 1, ""),
        Now,
        "Resolution",
    ),
    heading(
        setting(
            S::Render,
            &["render", "limits", "max_body_mb"],
            "html",
            "Max HTML body",
            int(1, 16, 1, "MiB"),
            Now,
            "Largest HTML body rendered; bigger shows as text",
        ),
        "Limits",
    ),
    setting(
        S::Render,
        &["render", "limits", "max_body_mb"],
        "svg",
        "Max SVG body",
        int(1, 8, 1, "MiB"),
        Now,
        "Largest SVG body rendered",
    ),
    setting(
        S::Render,
        &["render", "limits", "max_body_mb"],
        "pdf",
        "Max PDF body",
        int(1, 32, 1, "MiB"),
        Now,
        "Largest PDF body rendered",
    ),
    setting(
        S::Render,
        &["render", "limits", "max_body_mb"],
        "image",
        "Max image body",
        int(1, 32, 1, "MiB"),
        Now,
        "Largest image body rendered",
    ),
    setting(
        S::Render,
        &["render", "limits"],
        "max_images",
        "Max images",
        int(0, 200, 1, ""),
        Now,
        "Images one HTML render may load",
    ),
    // [oracle]
    setting(
        S::Oracle,
        &["oracle"],
        "backend",
        "Backend",
        Kind::Enum(BACKENDS),
        Restart,
        "Where out-of-band interactions are collected",
    ),
    guarded(
        unset(
            setting(
                S::Oracle,
                &["oracle"],
                "server_url",
                "Server URL",
                Kind::Str {
                    hint: "https://…"
                },
                Restart,
                "The interactsh server; required for interactsh",
            ),
            "no server",
        ),
        Guard::PlainHttp,
    ),
    unset(
        setting(
            S::Oracle,
            &["oracle"],
            "payload_domain",
            "Payload domain",
            Kind::Str {
                hint: "oast.example.com",
            },
            Restart,
            "The hexe-oracle domain when the API host differs",
        ),
        "server URL's host",
    ),
    unset(
        setting(
            S::Oracle,
            &["oracle"],
            "token",
            "Token",
            Kind::Secret,
            Restart,
            "Authorization value for a token-protected server",
        ),
        "no token",
    ),
    setting(
        S::Oracle,
        &["oracle"],
        "poll_interval_secs",
        "Poll interval",
        int(1, 3600, 1, "s"),
        Restart,
        "Seconds between polls; failures back off to 60 s",
    ),
    guarded(
        setting(
            S::Oracle,
            &["oracle"],
            "accept_invalid_certs",
            "Invalid certs",
            Kind::Bool,
            Restart,
            "Skip TLS certificate checks (self-signed server)",
        ),
        Guard::SkipCertChecks,
    ),
    // [apprentice]
    setting(
        S::Apprentice,
        &["apprentice"],
        "confirm",
        "Confirm sends",
        Kind::Enum(APPRENTICE_CONFIRM),
        Restart,
        "Which agent sends the operator must approve",
    ),
    // QA-2351: every agent check waits for the operator by default.
    setting(
        S::Apprentice,
        &["apprentice"],
        "confirm_checks",
        "Confirm checks",
        Kind::Bool,
        Restart,
        "Hold every agent run_check for your Run",
    ),
    setting(
        S::Apprentice,
        &["apprentice"],
        "timeout_secs",
        "Send timeout",
        int(1, 600, 1, "s"),
        Restart,
        "Per-request agent send timeout",
    ),
    heading(
        unset(
            setting(
                S::Apprentice,
                &["apprentice"],
                "endpoint",
                "Model endpoint",
                Kind::Str {
                    hint: "http://127.0.0.1:11434/v1",
                },
                Now,
                "OpenAI-compatible base URL of the built-in model",
            ),
            "off",
        ),
        "Built-in model",
    ),
    unset(
        setting(
            S::Apprentice,
            &["apprentice"],
            "model",
            "Model",
            Kind::Str { hint: "model id" },
            Now,
            "The server's model id; required with the endpoint",
        ),
        "none",
    ),
    guarded(
        setting(
            S::Apprentice,
            &["apprentice"],
            "allow_remote",
            "Allow remote",
            Kind::Bool,
            Now,
            "Let the model run on another machine",
        ),
        Guard::RemoteModel,
    ),
    guarded(
        setting(
            S::Apprentice,
            &["apprentice"],
            "allow_remote_plaintext",
            "Allow plain http",
            Kind::Bool,
            Now,
            "Reach a remote model without TLS (unencrypted)",
        ),
        Guard::RemoteModel,
    ),
    unset(
        setting(
            S::Apprentice,
            &["apprentice"],
            "ca_file",
            "CA file",
            Kind::Str { hint: "path.pem" },
            Now,
            "Extra trust roots for an https model endpoint",
        ),
        "none",
    ),
    setting(
        S::Apprentice,
        &["apprentice"],
        "use_api_key",
        "Use API key",
        Kind::Bool,
        Now,
        "Send the keychain or environment key as Bearer",
    ),
    setting(
        S::Apprentice,
        &["apprentice"],
        "answer_timeout_secs",
        "Answer time",
        int(10, 1800, 10, "s"),
        Now,
        "Model time per answer, tool calls excluded",
    ),
    setting(
        S::Apprentice,
        &["apprentice"],
        "idle_timeout_secs",
        "Idle timeout",
        int(5, 600, 5, "s"),
        Now,
        "Silence between stream bytes before a stop",
    ),
    setting(
        S::Apprentice,
        &["apprentice"],
        "max_rounds",
        "Rounds per answer",
        int(1, 32, 1, ""),
        Now,
        "Model requests one answer may make",
    ),
    setting(
        S::Apprentice,
        &["apprentice"],
        "answer_bytes",
        "Answer size",
        int(4096, 262_144, 4096, "B"),
        Now,
        "Prose per answer before it is cut",
    ),
    setting(
        S::Apprentice,
        &["apprentice"],
        "tool_result_bytes",
        "Tool result size",
        int(2048, 262_144, 2048, "B"),
        Now,
        "Largest tool result given to the model",
    ),
    setting(
        S::Apprentice,
        &["apprentice"],
        "context_exchanges",
        "Earlier exchanges",
        int(0, 64, 1, ""),
        Now,
        "Earlier exchanges sent as context",
    ),
    setting(
        S::Apprentice,
        &["apprentice"],
        "context_bytes",
        "Context size",
        int(8192, 2_097_152, 8192, "B"),
        Now,
        "Context bytes per request (about 4 per token)",
    ),
    setting(
        S::Apprentice,
        &["apprentice"],
        "memory",
        "Project memory",
        Kind::Enum(APPRENTICE_MEMORY),
        Now,
        "MEMORY.md the main thread keeps; not scrubbed",
    ),
    setting(
        S::Apprentice,
        &["apprentice"],
        "memory_context_bytes",
        "Memory per prompt",
        int(0, 262_144, 1024, "B"),
        Now,
        "MEMORY.md bytes sent with each prompt",
    ),
    setting(
        S::Apprentice,
        &["apprentice"],
        "max_tasks",
        "Open tasks",
        int(0, 8, 1, ""),
        Now,
        "Task threads open at once; 0 turns tasks off",
    ),
    setting(
        S::Apprentice,
        &["apprentice"],
        "observe",
        "Observe traffic",
        Kind::Bool,
        Now,
        "Background turns read new traffic into MEMORY.md",
    ),
    setting(
        S::Apprentice,
        &["apprentice"],
        "observe_interval_secs",
        "Observe every",
        int(60, 3600, 60, "s"),
        Now,
        "Longest wait between turns; 50 new requests sooner",
    ),
    guarded(
        setting(
            S::Apprentice,
            &["apprentice"],
            "observe_remote",
            "Observe remotely",
            Kind::Bool,
            Now,
            "Let a remote model observe (uploads digests)",
        ),
        Guard::RemoteObserve,
    ),
    setting(
        S::Apprentice,
        &["apprentice"],
        "name_recast_tabs",
        "Name Recast tabs",
        Kind::Bool,
        Now,
        "The Apprentice titles tabs you did not name",
    ),
    // [scanner]
    setting(
        S::Scanner,
        &["scanner"],
        "active_checks",
        "Active checks",
        Kind::Bool,
        Now,
        "Offer checks that send requests (off: none starts)",
    ),
    setting(
        S::Scanner,
        &["scanner"],
        "intrusive_checks",
        "Intrusive checks",
        Kind::Bool,
        Now,
        "Checks that change state (needs active checks)",
    ),
    setting(
        S::Scanner,
        &["scanner"],
        "passive",
        "Passive checks",
        Kind::Bool,
        Now,
        "Check in-scope traffic and its Referers (sends nothing)",
    ),
    unset(
        setting(
            S::Scanner,
            &["scanner"],
            "trusted_origins",
            "Trusted origins",
            Kind::Str { hint: LIST_HINT },
            Now,
            "Origins the CORS check trusts, comma-separated",
        ),
        "none",
    ),
    // [jobs]
    setting(
        S::Jobs,
        &["jobs"],
        "max_concurrent",
        "Max concurrent",
        int(1, 64, 1, ""),
        Restart,
        "Jobs running at once, over all hosts",
    ),
    setting(
        S::Jobs,
        &["jobs"],
        "per_host_concurrent",
        "Per host",
        int(1, 16, 1, ""),
        Restart,
        "Jobs at once against the same host",
    ),
    setting(
        S::Jobs,
        &["jobs"],
        "per_host_min_interval_ms",
        "Min interval / host",
        int_special(0, 3_600_000, 100, "ms", (0, "no gap")),
        Restart,
        "Least time between starts on one host",
    ),
    setting(
        S::Jobs,
        &["jobs"],
        "timeout_secs",
        "Timeout",
        int_special(0, 604_800, 60, "s", (0, "never")),
        Restart,
        "A longer job is stopped; 0 never",
    ),
    setting(
        S::Jobs,
        &["jobs"],
        "kill_grace_ms",
        "Kill grace",
        int(100, 60_000, 100, "ms"),
        Restart,
        "SIGTERM, then SIGKILL after this",
    ),
    setting(
        S::Jobs,
        &["jobs"],
        "scrollback_lines",
        "Scrollback",
        int(100, 100_000, 100, "lines"),
        Restart,
        "Output lines kept per job",
    ),
    unset(
        setting(
            S::Jobs,
            &["jobs"],
            "temp_dir",
            "Temp dir",
            Kind::Path { dir: true },
            Restart,
            "Where job directories are made",
        ),
        "system temp",
    ),
    // [findings]
    setting(
        S::Findings,
        &["findings"],
        "duplicate_title_similarity",
        "Duplicate similarity",
        Kind::Float {
            min: 0.0,
            max: 1.0,
            step: 0.05,
        },
        Now,
        "Title similarity for a possible-duplicate hint",
    ),
    // [target]
    setting(
        S::Target,
        &["target"],
        "url_template",
        "URL template",
        Kind::Enum(URL_TEMPLATES),
        Now,
        "What a discovered URL opens with in Recast",
    ),
    // [startup]
    setting(
        S::Startup,
        &["startup"],
        "mode",
        "Start in",
        Kind::Enum(STARTUP_MODES),
        Restart,
        "What hexe opens without --project or --temp",
    ),
    setting(
        S::Startup,
        &["startup"],
        "walkthrough_seen",
        "Walkthrough seen",
        Kind::Bool,
        Restart,
        "Off: the first-run walkthrough shows at the next start",
    ),
    setting(
        S::Startup,
        &["startup"],
        "terminal_seen",
        "Terminal step seen",
        Kind::Bool,
        Restart,
        "Off: the first start asks for your terminal again",
    ),
    setting(
        S::Startup,
        &["startup"],
        "setup_seen",
        "Setup card seen",
        Kind::Bool,
        Restart,
        "Off: the next start shows Your setup again",
    ),
    // [logging]
    setting(
        S::Logging,
        &["logging"],
        "level",
        "Log level",
        Kind::Enum(LEVELS),
        Restart,
        "Log level for hexe's own modules",
    ),
    // [tutorial] (Q8)
    unset(
        setting(
            S::Tutorial,
            &["tutorial"],
            "mode",
            "Help",
            Kind::Enum(TUTORIAL_MODES),
            Now,
            "How much help appears by itself",
        ),
        "not asked yet · tips",
    ),
];

/// The settings of `section`, in display order.
pub fn settings_in(section: SectionId) -> impl Iterator<Item = &'static Setting> {
    SETTINGS.iter().filter(move |s| s.section == section)
}

/// The setting at `path`/`key`, if the schema has it.
pub fn find(path: &[&str], key: &str) -> Option<&'static Setting> {
    SETTINGS.iter().find(|s| s.is(path, key))
}

/// The embedded defaults as a TOML table (parsed once).
pub fn defaults() -> &'static toml::Table {
    static DEFAULTS: OnceLock<toml::Table> = OnceLock::new();
    DEFAULTS.get_or_init(|| {
        // The embedded defaults parse (asserted by the config tests); an
        // empty table only shows every value as unset.
        toml::from_str(super::DEFAULT_CONFIG_TOML).unwrap_or_default()
    })
}

/// The default value of `setting`, if the defaults have one.
pub fn default_of(setting: &Setting) -> Option<&'static toml::Value> {
    let mut at = defaults();
    for p in setting.path {
        at = at.get(*p)?.as_table()?;
    }
    at.get(setting.key)
}

/// True for a choice the loader accepts under another name (`full` for
/// `physical`); the row shows the canonical one (§4.2).
pub fn alias_of(setting: &Setting, value: &str) -> Option<&'static str> {
    (setting.path == ["ui"] && setting.key == "key_labels" && value == "full").then_some("physical")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use unicode_width::UnicodeWidthStr;

    /// Leaf keys of a table, dotted (`render.pdf.dpi`).
    fn leaves(prefix: &str, t: &toml::Table, out: &mut Vec<String>) {
        for (k, v) in t {
            let name = if prefix.is_empty() {
                k.clone()
            } else {
                format!("{prefix}.{k}")
            };
            match v {
                toml::Value::Table(sub) => leaves(&name, sub, out),
                _ => out.push(name),
            }
        }
    }

    /// §9: every leaf key of `config.default.toml` that Settings edits has a
    /// schema entry, and every entry is a real key with a default (or is
    /// documented as unset in the commented-out defaults).
    #[test]
    fn schema_matches_the_default_config() {
        let mut keys = Vec::new();
        leaves("", defaults(), &mut keys);
        // Read-only sections in J5 (Editors and Wordlists are listed as
        // values, Tools and Actions as their own views).
        let read_only = ["editors."];
        for k in &keys {
            if read_only.iter().any(|p| k.starts_with(p)) {
                continue;
            }
            assert!(
                SETTINGS.iter().any(|s| s.dotted() == *k),
                "{k} has no schema entry"
            );
        }
        for s in SETTINGS {
            let dotted = s.dotted();
            let documented = super::super::DEFAULT_CONFIG_TOML.contains(&format!("# {} =", s.key));
            assert!(
                keys.contains(&dotted) || (s.unset.is_some() && documented),
                "{dotted} is not a key of config.default.toml"
            );
            assert!(s.section.editable(), "{dotted}");
        }
        let mut seen = std::collections::HashSet::new();
        for s in SETTINGS {
            assert!(seen.insert(s.dotted()), "{} twice", s.dotted());
        }
    }

    /// §9: every doc fits the 80×24 footer (56 cells), every choice has a
    /// doc, labels fit the 24-cell label column.
    #[test]
    fn docs_and_labels_fit() {
        for s in SETTINGS {
            assert!(s.doc.width() <= 56, "{}: {}", s.dotted(), s.doc);
            assert!(!s.doc.ends_with('.'), "{}", s.dotted());
            // 24 cells, except the user-decided SCOPE-MAN label (32).
            let max = if s.key == "manual_enforcement" {
                32
            } else {
                24
            };
            assert!(s.label.width() <= max, "{}", s.label);
            if let Kind::Enum(choices) = s.kind {
                for c in choices {
                    assert!(!c.doc.is_empty(), "{} {}", s.dotted(), c.value);
                    assert!(c.doc.width() <= 44, "{} {}", s.dotted(), c.doc);
                }
            }
        }
    }

    /// §9: `applies` matches CONFIG.md's "read at startup" sections.
    #[test]
    fn applies_matches_the_docs() {
        for s in SETTINGS {
            // `[apprentice]`'s built-in model keys apply at the next prompt.
            let driver_key = s.path.first() == Some(&"apprentice")
                && !matches!(s.key, "confirm" | "confirm_checks" | "timeout_secs");
            // `[scanner] passive` / `trusted_origins` (SC2, UX review must-fix 1):
            // the engine applies them at once (`EngineHandle::configure_passive`
            // on every reload, `engine/passive.rs`), so Settings must not say
            // "restart" or show a restart-pending mark for them.
            let scanner_live = matches!(
                s.dotted().as_str(),
                "scanner.passive"
                    | "scanner.trusted_origins"
                    // FIRSTRUN: the class switches are one live gate.
                    | "scanner.active_checks"
                    | "scanner.intrusive_checks"
            );
            let restart = (matches!(
                s.path.first(),
                Some(&"jobs" | &"oracle" | &"apprentice" | &"scanner" | &"logging" | &"startup")
            ) && !driver_key
                && !scanner_live)
                // B8: the hide list reaches the open history view at once;
                // the Content-Length update reaches the engine at once.
                || (s.dotted().starts_with("proxy.")
                    && !matches!(s.key, "history_hide" | "intercept_update_content_length"));
            assert_eq!(s.applies == Applies::Restart, restart, "{}", s.dotted());
        }
        assert!(SectionId::Jobs.restart());
        assert!(!SectionId::Mouse.restart());
    }

    /// The built-in Settings table as one text: every section of
    /// [`SectionId::ALL`] in order, and under it its rows of [`SETTINGS`] in
    /// order (path, key, label, kind, when it applies, guard, unset text,
    /// heading). PC2 pin (`docs/arch/plugin-contributions.md` §6.2): taken
    /// before the table went behind `SettingsRegistry`; the registry's
    /// built-in view must dump to the same text
    /// (`config::registry::tests`).
    pub(crate) fn dump_builtins(
        sections: impl Iterator<Item = SectionId>,
        rows: impl Fn(SectionId) -> Vec<&'static Setting>,
    ) -> String {
        let mut out = String::new();
        for s in sections {
            out.push_str(&format!(
                "{} · {} · {} · {}{}\n",
                s.title(),
                s.table().unwrap_or("-"),
                s.root_key().unwrap_or("-"),
                if s.editable() {
                    "editable"
                } else {
                    "read-only"
                },
                if s.restart() { " · restart" } else { "" },
            ));
            for r in rows(s) {
                out.push_str(&format!(
                    "  {} | {} | {:?} | {:?} | {:?} | {:?} | {:?}\n",
                    r.display_path(),
                    r.label,
                    r.kind,
                    r.applies,
                    r.guard,
                    r.unset,
                    r.heading,
                ));
            }
        }
        out
    }

    /// PC2 pin: the sections and rows Settings derives from
    /// [`SectionId::ALL`] and [`SETTINGS`], row for row.
    #[test]
    fn the_builtin_sections_and_rows_are_pinned() {
        let dump = dump_builtins(SectionId::ALL.into_iter(), |s| settings_in(s).collect());
        // Every row is in exactly one listed section.
        assert_eq!(
            dump.lines().filter(|l| l.starts_with("  ")).count(),
            SETTINGS.len()
        );
        insta::assert_snapshot!("builtin_settings_table", dump);
    }

    #[test]
    fn defaults_come_from_the_embedded_file() {
        let s = find(&["mouse"], "scroll_lines").unwrap();
        assert_eq!(default_of(s).and_then(toml::Value::as_integer), Some(3));
        let t = find(&["oracle"], "token").unwrap();
        assert!(default_of(t).is_none());
        let h = find(&["render", "limits", "max_body_mb"], "html").unwrap();
        assert_eq!(default_of(h).and_then(toml::Value::as_integer), Some(5));
    }
}
