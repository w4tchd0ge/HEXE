//! Configuration: `config.toml`, `keymap.toml` and `theme.toml`.
//!
//! All three live in one directory: the platform config dir
//! ([`default_dir`]) or `--config-dir`. Each is optional; a missing file
//! means "defaults only". Loading is layered:
//!
//! - `config.toml` is merged table-by-table over the embedded
//!   [`DEFAULT_CONFIG_TOML`]. Unknown keys become [`ConfigWarning`]s (newer
//!   configs keep loading); wrong types are a [`ConfigError::Parse`] with
//!   file, line and column.
//! - `keymap.toml` is merged over the embedded keymap with
//!   [`Keymap::merge`]. An entry with an unknown context or action, a bad
//!   chord, or a binding that conflicts in its context is dropped with a
//!   warning and the default kept ([`keymap::layer`]); only TOML syntax or
//!   shape errors reject the file.
//! - `theme.toml` is parsed into [`ThemeOverrides`] (A6, see
//!   [`crate::theme::file`]): unknown tokens are warnings, a value that is
//!   not a colour is a [`ConfigError::Parse`] with file, line and column.
//!
//! [`load`] is synchronous and cheap (three small files); [`ConfigWatcher`]
//! re-runs it off the UI thread when a file changes.
//!
//! See `docs/CONFIG.md` for the user-facing description.

pub mod edit;
pub mod editors;
pub mod keymap;
pub mod registry;
pub mod render;
pub mod schema;
pub mod settings;
pub mod watch;

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use std::sync::Arc;

use hexe_core::actions::ActionRegistry;
use hexe_core::tools::ToolRegistry;

use crate::keymap::{Keymap, KeymapError, KeymapFile};
use crate::theme::file::ThemeOverrides;
use crate::theme::ThemeChoice;
#[allow(unused_imports)] // consumed by the external editor (C4)
pub use editors::{EditorChoice, EditorContext, EditorOrigin, EditorsConfig};
pub use settings::{ApprenticeConfig, ApprenticeConfirm, OracleBackend, OracleConfig, OracleSel};
pub use settings::{ClipboardBackend, ClipboardConfig};
pub use settings::{KeyLabels, MouseConfig, Settings};
#[allow(unused_imports)] // the whole [section] types, for settings UIs (J2)
pub use settings::{LogLevel, LoggingConfig, ProxyConfig, StartupMode, UiConfig};
pub use watch::{ConfigEvent, ConfigWatcher};

/// The shipped defaults, compiled in; also printed by
/// `hexe --print-default-config`.
pub const DEFAULT_CONFIG_TOML: &str = include_str!("../../assets/config.default.toml");

/// Renamed top-level tables of `config.toml`, still read: old name → current
/// name (the witch-theme renames). The loader reads the old table as the
/// new one with a warning; the new one wins as a whole when both are set.
/// Settings edits write the new name ([`edit`] renames an old-only table's
/// header in place first).
pub const LEGACY_SECTIONS: &[(&str, &str)] = &[("collaborator", "oracle")];

/// File name of the main config.
pub const CONFIG_FILE: &str = "config.toml";
/// File name of the keymap overrides.
pub const KEYMAP_FILE: &str = "keymap.toml";
/// File name of the theme.
pub const THEME_FILE: &str = "theme.toml";
/// All files [`load`] reads (and [`ConfigWatcher`] watches).
pub const FILES: [&str; 3] = [CONFIG_FILE, KEYMAP_FILE, THEME_FILE];

/// The platform config directory (`~/.config/hexe` on Linux), if the OS
/// reports a home directory.
pub fn default_dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", "hexe").map(|d| d.config_dir().to_path_buf())
}

/// A fully loaded configuration.
#[derive(Debug, Clone)]
pub struct Config {
    /// Directory the files were read from.
    pub dir: PathBuf,
    /// `config.toml`, layered over the defaults.
    pub settings: Settings,
    /// Default keymap with the user's accepted overrides.
    pub keymap: Keymap,
    /// `theme.toml` overrides (empty when absent).
    pub theme: ThemeOverrides,
    /// Built-in service actions plus the user's `[[actions]]` (S3).
    pub actions: Arc<ActionRegistry>,
    /// Non-fatal problems: unknown keys, rejected bindings, invalid tools.
    pub warnings: Vec<ConfigWarning>,
    /// Which of [`FILES`] existed.
    pub present: Vec<&'static str>,
    /// The text the config was loaded from (Settings edits it, J5). A file
    /// in [`Self::broken`] is `None` here: its built-in defaults are in use.
    pub sources: Sources,
    /// Files that did not load and run on their built-in defaults instead
    /// ([`load_lenient`], playtest #6): the error of each, `config.toml`
    /// first. Always empty from the strict [`load`] / [`from_sources`]. The
    /// files themselves are left exactly as they are.
    pub broken: Vec<ConfigError>,
    /// The text of each file in [`Self::broken`] as read (Settings shows a
    /// bad value of it, read-only or to fix in place).
    pub broken_sources: Sources,
}

/// What the state of `[scanner] active_checks` rests on (FIRSTRUN): HEXE
/// turns checks that send requests on only for a value the user, or the
/// setup they already had, clearly gave.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveBasis {
    /// The key is in `config.toml`: its value.
    File,
    /// No key, and a setup from before the key existed (the statement was
    /// acknowledged, or the setup card answered): on, as it always was.
    Existing,
    /// No config directory: nothing could be asked or remembered; the
    /// default applies.
    NoDirectory,
    /// No key and nobody was asked yet (a new user, also one whose first
    /// start was cut short): off until the setup card is answered.
    Unanswered,
    /// `config.toml` did not load, so what it says is unknown: off.
    Broken,
}

impl Config {
    /// True if `config.toml` did not load and runs on its defaults.
    pub fn config_file_broken(&self) -> bool {
        self.broken.iter().any(|e| {
            e.path()
                .and_then(Path::file_name)
                .is_none_or(|n| n == CONFIG_FILE)
        })
    }

    /// Whether checks that send requests are on, and what that rests on.
    /// A missing key is "on" only for a setup that had no such key.
    pub fn active_checks_basis(&self) -> (bool, ActiveBasis) {
        if self.config_file_broken() {
            return (false, ActiveBasis::Broken);
        }
        let value = self.settings.scanner.active_checks;
        let in_file = self
            .sources
            .config
            .as_deref()
            .is_some_and(|text| edit::raw_value(text, &["scanner"], "active_checks").is_some());
        if in_file {
            return (value, ActiveBasis::File);
        }
        if self.dir.as_os_str().is_empty() {
            return (value, ActiveBasis::NoDirectory);
        }
        let startup = self.settings.startup;
        if startup.walkthrough_seen || startup.setup_seen {
            (true, ActiveBasis::Existing)
        } else {
            (false, ActiveBasis::Unanswered)
        }
    }

    /// The upstream proxy setting for the engine. Fail closed: when
    /// `config.toml` did not load at the start and sets one, or could not
    /// even be read, only loopback targets are reached until it loads.
    pub fn upstream(&self) -> hexe_core::net::UpstreamConfig {
        let mut c = self.settings.upstream_proxy.to_core();
        c.blocked = match &self.broken_sources.config {
            Some(text) => text
                .lines()
                .any(|l| !l.trim_start().starts_with('#') && l.contains("upstream_proxy")),
            None => self.config_file_broken(),
        };
        c
    }

    /// [`Self::upstream`] for an engine that runs with `now`. A `config.toml`
    /// that is gone, is empty (cut short by an editor or a full disk) or does
    /// not load, does not say "no proxy": while one is in use everything but
    /// loopback is refused until the file is back.
    pub fn upstream_after(
        &self,
        now: &hexe_core::net::UpstreamConfig,
    ) -> hexe_core::net::UpstreamConfig {
        let mut c = self.upstream();
        let text = self.sources.config.as_deref().unwrap_or_default();
        c.blocked |= text.trim().is_empty() && now.is_active();
        c
    }
}

/// A non-fatal problem found while loading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigWarning {
    /// File the problem is in.
    pub file: PathBuf,
    /// What is wrong, for a toast or the log.
    pub message: String,
}

/// QA-3068: `payload_domain` set for a backend that does not use it.
const PAYLOAD_DOMAIN_UNUSED: &str =
    "[oracle] payload_domain is ignored: only the hexe-oracle backend uses it";

impl ConfigWarning {
    /// Whether it only says that a good value has no effect right now:
    /// shown like any warning, but no reason to refuse an edit.
    pub fn is_notice(&self) -> bool {
        self.message == PAYLOAD_DOMAIN_UNUSED
    }
}

impl fmt::Display for ConfigWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.file.display(), self.message)
    }
}

/// A position in a file, 1-based.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Location {
    /// Line, from 1.
    pub line: usize,
    /// Column in characters, from 1.
    pub column: usize,
}

impl Location {
    /// The position of byte `offset` in `text` (clamped to its length and
    /// to a char boundary).
    pub fn of(text: &str, offset: usize) -> Self {
        let mut offset = offset.min(text.len());
        while !text.is_char_boundary(offset) {
            offset -= 1;
        }
        let before = &text[..offset];
        let line = before.matches('\n').count() + 1;
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        let column = before[line_start..].chars().count() + 1;
        Self { line, column }
    }
}

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.line, self.column)
    }
}

/// Why a configuration could not be loaded. Nothing is applied when this is
/// returned: the previous config (or the defaults) stays in effect.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ConfigError {
    /// A file exists but could not be read.
    #[error("cannot read {}: {message}", path.display())]
    Io {
        /// The file.
        path: PathBuf,
        /// OS error text.
        message: String,
    },
    /// Invalid TOML or a value of the wrong type or range.
    #[error("{}{}: {message}", path.display(), fmt_loc(*location))]
    Parse {
        /// The file.
        path: PathBuf,
        /// Where, when the parser knows.
        location: Option<Location>,
        /// Parser message (one line).
        message: String,
    },
    /// `keymap.toml` is not valid TOML or has the wrong shape.
    #[error("{}{}: {}", path.display(), fmt_loc(*location), keymap_reason(source))]
    Keymap {
        /// The file.
        path: PathBuf,
        /// Where, for TOML errors.
        location: Option<Location>,
        /// The keymap error (boxed: it is much larger than the others).
        source: Box<KeymapError>,
    },
    /// The embedded defaults are broken (a build bug; caught by tests).
    #[error("built-in defaults are invalid: {0}")]
    Builtin(String),
    /// File watching could not be set up.
    #[error("cannot watch {}: {message}", path.display())]
    Watch {
        /// Directory.
        path: PathBuf,
        /// Reason.
        message: String,
    },
}

fn fmt_loc(loc: Option<Location>) -> String {
    loc.map(|l| format!(":{l}")).unwrap_or_default()
}

/// One-line reason for a keymap error, for a toast or the Settings Problems
/// pane (QA-333). A `toml` error's message can span lines (`invalid table
/// header` / `duplicate key …`); the status bar and `word_wrap` flatten it
/// to a single line, gluing the words — so join the lines with `: ` here,
/// keeping both sentences readable. The location is carried separately.
fn keymap_reason(e: &KeymapError) -> String {
    match e {
        KeymapError::Toml(t) => {
            let flat: Vec<&str> = t
                .message()
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .collect();
            if flat.is_empty() {
                e.to_string()
            } else {
                flat.join(": ")
            }
        }
        other => other.to_string(),
    }
}

/// `text` with the absolute `path` cut to its file name (`config.toml:3:1:
/// …`), so a toast keeps room for the reason (J5 UX §16.5).
fn with_file_name(text: String, path: Option<&Path>) -> String {
    match path.and_then(|p| Some((p.display().to_string(), p.file_name()?))) {
        Some((full, name)) => text.replacen(&full, &name.to_string_lossy(), 1),
        None => text,
    }
}

impl ConfigWarning {
    /// [`Display`](fmt::Display) with the file name only, for toasts.
    pub fn short(&self) -> String {
        with_file_name(self.to_string(), Some(&self.file))
    }
}

#[allow(dead_code)] // error locations for the Settings UI (J2)
impl ConfigError {
    /// [`Display`](fmt::Display) with the file name only, for toasts.
    pub fn short(&self) -> String {
        with_file_name(self.to_string(), self.path())
    }

    /// What is wrong, with the position but without the file path
    /// (`3:4: invalid table header`), for a notice that names the file
    /// itself.
    pub fn reason(&self) -> String {
        if let ConfigError::Io { message, .. } = self {
            return format!("cannot read it: {message}");
        }
        let full = self.to_string();
        match self.path().map(|p| p.display().to_string()) {
            Some(p) => full
                .strip_prefix(&p)
                .map(|rest| rest.trim_start_matches(':').trim_start().to_owned())
                .unwrap_or(full),
            None => full,
        }
    }

    /// The file the error is about.
    pub fn path(&self) -> Option<&Path> {
        match self {
            ConfigError::Io { path, .. }
            | ConfigError::Parse { path, .. }
            | ConfigError::Keymap { path, .. }
            | ConfigError::Watch { path, .. } => Some(path),
            ConfigError::Builtin(_) => None,
        }
    }

    /// Where in the file, when known.
    pub fn location(&self) -> Option<Location> {
        match self {
            ConfigError::Parse { location, .. } | ConfigError::Keymap { location, .. } => *location,
            _ => None,
        }
    }

    fn parse(path: &Path, text: &str, e: &toml::de::Error) -> Self {
        ConfigError::Parse {
            path: path.to_path_buf(),
            location: e.span().map(|s| Location::of(text, s.start)),
            message: one_line(e.message()),
        }
    }
}

/// toml messages may span lines; keep the first meaningful one.
pub(crate) fn one_line(msg: &str) -> String {
    msg.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or(msg)
        .to_owned()
}

/// The raw text of the three files (absent files are `None`). Also the
/// watcher's change detector. `Debug` shows sizes only: `config.toml` may
/// hold an Oracle token.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Sources {
    /// `config.toml`
    pub config: Option<String>,
    /// `keymap.toml`
    pub keymap: Option<String>,
    /// `theme.toml`
    pub theme: Option<String>,
}

impl fmt::Debug for Sources {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let size = |s: &Option<String>| s.as_ref().map(String::len);
        f.debug_struct("Sources")
            .field("config", &size(&self.config))
            .field("keymap", &size(&self.keymap))
            .field("theme", &size(&self.theme))
            .finish()
    }
}

impl Sources {
    /// Reads the files in `dir`. A missing file (or directory) is `None`.
    pub fn read(dir: &Path) -> Result<Self, ConfigError> {
        Ok(Self {
            config: read_optional(&dir.join(CONFIG_FILE))?,
            keymap: read_optional(&dir.join(KEYMAP_FILE))?,
            theme: read_optional(&dir.join(THEME_FILE))?,
        })
    }
}

/// Largest config file read; anything bigger (a runaway generator, a
/// symlink to `/dev/zero`) is an error instead of exhausting memory.
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;

fn read_optional(path: &Path) -> Result<Option<String>, ConfigError> {
    read_capped(path, MAX_FILE_BYTES)
}

/// [`read_optional`] with an explicit cap (tests use a small one).
fn read_capped(path: &Path, cap: u64) -> Result<Option<String>, ConfigError> {
    use std::io::Read;
    let io_err = |e: io::Error| ConfigError::Io {
        path: path.to_path_buf(),
        message: e.to_string(),
    };
    let file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_err(e)),
    };
    let mut bytes = Vec::new();
    file.take(cap.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(io_err)?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > cap {
        return Err(io_err(io::Error::other(format!(
            "file is larger than {} KiB",
            cap / 1024
        ))));
    }
    String::from_utf8(bytes).map(Some).map_err(|_| {
        io_err(io::Error::new(
            io::ErrorKind::InvalidData,
            "stream did not contain valid UTF-8",
        ))
    })
}

/// Reads and layers the config in `dir`.
#[cfg_attr(not(test), allow(dead_code))] // the app starts with `load_lenient`
pub fn load(dir: &Path) -> Result<Config, ConfigError> {
    from_sources(dir, &Sources::read(dir)?)
}

/// Layers already-read `sources`; `dir` is used for messages only.
pub fn from_sources(dir: &Path, sources: &Sources) -> Result<Config, ConfigError> {
    let mut warnings = Vec::new();
    let config_path = dir.join(CONFIG_FILE);
    let keymap_path = dir.join(KEYMAP_FILE);
    let theme_path = dir.join(THEME_FILE);

    let mut settings = match &sources.config {
        Some(text) => load_settings(&config_path, text, &mut warnings)?,
        None => default_settings()?,
    };
    for message in check_payload_domain(&mut settings.oracle) {
        warnings.push(ConfigWarning {
            file: config_path.clone(),
            message,
        });
    }
    for message in settings.upstream_proxy.problems() {
        warnings.push(ConfigWarning {
            file: config_path.clone(),
            message,
        });
    }
    for message in settings.editors.warnings() {
        warnings.push(ConfigWarning {
            file: config_path.clone(),
            message,
        });
    }
    for message in settings.render.resolve().1 {
        warnings.push(ConfigWarning {
            file: config_path.clone(),
            message,
        });
    }
    for e in ToolRegistry::builtin().extend_from_config(&settings.tools) {
        warnings.push(ConfigWarning {
            file: config_path.clone(),
            message: format!("[tools] {e}; tool ignored"),
        });
    }
    let actions = Arc::new(load_actions(
        &config_path,
        sources.config.as_deref(),
        &settings,
    )?);

    let defaults = Keymap::defaults().map_err(|e| ConfigError::Builtin(e.to_string()))?;
    let keymap = match &sources.keymap {
        Some(text) => {
            let keymap_err = |source: KeymapError| {
                let location = match &source {
                    KeymapError::Toml(e) => e.span().map(|s| Location::of(text, s.start)),
                    _ => None,
                };
                ConfigError::Keymap {
                    path: keymap_path.clone(),
                    location,
                    source: Box::new(source),
                }
            };
            let file = KeymapFile::parse(text).map_err(keymap_err)?;
            let layered = keymap::layer(&defaults, &file).map_err(keymap_err)?;
            for message in layered.warnings {
                warnings.push(ConfigWarning {
                    file: keymap_path.clone(),
                    message,
                });
            }
            layered.keymap
        }
        None => defaults,
    };

    let theme = match &sources.theme {
        Some(text) => {
            let (overrides, theme_warnings) = crate::theme::file::parse(&theme_path, text)?;
            for message in theme_warnings {
                warnings.push(ConfigWarning {
                    file: theme_path.clone(),
                    message,
                });
            }
            overrides
        }
        None => ThemeOverrides::default(),
    };
    // The Oracle client's own check (QA-174): a URL it would refuse is a
    // warning here, so Settings' dry run refuses it inline instead of
    // saving a value that leaves Oracle off at the next start. hexe-oracle
    // also refuses cleartext off loopback (it sends the key on every call).
    let url_problem = match settings.oracle.backend {
        OracleSel::Builtin(OracleBackend::HexeOracle) => {
            hexe_core::oast::hexe_oracle::server_url_problem
        }
        _ => hexe_core::oast::interactsh::server_url_problem,
    };
    if let Some(why) = settings.oracle.server_url.as_deref().and_then(url_problem) {
        warnings.push(ConfigWarning {
            file: config_path.clone(),
            message: format!("[oracle] server_url: {why}"),
        });
    }
    for message in settings.apprentice.problems() {
        warnings.push(ConfigWarning {
            file: config_path.clone(),
            message,
        });
    }
    if ThemeChoice::parse(&settings.ui.theme).is_none() {
        warnings.push(ConfigWarning {
            file: config_path.clone(),
            message: format!(
                "[ui] theme `{}` is not {}; using auto",
                settings.ui.theme,
                crate::theme::detect::THEME_NAMES
            ),
        });
    }
    if crate::theme::accent::AccentChoice::parse(&settings.ui.accent).is_none() {
        warnings.push(ConfigWarning {
            file: config_path.clone(),
            message: format!(
                "[ui] accent `{}` is not {}; using default",
                settings.ui.accent,
                crate::theme::accent::ACCENT_VALUES
            ),
        });
    }
    // ST0: the removed classic shell is read without a warning (one start
    // notice says it, `AppState::classic_shell_notice`).
    if crate::shell::Shell::parse(&settings.ui.shell).is_none()
        && settings.ui.shell != crate::shell::REMOVED_CLASSIC
    {
        warnings.push(ConfigWarning {
            file: config_path.clone(),
            message: format!(
                "[ui] shell `{}` is not {}; using lens",
                settings.ui.shell,
                crate::shell::SHELL_VALUES
            ),
        });
    }
    let mut bars = Vec::new();
    let _ = crate::shell::bars::BarLayout::from_config(&settings.ui.bars, &mut bars);
    warnings.extend(bars.into_iter().map(|message| ConfigWarning {
        file: config_path.clone(),
        message,
    }));
    if crate::tools::traffic_layout::TrafficLayout::parse(&settings.ui.traffic_layout).is_none() {
        warnings.push(ConfigWarning {
            file: config_path.clone(),
            message: format!(
                "[ui] traffic_layout `{}` is not {}; using auto",
                settings.ui.traffic_layout,
                crate::tools::traffic_layout::LAYOUT_VALUES
            ),
        });
    }
    if settings.editor.mode().is_none() {
        warnings.push(ConfigWarning {
            file: config_path.clone(),
            message: format!(
                "[editor] mode `{}` is not {}; using hexe",
                settings.editor.mode,
                settings::EDITOR_MODES
            ),
        });
    }
    if crate::tools::recast::layout::RecastLayout::parse(&settings.ui.recast_layout).is_none() {
        warnings.push(ConfigWarning {
            file: config_path.clone(),
            message: format!(
                "[ui] recast_layout `{}` is not {}; using auto",
                settings.ui.recast_layout,
                crate::tools::recast::layout::LAYOUT_VALUES
            ),
        });
    }
    if crate::shell::glyphs::GlyphSetting::parse(&settings.ui.glyphs).is_none() {
        warnings.push(ConfigWarning {
            file: config_path.clone(),
            message: format!(
                "[ui] glyphs `{}` is not {}; using auto",
                settings.ui.glyphs,
                crate::shell::glyphs::GLYPH_VALUES
            ),
        });
    }
    if let Some(m) = settings
        .tutorial
        .mode
        .as_deref()
        .filter(|m| crate::tutorial::Mode::parse(m).is_none())
    {
        warnings.push(ConfigWarning {
            file: config_path.clone(),
            message: format!(
                "[tutorial] mode \"{m}\" is not {}; using tips",
                crate::tutorial::MODE_VALUES
            ),
        });
    }
    if let Some(t) = settings
        .launch
        .terminal
        .as_deref()
        .filter(|t| crate::launch::TerminalSetting::parse(t).is_none())
    {
        warnings.push(ConfigWarning {
            file: config_path.clone(),
            message: format!(
                "[launch] terminal `{t}` is not {}; using auto",
                crate::launch::TERMINAL_VALUES
            ),
        });
    }
    if crate::terminal::profile::TerminalSetting::parse(&settings.ui.terminal).is_none() {
        warnings.push(ConfigWarning {
            file: config_path.clone(),
            message: format!(
                "[ui] terminal `{}` is not {}; using auto",
                settings.ui.terminal,
                crate::terminal::profile::TERMINAL_VALUES
            ),
        });
    }
    if crate::terminal::profile::MultiplexerSetting::parse(&settings.ui.multiplexer).is_none() {
        warnings.push(ConfigWarning {
            file: config_path.clone(),
            message: format!(
                "[ui] multiplexer `{}` is not {}; using auto",
                settings.ui.multiplexer,
                crate::terminal::profile::MULTIPLEXER_VALUES
            ),
        });
    }

    if let Err(bad) = settings.ui.brief_fold_headers.parse() {
        warnings.push(ConfigWarning {
            file: config_path.clone(),
            message: format!("[ui] brief_fold_headers: {bad}; using the default list"),
        });
    }

    let present = FILES
        .into_iter()
        .zip([&sources.config, &sources.keymap, &sources.theme])
        .filter_map(|(name, s)| s.as_ref().map(|_| name))
        .collect();
    Ok(Config {
        dir: dir.to_path_buf(),
        settings,
        keymap,
        theme,
        actions,
        warnings,
        present,
        sources: sources.clone(),
        broken: Vec::new(),
        broken_sources: Sources::default(),
    })
}

/// [`load`] that never refuses a user file (playtest #6, QA-2320): a file
/// that cannot be read or does not load is replaced by its built-in
/// defaults, and its error is kept in [`Config::broken`] (and as a
/// warning, so Settings › Problems lists it). The file is never touched.
/// Only [`ConfigError::Builtin`] (the embedded defaults themselves are
/// broken, a build bug) is still an error: there is nothing safe to fall
/// back to.
pub fn load_lenient(dir: &Path) -> Result<Config, ConfigError> {
    let mut broken = Vec::new();
    let mut read = |name: &str| match read_optional(&dir.join(name)) {
        Ok(text) => text,
        Err(e) => {
            broken.push(e);
            None
        }
    };
    let sources = Sources {
        config: read(CONFIG_FILE),
        keymap: read(KEYMAP_FILE),
        theme: read(THEME_FILE),
    };
    from_sources_lenient(dir, sources, broken)
}

/// [`load_lenient`] over already-read `sources`; `broken` holds files that
/// could not even be read.
pub fn from_sources_lenient(
    dir: &Path,
    mut sources: Sources,
    mut broken: Vec<ConfigError>,
) -> Result<Config, ConfigError> {
    let mut broken_sources = Sources::default();
    // At most one retry per file: each round drops the file that failed.
    for _ in 0..=FILES.len() {
        match from_sources(dir, &sources) {
            Ok(mut config) => {
                // `config.toml` first: it is what the notice names.
                broken.sort_by_key(|e| {
                    let name = e.path().and_then(Path::file_name);
                    FILES
                        .iter()
                        .position(|f| name.is_some_and(|n| n == *f))
                        .unwrap_or(FILES.len())
                });
                // The first is Settings' failure banner; the others are
                // listed as Problems.
                for e in broken.iter().skip(1).rev() {
                    config.warnings.insert(
                        0,
                        ConfigWarning {
                            file: e.path().map(Path::to_path_buf).unwrap_or_default(),
                            message: format!(
                                "does not load ({}); running on its built-in defaults, file left as it is",
                                e.reason()
                            ),
                        },
                    );
                }
                config.broken = broken;
                config.broken_sources = broken_sources;
                return Ok(config);
            }
            Err(e @ (ConfigError::Builtin(_) | ConfigError::Watch { .. })) => return Err(e),
            Err(e) => {
                let name = e.path().and_then(Path::file_name);
                let (slot, keep) = if name.is_some_and(|n| n == KEYMAP_FILE) {
                    (&mut sources.keymap, &mut broken_sources.keymap)
                } else if name.is_some_and(|n| n == THEME_FILE) {
                    (&mut sources.theme, &mut broken_sources.theme)
                } else {
                    (&mut sources.config, &mut broken_sources.config)
                };
                let Some(text) = slot.take() else {
                    // Defaults for that file failed too: a build bug.
                    return Err(ConfigError::Builtin(e.to_string()));
                };
                *keep = Some(text);
                broken.push(e);
            }
        }
    }
    Err(ConfigError::Builtin(
        "the built-in defaults do not load".to_owned(),
    ))
}

/// QA-3066: keeps `[oracle] payload_domain` only as a valid DNS name,
/// lower-cased (an invalid one is dropped with a warning, so Oracle mints
/// under the server URL's host as before), and warns when the backend does
/// not use it (only hexe-oracle does; Oracle off says nothing, so switching
/// it off in Settings is never refused).
fn check_payload_domain(oracle: &mut OracleConfig) -> Vec<String> {
    let Some(value) = oracle.payload_domain.take() else {
        return Vec::new();
    };
    let name = match settings::normalize_payload_domain(&value) {
        Ok(name) => name,
        Err(why) => return vec![format!("[oracle] payload_domain ignored: {why}")],
    };
    let mut out = Vec::new();
    match oracle.backend {
        OracleSel::Builtin(OracleBackend::HexeOracle | OracleBackend::None) => {}
        _ => out.push(PAYLOAD_DOMAIN_UNUSED.to_owned()),
    }
    oracle.payload_domain = Some(name);
    out
}

/// `text` with a `[ui] color` that is no colour depth set to `"auto"` (in
/// place: every other line, comment and position stays), and the warning
/// naming what was ignored. `None` when the key is absent or fine, or the
/// file is not TOML (the caller then reports that).
fn ignore_bad_color(text: &str) -> Option<(String, String)> {
    let mut doc: toml_edit::DocumentMut = text.parse().ok()?;
    let item = doc.get("ui")?.get("color")?;
    let known = match item.as_value() {
        Some(toml_edit::Value::String(s)) => crate::theme::ColorSetting::parse(s.value()).is_some(),
        Some(toml_edit::Value::Integer(n)) => {
            crate::theme::ColorSetting::parse(&n.value().to_string()).is_some()
        }
        _ => false,
    };
    if known {
        return None;
    }
    let shown = render::clean_value(item.to_string().trim());
    let message = format!(
        "[ui] color {shown} ignored; use {}",
        crate::theme::COLOR_VALUES
    );
    let ui = doc.get_mut("ui")?.as_table_like_mut()?;
    ui.insert("color", toml_edit::value("auto"));
    Some((doc.to_string(), message))
}

/// The built-in actions plus the `[[actions]]` of `text` (S3). An invalid
/// entry rejects the file with its line and column, like a wrong type: an
/// action is a command hexe may run, so it is never half-applied.
fn load_actions(
    path: &Path,
    text: Option<&str>,
    settings: &Settings,
) -> Result<ActionRegistry, ConfigError> {
    ActionRegistry::builtin().map_err(|e| ConfigError::Builtin(format!("actions: {e}")))?;
    ActionRegistry::load(text, &settings.tools).map_err(|e| ConfigError::Parse {
        path: path.to_path_buf(),
        location: Some(Location {
            line: e.line,
            column: e.column,
        }),
        message: format!("[[actions]] {}", e.message),
    })
}

/// The embedded defaults alone.
pub fn default_settings() -> Result<Settings, ConfigError> {
    toml::from_str(DEFAULT_CONFIG_TOML).map_err(|e| ConfigError::Builtin(e.to_string()))
}

/// Type-checks `text` on its own (for exact error positions and unknown-key
/// warnings), then deserializes the defaults with `text` merged over them.
fn load_settings(
    path: &Path,
    text: &str,
    warnings: &mut Vec<ConfigWarning>,
) -> Result<Settings, ConfigError> {
    // QA-CQ2-T1: a `[ui] color` that is no colour depth is ignored with a
    // warning, as the docs say; it used to reject the whole file.
    let without_bad_color = ignore_bad_color(text);
    let text = match &without_bad_color {
        Some((fixed, message)) => {
            warnings.push(ConfigWarning {
                file: path.to_path_buf(),
                message: message.clone(),
            });
            fixed.as_str()
        }
        None => text,
    };
    let mut unknown = Vec::new();
    let checked: Result<Settings, _> =
        serde_ignored::deserialize(toml::Deserializer::new(text), |p| {
            // `?` is serde_ignored's segment for an `Option` (the legacy
            // `[collaborator]` table): not part of the key the user wrote.
            unknown.push(p.to_string().replace(".?.", "."))
        });
    checked.map_err(|e| ConfigError::parse(path, text, &e))?;
    for key in unknown {
        // A secret under `[apprentice]` (AP6 §7): its own text, never the
        // value; the driver stays off (below).
        if matches!(key.as_str(), "apprentice.api_key" | "apprentice.token") {
            if !warnings
                .iter()
                .any(|w| w.message == settings::SECRET_IN_CONFIG)
            {
                warnings.push(ConfigWarning {
                    file: path.to_path_buf(),
                    message: settings::SECRET_IN_CONFIG.to_owned(),
                });
            }
            continue;
        }
        // `[render]` isolation switches get a warning that says why.
        let message =
            render::isolation_key(&key).unwrap_or_else(|| format!("unknown key `{key}` ignored"));
        warnings.push(ConfigWarning {
            file: path.to_path_buf(),
            message,
        });
    }

    let mut merged: toml::Table = toml::from_str(DEFAULT_CONFIG_TOML)
        .map_err(|e: toml::de::Error| ConfigError::Builtin(e.to_string()))?;
    let mut user: toml::Table =
        toml::from_str(text).map_err(|e| ConfigError::parse(path, text, &e))?;
    let secret_in_config = user
        .get("apprentice")
        .and_then(toml::Value::as_table)
        .is_some_and(|t| t.contains_key("api_key") || t.contains_key("token"));
    for message in rename_legacy_sections(&mut user) {
        warnings.push(ConfigWarning {
            file: path.to_path_buf(),
            message,
        });
    }
    merge_tables(&mut merged, user);
    // The user part type-checked above and the defaults are tested, so this
    // only fails on a bug; report it against the user file anyway.
    let mut settings: Settings =
        toml::Value::Table(merged)
            .try_into()
            .map_err(|e: toml::de::Error| ConfigError::Parse {
                path: path.to_path_buf(),
                location: None,
                message: one_line(e.message()),
            })?;
    settings.apprentice.secret_in_config = secret_in_config;
    // `[plugins]` holds only plugin tables (PC2): anything else directly
    // under it is reserved for hexe and ignored with a warning.
    for message in std::mem::take(&mut settings.plugins.problems) {
        warnings.push(ConfigWarning {
            file: path.to_path_buf(),
            message,
        });
    }
    // `[layout.*]` is read leniently (PL2): what it ignored is a warning.
    for message in std::mem::take(&mut settings.layout.problems) {
        warnings.push(ConfigWarning {
            file: path.to_path_buf(),
            message,
        });
    }
    Ok(settings)
}

/// Moves each [`LEGACY_SECTIONS`] table of a user file to its current name,
/// with one deprecation warning each. When the current table is set too it
/// wins **as a whole** and the old one is dropped (warned): the tables are
/// never merged key by key, so a `token` from `[collaborator]` can never be
/// sent to a `server_url` from `[oracle]`.
fn rename_legacy_sections(user: &mut toml::Table) -> Vec<String> {
    let mut warnings = Vec::new();
    for (old, new) in LEGACY_SECTIONS {
        let Some(table) = user.remove(*old) else {
            continue;
        };
        if user.contains_key(*new) {
            warnings.push(format!(
                "`[{old}]` is ignored: `[{new}]` is also set and wins (`[{old}]` is its name before the rename; move what you still need into `[{new}]`)"
            ));
        } else {
            warnings.push(format!(
                "`[{old}]` was renamed `[{new}]`; read as `[{new}]` (rename the table)"
            ));
            user.insert((*new).to_owned(), table);
        }
    }
    warnings
}

/// Deep-merges `over` into `base`: tables merge key by key, anything else
/// (including arrays) is replaced.
fn merge_tables(base: &mut toml::Table, over: toml::Table) {
    for (key, value) in over {
        match (base.get_mut(&key), value) {
            (Some(toml::Value::Table(b)), toml::Value::Table(o)) => merge_tables(b, o),
            (_, v) => {
                base.insert(key, v);
            }
        }
    }
}

#[cfg(test)]
mod tests;
