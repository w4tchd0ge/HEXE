//! Typed sections of `config.toml`.
//!
//! Every section is `#[serde(default)]` and its `Default` matches the
//! embedded `assets/config.default.toml` (asserted by a test), so a user file
//! can be type-checked on its own and only has to name the keys it changes.

use std::collections::BTreeMap;
use std::net::SocketAddr;

use hexe_core::tools::GenericToolConfig;
use serde::{Deserialize, Deserializer};

use super::editors::EditorsConfig;
use super::render::RenderConfig;
use crate::theme::ColorSetting;

/// Everything in `config.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// `[ui]`
    pub ui: UiConfig,
    /// `[mouse]`
    pub mouse: MouseConfig,
    /// `[editor]`: the message editor.
    pub editor: EditorConfig,
    /// `[editors]`: external ones.
    pub editors: EditorsConfig,
    /// `[proxy]`
    pub proxy: ProxyConfig,
    /// `[upstream_proxy]`: the proxy HEXE itself uses.
    pub upstream_proxy: UpstreamProxyConfig,
    /// `[logging]`
    pub logging: LoggingConfig,
    /// `[startup]`: what hexe opens when started without a project flag.
    pub startup: StartupConfig,
    /// `[oracle]` (also read from the old `[collaborator]`, see
    /// [`super::LEGACY_SECTIONS`]).
    pub oracle: OracleConfig,
    /// `[collaborator]`, the table's name before the Collaborator → Oracle
    /// rename. Only here so a user file type-checks it with exact error
    /// positions; the loader moves it to `oracle` (or drops it when
    /// `[oracle]` is set too) before layering, so a loaded config always
    /// holds `None`.
    #[serde(rename = "collaborator")]
    pub legacy_collaborator: Option<OracleConfig>,
    /// `[apprentice]` (M10/M11): the local MCP agent's send policy.
    pub apprentice: ApprenticeConfig,
    /// `[scanner]`: which check classes the Scanner offers.
    pub scanner: ScannerConfig,
    /// `[transmutations]` (TX-T10): the recipe engine's operator settings.
    pub transmutations: TransmutationsConfig,
    /// `[tutorial]` (Q6): how much help appears by itself.
    pub tutorial: TutorialConfig,
    /// `[browser]` (Q10): HEXE's managed browser.
    pub browser: BrowserConfig,
    /// `[clipboard]`
    pub clipboard: ClipboardConfig,
    /// `[launch]`: `hexe launch`, the dedicated terminal window.
    pub launch: LaunchConfig,
    /// `[a11y]` (ST4): the accessibility export.
    pub a11y: A11yConfig,
    /// `[jobs]`: limits for external tool runs (S4).
    pub jobs: JobsSettings,
    /// `[findings]`: the Findings tool (V4).
    pub findings: FindingsSettings,
    /// `[target]`: Target and the URLs it found (L7).
    pub target: TargetSettings,
    /// `[scope]` (SCOPE-MAN): how operator-initiated sends treat the scope.
    pub scope: ScopeSettings,
    /// `[render]` (R2; validated by [`RenderConfig::resolve`]).
    pub render: RenderConfig,
    /// `[layout.<tool>]`: per-tool split pane orientation and ratio
    /// (resizable split panes). Written by a drag or keyboard resize,
    /// applied to each tool at startup.
    pub layout: LayoutConfig,
    /// `[tools.<id>]`: user-defined external tools.
    pub tools: BTreeMap<String, GenericToolConfig>,
    /// `[[actions]]`: user service actions (S3). Validated from the file
    /// text by [`hexe_core::actions`] (for exact positions) into
    /// [`super::Config::actions`]; kept raw here only so the key is known.
    pub actions: RawActions,
    /// `[wordlists]`: named wordlists for service actions (`name = path`).
    pub wordlists: BTreeMap<String, String>,
    /// `[plugins.<key>]` (PC2): one opaque table per plugin config key.
    pub plugins: PluginTables,
}

/// `[plugins.*]` (PC2, `docs/arch/plugin-contributions.md` §6.2): the
/// settings of plugins, one table per plugin **config key** (the plugin id
/// with `.` written `-`). The tables are opaque to the loader: what is in
/// them is checked against the plugin's own fields only while that plugin
/// is loaded, so nothing under `[plugins.<key>]` is ever an unknown key,
/// and the table of a plugin that is not loaded is kept as it is. A value
/// directly under `[plugins]` that is not a table is reserved for hexe:
/// ignored, with a warning ([`PluginTables::problems`]).
#[derive(Debug, Clone, Default)]
pub struct PluginTables {
    /// The tables, by config key.
    pub tables: BTreeMap<String, toml::Table>,
    /// What was ignored, one line each.
    pub problems: Vec<String>,
}

// By text: a TOML table holds floats, which have no total equality.
impl PartialEq for PluginTables {
    fn eq(&self, other: &Self) -> bool {
        self.problems == other.problems
            && self.tables.len() == other.tables.len()
            && self
                .tables
                .iter()
                .zip(&other.tables)
                .all(|((ak, a), (bk, b))| ak == bk && a.to_string() == b.to_string())
    }
}

impl Eq for PluginTables {}

impl<'de> Deserialize<'de> for PluginTables {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = BTreeMap::<String, toml::Value>::deserialize(d)?;
        let mut out = PluginTables::default();
        for (key, value) in raw {
            match value {
                toml::Value::Table(t) => {
                    out.tables.insert(key, t);
                }
                _ => out.problems.push(format!(
                    "`plugins.{key}` ignored: reserved for hexe (a plugin's settings are a table, `[plugins.<key>]`)"
                )),
            }
        }
        Ok(out)
    }
}

/// `[layout.*]`: saved pane layouts (resizable split panes; PL2 per view,
/// `docs/ux/panels.md` 11.1). `[layout.<tool>]` holds the tool's default
/// view, `[layout.<tool>.<view>]` each other view, `[layout.shell]` the
/// lens rail. Read leniently: a wrong type or an unknown key is a warning
/// ([`LayoutConfig::problems`]) and that value is ignored, never a load
/// error, so a hand-edited or newer layout cannot stop hexe from starting.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LayoutConfig {
    /// Entries by the tool's [`crate::tools::ToolId::config_id`] (and
    /// `shell`).
    pub entries: BTreeMap<String, LayoutEntry>,
    /// What was ignored, one line each (`layout.recast.ratio: …`).
    pub problems: Vec<String>,
}

impl LayoutConfig {
    /// The saved layout for the tool with config id `tool`, if any.
    pub fn get(&self, tool: &str) -> Option<&LayoutEntry> {
        self.entries.get(tool)
    }

    /// The saved layout of `tool`'s view `view` (a `[layout.<tool>.<view>]`
    /// table), if any.
    pub fn view(&self, tool: &str, view: &str) -> Option<&LayoutEntry> {
        self.entries.get(tool).and_then(|e| e.views.get(view))
    }

    /// `[layout.shell] rail_hidden`, when saved.
    pub fn rail_hidden(&self) -> Option<bool> {
        self.entries.get(SHELL_LAYOUT).and_then(|e| e.rail_hidden)
    }

    /// `[layout.shell] rail_width`, when saved.
    pub fn rail_width(&self) -> Option<u16> {
        self.entries.get(SHELL_LAYOUT).and_then(|e| e.rail_width)
    }
}

/// Old `[layout.<id>]` table names and the id each is now (the compare
/// tool's tab was `comparer` before it was named Scry). Read silently; the
/// current table wins when the file holds both, and saves write the
/// current one.
pub const LEGACY_LAYOUT_IDS: &[(&str, &str)] = &[("comparer", "scry")];

/// The `[layout.<id>]` table of the lens shell's chrome (the rail).
pub const SHELL_LAYOUT: &str = "shell";

/// Newest `version` of a `[layout.*]` table this hexe reads; a newer table
/// is ignored whole (`panels.md` 11.1).
pub const LAYOUT_VERSION: i64 = 1;

/// One saved layout table. Every field is optional; an invalid value
/// (unknown orientation, a ratio of the wrong arity) is ignored when applied,
/// never an error, so an old config falls back to the static default.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LayoutEntry {
    /// `"cols"` or `"rows"`.
    pub orientation: Option<String>,
    /// Per-pane percentages (one per pane); normalised to sum 100 on apply.
    pub ratio: Option<Vec<u16>>,
    /// Column widths the user set (`host 40, title 30`; Traffic's lists).
    pub columns: Option<String>,
    /// The table's format version (absent: 1).
    pub version: Option<i64>,
    /// The persisted tree (`panels.md` 11.1 grammar), for a tree-backed
    /// view.
    pub tree: Option<String>,
    /// `[layout.shell]`: the rail hidden (`shell.rail_toggle`).
    pub rail_hidden: Option<bool>,
    /// `[layout.shell]`: the width the user gave the rail, in cells.
    pub rail_width: Option<u16>,
    /// `[layout.<tool>.<view>]` tables under a tool's table.
    pub views: BTreeMap<String, LayoutEntry>,
}

impl LayoutEntry {
    /// True when the table is from a newer hexe ([`LAYOUT_VERSION`]).
    pub fn too_new(&self) -> bool {
        self.version.is_some_and(|v| v > LAYOUT_VERSION)
    }

    /// Reads one table at `path` (dotted, for the problems); `depth` 0 is a
    /// tool table (which may hold view tables), 1 a view table.
    fn read(path: &str, table: &toml::Table, depth: usize, problems: &mut Vec<String>) -> Self {
        let mut out = LayoutEntry::default();
        for (key, value) in table {
            let at = format!("{path}.{key}");
            match (key.as_str(), value) {
                ("orientation", toml::Value::String(s)) => out.orientation = Some(s.clone()),
                ("tree", toml::Value::String(s)) => out.tree = Some(s.clone()),
                ("columns", toml::Value::String(s)) if s.len() <= 512 => {
                    out.columns = Some(s.clone());
                }
                ("version", toml::Value::Integer(v)) => out.version = Some(*v),
                ("rail_hidden", toml::Value::Boolean(b)) if path == "layout.shell" => {
                    out.rail_hidden = Some(*b);
                }
                ("rail_width", toml::Value::Integer(n)) if path == "layout.shell" => {
                    match u16::try_from(*n) {
                        Ok(w) => out.rail_width = Some(w),
                        Err(_) => problems.push(format!("`{at}` ignored: not a width in cells")),
                    }
                }
                ("ratio", toml::Value::Array(items)) => {
                    let pcts: Option<Vec<u16>> = items
                        .iter()
                        .map(|v| v.as_integer().and_then(|i| u16::try_from(i).ok()))
                        .collect();
                    match pcts {
                        Some(p) if p.len() <= 16 => out.ratio = Some(p),
                        _ => problems.push(format!("`{at}` ignored: not a list of percentages")),
                    }
                }
                (_, toml::Value::Table(t)) if depth == 0 => {
                    let view = LayoutEntry::read(&at, t, depth + 1, problems);
                    out.views.insert(key.clone(), view);
                }
                ("orientation" | "tree" | "version" | "ratio" | "columns", _) => {
                    problems.push(format!("`{at}` ignored: wrong type"));
                }
                ("rail_hidden" | "rail_width", _) if path == "layout.shell" => {
                    problems.push(format!("`{at}` ignored: wrong type"));
                }
                _ => problems.push(format!("unknown key `{at}` ignored")),
            }
        }
        out
    }
}

impl<'de> Deserialize<'de> for LayoutConfig {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = BTreeMap::<String, toml::Value>::deserialize(d)?;
        let mut out = LayoutConfig::default();
        // Old table names whose current table is in the file too: skipped.
        let shadowed: Vec<&str> = LEGACY_LAYOUT_IDS
            .iter()
            .filter(|(_, new)| raw.contains_key(*new))
            .map(|(old, _)| *old)
            .collect();
        for (tool, value) in raw {
            if shadowed.contains(&tool.as_str()) {
                continue;
            }
            let tool = LEGACY_LAYOUT_IDS
                .iter()
                .find(|(old, _)| *old == tool)
                .map_or(tool, |(_, new)| (*new).to_owned());
            match value {
                toml::Value::Table(t) => {
                    let path = format!("layout.{tool}");
                    let entry = LayoutEntry::read(&path, &t, 0, &mut out.problems);
                    out.entries.insert(tool, entry);
                }
                _ => out
                    .problems
                    .push(format!("`layout.{tool}` ignored: not a table")),
            }
        }
        Ok(out)
    }
}

/// The raw `[[actions]]` array (see [`Settings::actions`]).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(transparent)]
pub struct RawActions(pub Vec<toml::Value>);

// Only compared to tell config reloads apart; TOML floats in an action
// table are a type error there anyway.
impl Eq for RawActions {}

/// How chords are labelled outside `keymap.toml` (docs/ux/interaction.md §5).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KeyLabels {
    /// Shifted punctuation as the physical US chord: `Ctrl+Shift+.`.
    #[default]
    #[serde(alias = "full")]
    Physical,
    /// The produced character: `Ctrl+>`.
    Produced,
}

/// `[ui]`
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct UiConfig {
    /// Chord label style.
    pub key_labels: KeyLabels,
    /// `"auto"`, `"graphite"`, `"graphite-light"`, `"nightshade"`,
    /// `"high-contrast"`, `"high-contrast-light"` or `"ansi"` (`"dark"` and
    /// `"light"` are aliases of the graphite pair; anything else is a
    /// warning and means `auto`; see [`crate::theme::ThemeChoice`]).
    pub theme: String,
    /// Colour depth: `"auto"`, `"truecolor"`, `"256"`, `"16"` or `"none"`.
    pub color: ColorSetting,
    /// The accent (`"default"`, a preset name or `"#rrggbb"`; anything
    /// else is a warning and means default, see [`UiConfig::accent`]).
    pub accent: String,
    /// Show the project in the terminal's window title (OSC 2), restoring
    /// the previous title on exit (`docs/ux/projects.md` §7).
    pub set_title: bool,
    /// `"lens"` (U1, the default). `"classic"`, the shell removed in ST0,
    /// is read and means lens with one start notice; anything else is a
    /// warning and means lens, see [`UiConfig::shell`].
    pub shell: String,
    /// `"auto"`, `"unicode"` or `"plain"` (U3; anything else is a warning
    /// and means auto, see [`UiConfig::glyphs`]).
    pub glyphs: String,
    /// Draw the panes without focus one step muted in the lens shell
    /// (playtest K5; on by default). Truecolor and 256 colours only: in 16
    /// colours and without colour the rule and the title carry the cue.
    pub dim_unfocused: bool,
    /// Draw the icon column in menus (playtest K6; on by default).
    pub menu_icons: bool,
    /// The live tree watch: a local, read-only Unix socket that shows the
    /// window's semantic tree and the actions run to `hexe ui` (off by
    /// default; see [`crate::watch`]).
    pub tree_watch: bool,
    /// `"auto"` or a terminal id (Q9; anything else is a warning and
    /// means auto, see [`UiConfig::terminal`]).
    pub terminal: String,
    /// `"auto"`, `"none"` or a multiplexer id (Q9; anything else is a
    /// warning and means auto, see [`UiConfig::multiplexer`]).
    pub multiplexer: String,
    /// The headers the lens brief view folds into its `+N` line (U4): a
    /// comma-separated string or an array of names, `*` at the end for a
    /// prefix. A bad entry is a warning and means the default (see
    /// [`UiConfig::fold_list`]).
    pub brief_fold_headers: FoldHeaders,
    /// Where Traffic puts the exchange (playtest E3): `"auto"`, `"side"`
    /// or `"bottom"` (anything else is a warning and means auto, see
    /// [`UiConfig::traffic_layout`]).
    pub traffic_layout: String,
    /// How Recast's request and response share its area (playtest E3):
    /// `"auto"`, `"side"` or `"stacked"` (anything else is a warning and
    /// means auto, see [`UiConfig::recast_layout`]).
    pub recast_layout: String,
    /// Eye candy (`docs/ux/theme.md` §11): short effects over the frame.
    /// Off by default.
    pub eyecandy: bool,
    /// Reduced motion: keeps eye candy off whatever `eyecandy` says (as
    /// does a set `NO_MOTION`, see [`crate::eyecandy::REDUCED_MOTION_VARS`]).
    pub reduced_motion: bool,
    /// `[ui.bars]` (F13): where the top bar's and the left bar's entries
    /// sit, by entry id (`findings = "left"`, `{ slot, order, hide }`).
    /// Problems are warnings, see [`crate::shell::bars::BarLayout`].
    pub bars: crate::shell::bars::BarsConfig,
}

/// `[ui] brief_fold_headers` as written: `"Host, Accept*"` or
/// `["Host", "Accept*"]`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum FoldHeaders {
    /// A comma-separated list (the form Settings writes).
    List(String),
    /// An array of names.
    Array(Vec<String>),
}

impl Default for FoldHeaders {
    fn default() -> Self {
        Self::List(hexe_core::http::brief::DEFAULT_FOLD.join(", "))
    }
}

impl FoldHeaders {
    /// The parsed list, or the first bad entry.
    pub fn parse(
        &self,
    ) -> Result<hexe_core::http::brief::FoldList, hexe_core::http::brief::BadFoldEntry> {
        match self {
            Self::List(s) => hexe_core::http::brief::FoldList::parse_list(s),
            Self::Array(v) => hexe_core::http::brief::FoldList::parse(v.iter().map(String::as_str)),
        }
    }
}

impl UiConfig {
    /// The brief view's fold list: `[ui] brief_fold_headers`, or the default
    /// when an entry is bad (the loader warns).
    pub fn fold_list(&self) -> hexe_core::http::brief::FoldList {
        self.brief_fold_headers.parse().unwrap_or_default()
    }

    /// `[ui] accent`, or the palette's own when it is not one of the known
    /// values (the loader warns).
    pub fn accent(&self) -> crate::theme::accent::AccentChoice {
        crate::theme::accent::AccentChoice::parse(&self.accent).unwrap_or_default()
    }

    /// The glyph setting: `[ui] glyphs`, or auto when it is not one of the
    /// known values (the loader warns).
    pub fn glyphs(&self) -> crate::shell::glyphs::GlyphSetting {
        crate::shell::glyphs::GlyphSetting::parse(&self.glyphs).unwrap_or_default()
    }

    /// `[ui] terminal`, or auto when it is not one of the known values
    /// (the loader warns).
    pub fn terminal(&self) -> crate::terminal::profile::TerminalSetting {
        crate::terminal::profile::TerminalSetting::parse(&self.terminal).unwrap_or_default()
    }

    /// `[ui] multiplexer`, or auto when it is not one of the known values
    /// (the loader warns).
    pub fn multiplexer(&self) -> crate::terminal::profile::MultiplexerSetting {
        crate::terminal::profile::MultiplexerSetting::parse(&self.multiplexer).unwrap_or_default()
    }

    /// `[ui] traffic_layout`, or auto when it is not one of the known
    /// values (the loader warns).
    pub fn traffic_layout(&self) -> crate::tools::traffic_layout::TrafficLayout {
        crate::tools::traffic_layout::TrafficLayout::parse(&self.traffic_layout).unwrap_or_default()
    }

    /// `[ui] recast_layout`, or auto when it is not one of the known
    /// values (the loader warns).
    pub fn recast_layout(&self) -> crate::tools::recast::layout::RecastLayout {
        crate::tools::recast::layout::RecastLayout::parse(&self.recast_layout).unwrap_or_default()
    }

    /// The shell to draw: `[ui] shell`, or the default (lens) when it is
    /// not one of the known values (the loader warns, except for the
    /// removed `classic`).
    pub fn shell(&self) -> crate::shell::Shell {
        crate::shell::Shell::parse(&self.shell).unwrap_or_default()
    }
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            key_labels: KeyLabels::Physical,
            theme: "auto".to_owned(),
            color: ColorSetting::Auto,
            accent: "default".to_owned(),
            set_title: true,
            shell: "lens".to_owned(),
            glyphs: "auto".to_owned(),
            dim_unfocused: true,
            menu_icons: true,
            tree_watch: false,
            terminal: "auto".to_owned(),
            multiplexer: "auto".to_owned(),
            brief_fold_headers: FoldHeaders::default(),
            traffic_layout: "auto".to_owned(),
            recast_layout: "auto".to_owned(),
            eyecandy: true,
            reduced_motion: false,
            bars: crate::shell::bars::BarsConfig::default(),
        }
    }
}

/// `[mouse]`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct MouseConfig {
    /// Double-click interval in milliseconds (50..=2000).
    #[serde(deserialize_with = "double_click_ms")]
    pub double_click_ms: u64,
    /// Lines per wheel notch (1..=100).
    #[serde(deserialize_with = "scroll_lines")]
    pub scroll_lines: u16,
    /// Highlight the control under the pointer (E5). Off: hexe asks the
    /// terminal for no pointer motion at all.
    pub hover: bool,
}

impl Default for MouseConfig {
    fn default() -> Self {
        Self {
            double_click_ms: 400,
            scroll_lines: 3,
            hover: true,
        }
    }
}

/// `[editor]`: HEXE's own message editor (`docs/ux/editor-vim.md`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct EditorConfig {
    /// Whose keys it starts with: `"hexe"` or `"vim"` (anything else is a
    /// warning and means hexe, see [`EditorConfig::mode`]).
    pub mode: String,
}

/// The accepted `[editor] mode` spellings, for messages.
pub const EDITOR_MODES: &str = "`hexe` or `vim`";

impl EditorConfig {
    /// `[editor] mode`; `None` for anything but the two values. True is vim.
    pub fn mode(&self) -> Option<bool> {
        match self.mode.trim() {
            "hexe" => Some(false),
            "vim" => Some(true),
            _ => None,
        }
    }

    /// True for vim mode.
    pub fn vim(&self) -> bool {
        self.mode().unwrap_or_default()
    }
}

impl Default for EditorConfig {
    fn default() -> Self {
        Self {
            mode: "hexe".to_owned(),
        }
    }
}

fn double_click_ms<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    in_range(d, 50, 2000)
}

fn scroll_lines<'de, D: Deserializer<'de>>(d: D) -> Result<u16, D::Error> {
    let v = in_range(d, 1, 100)?;
    // In range 1..=100, so the conversion cannot fail; map it anyway.
    u16::try_from(v).map_err(serde::de::Error::custom)
}

/// Deserializes an integer and rejects values outside `min..=max`. The
/// error is raised inside the value, so TOML reports the value's position.
fn in_range<'de, D: Deserializer<'de>>(d: D, min: u64, max: u64) -> Result<u64, D::Error> {
    let v = i64::deserialize(d)?;
    match u64::try_from(v) {
        Ok(v) if (min..=max).contains(&v) => Ok(v),
        _ => Err(serde::de::Error::custom(format!(
            "{v} is out of range {min}..={max}"
        ))),
    }
}

/// `[proxy]`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ProxyConfig {
    /// Listen address, `ip:port`.
    pub listen: SocketAddr,
    /// Start with interception on.
    pub intercept_on_start: bool,
    /// Verify upstream TLS certificates. Off by default (playtest B1): test
    /// targets rarely have a certificate a public root signs; an explicit
    /// `true` verifies.
    pub upstream_tls_verify: bool,
    /// Update `Content-Length` of an edited held message when it is
    /// forwarded (user request 2026-12-15; on by default). Applied at once.
    pub intercept_update_content_length: bool,
    /// What a fresh Proxy history (Traffic › proxy) hides (playtest B8):
    /// class names of [`hexe_core::history::HideClass`]. The view's
    /// `assets` chip turns it off and on for the session; an empty list
    /// hides nothing. The Logger never reads it.
    #[serde(deserialize_with = "history_hide")]
    pub history_hide: hexe_core::history::HideSet,
}

/// `[upstream_proxy]` (`docs/ux/upstream-proxy.md`): kept as written, so
/// one bad value blocks what it decides and not the whole file.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct UpstreamProxyConfig {
    /// For `http` targets; empty: direct.
    pub http: String,
    /// For `https` targets; empty: direct.
    pub https: String,
    /// The first that matches comes before those two.
    pub rules: Vec<String>,
    /// Let the proxy resolve names whose address HEXE would have checked.
    pub allow_unchecked_names: bool,
}

impl UpstreamProxyConfig {
    /// What the engine reads.
    pub fn to_core(&self) -> hexe_core::net::UpstreamConfig {
        hexe_core::net::UpstreamConfig::read(
            &self.http,
            &self.https,
            &self.rules,
            self.allow_unchecked_names,
        )
    }

    /// What is wrong with the values, each message starting with its key.
    /// Repeats no address: one may hold a password. Whether a proxy is one of
    /// HEXE's own listeners is not known here: only what really listens
    /// counts, and that is checked when the proxy is dialled.
    pub fn problems(&self) -> Vec<String> {
        use hexe_core::net::upstream::{UpstreamRule, Way, MAX_RULES};
        let read = |way: Way| match way {
            Way::Unreadable(why) => Some(format!("{why} · these requests are refused")),
            _ => None,
        };
        let mut out = Vec::new();
        for (key, text) in [("http", &self.http), ("https", &self.https)] {
            out.extend(read(Way::read(text)).map(|why| format!("[upstream_proxy] {key}: {why}")));
        }
        for (i, rule) in self.rules.iter().enumerate() {
            let why = match rule.parse::<UpstreamRule>() {
                Ok(r) => read(r.way),
                Err(e) => Some(format!("{e} · what no earlier rule matches is refused")),
            };
            out.extend(why.map(|w| format!("[upstream_proxy] rules: rule {}: {w}", i + 1)));
        }
        if self.rules.len() > MAX_RULES {
            out.push(format!(
                "[upstream_proxy] rules: more than {MAX_RULES} · what they do not match is refused"
            ));
        }
        out
    }

    /// True if some `https` target may go through a proxy.
    pub fn may_proxy_https(&self) -> bool {
        let is_proxy = |way: &str| !way.is_empty() && !way.eq_ignore_ascii_case("direct");
        is_proxy(self.https.trim())
            || self
                .rules
                .iter()
                .filter_map(|r| r.split_whitespace().last())
                .any(is_proxy)
    }
}

/// `[proxy] history_hide`: a list of class names, each one known.
fn history_hide<'de, D: Deserializer<'de>>(d: D) -> Result<hexe_core::history::HideSet, D::Error> {
    use hexe_core::history::{HideClass, HideSet};
    let names = Vec::<String>::deserialize(d)?;
    let mut classes = Vec::with_capacity(names.len());
    for name in &names {
        match HideClass::parse(name) {
            Some(c) => classes.push(c),
            None => {
                let known: Vec<&str> = HideClass::ALL.iter().map(|c| c.as_str()).collect();
                return Err(serde::de::Error::custom(format!(
                    "unknown class {name:?} · one of {}",
                    known.join(", ")
                )));
            }
        }
    }
    Ok(HideSet::of(classes))
}

impl Default for ProxyConfig {
    fn default() -> Self {
        Self {
            listen: SocketAddr::from(([127, 0, 0, 1], 8080)),
            intercept_on_start: false,
            upstream_tls_verify: false,
            intercept_update_content_length: true,
            history_hide: hexe_core::history::HideSet::DEFAULT,
        }
    }
}

/// `[target]` (L7): Target and the URLs it found. Applied on reload.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct TargetSettings {
    /// What a discovered URL opens with in Recast (`session` or `plain`).
    pub url_template: hexe_core::recast::template::TemplateMode,
}

/// `[scope]` (SCOPE-MAN): how the sends the operator fires by hand treat
/// the project scope. Applied on reload.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ScopeSettings {
    /// A single Recast cast or a quick scan to an out-of-scope target asks
    /// first (`<host> is out of scope`); off sends without asking and shows
    /// `scope not enforced`. Group casts, Ritual and the Apprentice never
    /// read it.
    pub manual_enforcement: bool,
}

impl Default for ScopeSettings {
    fn default() -> Self {
        Self {
            manual_enforcement: true,
        }
    }
}

/// `[findings]` (V4): the Findings tool. Applied on reload.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(default)]
pub struct FindingsSettings {
    /// Least normalised-title similarity (0.0..=1.0) for a possible
    /// duplicate hint.
    #[serde(deserialize_with = "similarity")]
    pub duplicate_title_similarity: f64,
}

// Only compared to tell config reloads apart; the value is a finite number
// in 0.0..=1.0 (the deserializer refuses anything else), so `==` is total.
impl Eq for FindingsSettings {}

impl Default for FindingsSettings {
    fn default() -> Self {
        Self {
            duplicate_title_similarity: f64::from(hexe_core::findings::DEFAULT_TITLE_SIMILARITY),
        }
    }
}

fn similarity<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let v = f64::deserialize(d)?;
    if v.is_finite() && (0.0..=1.0).contains(&v) {
        Ok(v)
    } else {
        Err(serde::de::Error::custom(format!(
            "{v} is out of range 0.0..=1.0"
        )))
    }
}

/// `[jobs]` (S4): how external tools run in the Tools tab. Read at startup.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct JobsSettings {
    /// Jobs running at once (1..=64).
    #[serde(deserialize_with = "max_concurrent")]
    pub max_concurrent: u64,
    /// Jobs running at once against one host (1..=16).
    #[serde(deserialize_with = "per_host_concurrent")]
    pub per_host_concurrent: u64,
    /// Least time between two starts against one host, ms (0..=3600000).
    #[serde(deserialize_with = "per_host_min_interval_ms")]
    pub per_host_min_interval_ms: u64,
    /// Kill a job after this many seconds; 0 never (0..=604800).
    #[serde(deserialize_with = "timeout_secs")]
    pub timeout_secs: u64,
    /// Time between SIGTERM and SIGKILL on cancel, ms (100..=60000).
    #[serde(deserialize_with = "kill_grace_ms")]
    pub kill_grace_ms: u64,
    /// Output lines kept per job in the live pane (100..=100000).
    #[serde(deserialize_with = "scrollback_lines")]
    pub scrollback_lines: u64,
    /// Where job directories are made (default: `jobs` in the data directory).
    pub temp_dir: Option<String>,
}

impl Default for JobsSettings {
    fn default() -> Self {
        Self {
            max_concurrent: 4,
            per_host_concurrent: 1,
            per_host_min_interval_ms: 0,
            timeout_secs: 3600,
            kill_grace_ms: 3000,
            scrollback_lines: 5000,
            temp_dir: None,
        }
    }
}

impl JobsSettings {
    /// The core manager's settings.
    pub fn to_config(&self) -> hexe_core::jobs::JobsConfig {
        use std::time::Duration;
        let n = |v: u64| usize::try_from(v).unwrap_or(usize::MAX);
        hexe_core::jobs::JobsConfig {
            max_concurrent: n(self.max_concurrent),
            per_host_concurrent: n(self.per_host_concurrent),
            per_host_min_interval: Duration::from_millis(self.per_host_min_interval_ms),
            timeout: (self.timeout_secs > 0).then(|| Duration::from_secs(self.timeout_secs)),
            kill_grace: Duration::from_millis(self.kill_grace_ms),
            scrollback_lines: n(self.scrollback_lines),
            temp_dir: self
                .temp_dir
                .as_deref()
                .filter(|d| !d.trim().is_empty())
                .map(|d| crate::engine::scope_file::expand_home(d.trim())),
            ..hexe_core::jobs::JobsConfig::default()
        }
    }
}

fn max_concurrent<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    in_range(d, 1, 64)
}

fn per_host_concurrent<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    in_range(d, 1, 16)
}

fn per_host_min_interval_ms<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    in_range(d, 0, 3_600_000)
}

fn timeout_secs<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    in_range(d, 0, 604_800)
}

fn kill_grace_ms<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    in_range(d, 100, 60_000)
}

fn scrollback_lines<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    in_range(d, 100, 100_000)
}

/// Log level for hexe's own modules.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    /// Errors only.
    Error,
    /// Warnings and errors.
    Warn,
    /// The default.
    #[default]
    Info,
    /// Verbose.
    Debug,
    /// Very verbose.
    Trace,
}

impl LogLevel {
    /// The `tracing` filter directive for this level. Dependencies are
    /// capped at `info` so `debug`/`trace` stay about hexe.
    pub fn directive(self) -> &'static str {
        match self {
            LogLevel::Error => "error",
            LogLevel::Warn => "warn",
            LogLevel::Info => "info",
            LogLevel::Debug => "info,hexe=debug,hexe_core=debug",
            LogLevel::Trace => "info,hexe=trace,hexe_core=trace",
        }
    }
}

/// `[logging]`
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct LoggingConfig {
    /// Level for hexe's modules.
    pub level: LogLevel,
}

/// What hexe opens when started without `--project` or `--temp`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StartupMode {
    /// Ask: recent projects, a path, a new project or a temporary one.
    #[default]
    Prompt,
    /// A new temporary project (deleted on quit unless saved).
    Temporary,
    /// The project opened last, else `default`.
    Last,
}

/// `[startup]`
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct StartupConfig {
    /// What to open.
    pub mode: StartupMode,
    /// The first-run walkthrough's authorized-use statement was
    /// acknowledged (J3): it is not shown at start any more.
    pub walkthrough_seen: bool,
    /// The first start's "Your terminal" step was answered or skipped (Q9):
    /// it is not shown again (`terminal.choose` reopens it).
    pub terminal_seen: bool,
    /// The first start's "Your setup" card was answered or closed
    /// (FIRSTRUN): it is not shown again (`setup.open` reopens it).
    pub setup_seen: bool,
}

/// Which Oracle (OAST) backend to use.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OracleBackend {
    /// Oracle off (the default: no server sees anything).
    #[default]
    None,
    /// An interactsh server (public or self-hosted), at `server_url`.
    Interactsh,
    /// Your own `hexe-oracle` server (K3), its API at `server_url`
    /// (`https://<domain>`); `token` is its access token.
    #[serde(rename = "hexe-oracle", alias = "hexe_oracle")]
    HexeOracle,
}

/// `[oracle]` (K4; the settings UI is K7). Read at startup.
#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct OracleConfig {
    /// The backend: a built-in one or a plugin's provider (PC7).
    #[serde(deserialize_with = "oracle_sel")]
    pub backend: OracleSel,
    /// Server URL (`https://oast.example`); required for interactsh and
    /// hexe-oracle.
    pub server_url: Option<String>,
    /// `Authorization` value for token-protected servers.
    pub token: Option<String>,
    /// The DNS name payloads are minted under when the hexe-oracle API is
    /// reached under another host or port than the server's `domain`
    /// (QA-3066). `None`: the server URL's host. The loader keeps only a
    /// valid, lower-cased name ([`normalize_payload_domain`]).
    pub payload_domain: Option<String>,
    /// Seconds between polls (1..=3600).
    #[serde(deserialize_with = "poll_interval_secs")]
    pub poll_interval_secs: u64,
    /// Skip TLS certificate checks (self-hosted servers with a self-signed
    /// certificate; K7 warns about it).
    pub accept_invalid_certs: bool,
}

impl Default for OracleConfig {
    fn default() -> Self {
        Self {
            backend: OracleSel::Builtin(OracleBackend::None),
            server_url: None,
            token: None,
            payload_domain: None,
            poll_interval_secs: 5,
            accept_invalid_certs: false,
        }
    }
}

impl std::fmt::Debug for OracleConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OracleConfig")
            .field("backend", &self.backend)
            .field("server_url", &self.server_url)
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .field("payload_domain", &self.payload_domain)
            .field("poll_interval_secs", &self.poll_interval_secs)
            .field("accept_invalid_certs", &self.accept_invalid_certs)
            .finish()
    }
}

/// `[oracle] payload_domain` (QA-3066) as the client uses it: trimmed,
/// one trailing dot dropped, lower-cased. `Err` says why `value` is no DNS
/// name (a scheme, path or port, an IP address, a bad label); never panics
/// on any input.
pub fn normalize_payload_domain(value: &str) -> Result<String, String> {
    let name = value.trim();
    if name.contains("://") {
        return Err("no scheme, only a DNS name".to_owned());
    }
    if name.contains('/') {
        return Err("no path, only a DNS name".to_owned());
    }
    if name.contains(':') || name.contains('[') {
        return Err("no port, only a DNS name".to_owned());
    }
    let name = name.strip_suffix('.').unwrap_or(name).to_ascii_lowercase();
    if name.is_empty() {
        return Err("empty".to_owned());
    }
    if name.len() > 253 {
        return Err("longer than 253 characters".to_owned());
    }
    if name.parse::<std::net::Ipv4Addr>().is_ok() {
        return Err("an IP address, not a DNS name".to_owned());
    }
    for label in name.split('.') {
        let ok = (1..=63).contains(&label.len())
            && label
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && !label.starts_with('-')
            && !label.ends_with('-');
        if !ok {
            return Err("not a DNS name (a-z, 0-9, inner `-`; punycode)".to_owned());
        }
    }
    Ok(name)
}

/// `[oracle] backend`: a built-in backend, or `plugin:<id>/<name>`, a
/// plugin's Oracle provider (PC7, design §6.9).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OracleSel {
    /// `none`, `interactsh` or `hexe-oracle`.
    Builtin(OracleBackend),
    /// A plugin's provider.
    Plugin {
        /// The plugin id.
        plugin: String,
        /// The provider's name.
        name: String,
    },
}

impl Default for OracleSel {
    fn default() -> Self {
        Self::Builtin(OracleBackend::None)
    }
}

impl PartialEq<OracleBackend> for OracleSel {
    fn eq(&self, other: &OracleBackend) -> bool {
        *self == Self::Builtin(*other)
    }
}

impl OracleSel {
    /// The prefix of a plugin provider's value.
    pub const PLUGIN_PREFIX: &'static str = "plugin:";

    /// Reads `plugin:<id>/<name>`; `None` for anything else.
    pub fn parse_plugin(value: &str) -> Option<Self> {
        let rest = value.strip_prefix(Self::PLUGIN_PREFIX)?;
        let (plugin, name) = rest.rsplit_once('/')?;
        let id_ok = !plugin.is_empty()
            && plugin.len() <= 64
            && plugin
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b));
        (id_ok && hexe_core::plugin::manifest::valid_oracle_name(name)).then(|| Self::Plugin {
            plugin: plugin.to_owned(),
            name: name.to_owned(),
        })
    }

    /// True when Oracle is off.
    pub fn is_off(&self) -> bool {
        *self == OracleBackend::None
    }

    /// The plugin provider's id and name, when one is picked.
    pub fn plugin(&self) -> Option<(&str, &str)> {
        match self {
            Self::Plugin { plugin, name } => Some((plugin, name)),
            Self::Builtin(_) => None,
        }
    }
}

fn oracle_sel<'de, D: Deserializer<'de>>(d: D) -> Result<OracleSel, D::Error> {
    use serde::de::{Error as _, IntoDeserializer as _};
    let text = String::deserialize(d)?;
    if text.starts_with(OracleSel::PLUGIN_PREFIX) {
        return OracleSel::parse_plugin(&text).ok_or_else(|| {
            D::Error::custom(format!(
                "\"{text}\" is not plugin:<plugin id>/<provider name>"
            ))
        });
    }
    let de: serde::de::value::StringDeserializer<D::Error> = text.into_deserializer();
    OracleBackend::deserialize(de).map(OracleSel::Builtin)
}

fn poll_interval_secs<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    in_range(d, 1, 3600)
}

/// Which agent sends the operator must confirm (`[apprentice] confirm`,
/// QA-1342). The scope **cage is independent of this**: an out-of-scope send
/// is always dropped whatever this says — `confirm` only gates the human
/// approval of an *in-scope* send.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ApprenticeConfirm {
    /// Only state-changing (non-safe) sends confirm (the default, as today).
    #[default]
    Mutations,
    /// Every agent send is confirmed by the operator, safe methods too.
    All,
    /// No agent send is confirmed (the cage still drops out-of-scope sends).
    None,
}

/// `[apprentice]` (M10/M11, AP6): the local MCP agent's send policy (read at
/// startup) and the built-in model driver (applied at the next prompt). The
/// scope cage is never part of this — it always drops out-of-scope sends
/// regardless of `confirm`. No secret lives here: the API key is in the
/// keychain or `HEXE_APPRENTICE_API_KEY` ([`Self::secret_in_config`]).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ApprenticeConfig {
    /// Which agent sends need operator confirmation.
    pub confirm: ApprenticeConfirm,
    /// Hold every agent `run_check` for the operator, whatever the method
    /// (default true, QA-2354; `confirm = "none"` still never holds).
    pub confirm_checks: bool,
    /// Per-request send timeout in seconds (1..=600; default 30).
    #[serde(deserialize_with = "apprentice_timeout_secs")]
    pub timeout_secs: u64,
    /// The model endpoint, an OpenAI-compatible base URL (no default).
    pub endpoint: Option<String>,
    /// The model id (no default; required with `endpoint`).
    pub model: Option<String>,
    /// A non-loopback endpoint is allowed.
    pub allow_remote: bool,
    /// Plain `http` to a remote endpoint is allowed (with `allow_remote`).
    pub allow_remote_plaintext: bool,
    /// One PEM file of extra trust roots for an `https` endpoint.
    pub ca_file: Option<String>,
    /// Send an API key (keychain, else `HEXE_APPRENTICE_API_KEY`).
    pub use_api_key: bool,
    /// Answer time in seconds, excluding tool calls (10..=1800).
    pub answer_timeout_secs: u64,
    /// Idle seconds between stream bytes (5..=600).
    pub idle_timeout_secs: u64,
    /// Model requests per answer (1..=32).
    pub max_rounds: u64,
    /// Prose bytes per answer (4096..=262144).
    pub answer_bytes: u64,
    /// Bytes of one tool result given to the model (2048..=262144).
    pub tool_result_bytes: u64,
    /// Earlier exchanges in the context (0..=64).
    pub context_exchanges: u64,
    /// Context bytes per request (8192..=2097152).
    pub context_bytes: u64,
    /// Project memory (AP6 §14): `"off"`, `"on"` (default) or `"review"`.
    pub memory: ApprenticeMemory,
    /// `MEMORY.md` bytes sent with each prompt (0..=262144; default 8192).
    pub memory_context_bytes: u64,
    /// Open task threads at once (0..=8; default 2; 0 turns tasks off).
    pub max_tasks: u64,
    /// The live-traffic observer (AP6 §15; on by default, user decision 6;
    /// only runs with a model configured and memory not `off`).
    pub observe: bool,
    /// Longest wait between observer turns, seconds (60..=3600; default
    /// 300); 50 new requests make a turn due sooner.
    pub observe_interval_secs: u64,
    /// A remote model endpoint may observe (uploads traffic digests and
    /// memory; asks once per session too). Default false.
    pub observe_remote: bool,
    /// The Apprentice names Recast tabs on its own (AP6 §17; opt-in,
    /// default false; never a tab you named).
    pub name_recast_tabs: bool,
    /// An `api_key` or `token` key was written under `[apprentice]` (a load
    /// problem; its value is never kept or echoed, and the driver stays off).
    #[serde(skip)]
    pub secret_in_config: bool,
}

impl Default for ApprenticeConfig {
    fn default() -> Self {
        use crate::engine::apprentice as a;
        Self {
            confirm: ApprenticeConfirm::Mutations,
            confirm_checks: true,
            timeout_secs: 30,
            endpoint: None,
            model: None,
            allow_remote: false,
            allow_remote_plaintext: false,
            ca_file: None,
            use_api_key: false,
            answer_timeout_secs: a::ANSWER_TIMEOUT_SECS.default,
            idle_timeout_secs: a::IDLE_TIMEOUT_SECS.default,
            max_rounds: a::MAX_ROUNDS.default,
            answer_bytes: a::ANSWER_BYTES.default,
            tool_result_bytes: a::TOOL_RESULT_BYTES.default,
            context_exchanges: a::CONTEXT_EXCHANGES.default,
            context_bytes: a::CONTEXT_BYTES.default,
            memory: ApprenticeMemory::On,
            memory_context_bytes: a::MEMORY_CONTEXT_BYTES.default,
            max_tasks: a::MAX_TASKS.default,
            observe: true,
            observe_interval_secs: a::OBSERVE_INTERVAL_SECS.default,
            observe_remote: false,
            name_recast_tabs: false,
            secret_in_config: false,
        }
    }
}

/// `[apprentice] memory` (AP6 §14.5, user decision: `on` by default).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ApprenticeMemory {
    /// No memory tools, no memory block; files untouched.
    Off,
    /// The main thread writes; the operator reviews afterwards.
    #[default]
    On,
    /// Every write is a card the operator accepts first.
    Review,
}

impl ApprenticeMemory {
    /// The engine's mode.
    pub fn to_core(self) -> hexe_core::apprentice::MemoryMode {
        use hexe_core::apprentice::MemoryMode;
        match self {
            Self::Off => MemoryMode::Off,
            Self::On => MemoryMode::On,
            Self::Review => MemoryMode::Review,
        }
    }
}

/// `[browser] profile` (Q10): kept with the project or throwaway.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BrowserProfile {
    /// `<project>/browser/profile`, kept with the project.
    #[default]
    Project,
    /// A fresh profile per launch, removed when the browser closes.
    Throwaway,
}

/// `[browser]` (Q10, `docs/design/managed-browser.md` §14): HEXE's managed
/// browser. Global only (never read from `project.toml`, so a shared
/// project cannot change the command line); used by the next launch, and
/// `block_out_of_scope` changes a running one at once.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct BrowserConfig {
    /// `""` searches `PATH` (open-source builds first); a name on `PATH`
    /// or an absolute path.
    pub binary: String,
    /// Kept per project or throwaway.
    pub profile: BrowserProfile,
    /// Refuse sites outside the scope once it has an include rule (browser
    /// self-traffic is refused always). Off by default: an opt-in (user
    /// decision 2026-12-12, playtest B2).
    pub block_out_of_scope: bool,
    /// Flags appended to the command line; refused flags block the launch
    /// with the flag named.
    #[serde(deserialize_with = "browser_extra_flags")]
    pub extra_flags: Vec<String>,
    /// Feature names merged into the one `--disable-features`.
    #[serde(deserialize_with = "browser_extra_features")]
    pub extra_disable_features: Vec<String>,
    /// Load Hexglass, HEXE's own extension, and its bridge (on by default;
    /// `false` gives Q10's argv, `docs/design/hexglass.md` §4).
    pub extension: bool,
    /// `[browser.extensions]` (BX-E): the user's unpacked extension
    /// folders, `name = "/abs/path"`. A project turns them on by name; the
    /// loader checks names and paths, the launch the folders.
    #[serde(deserialize_with = "browser_extensions")]
    pub extensions: BTreeMap<String, String>,
}

impl Default for BrowserConfig {
    fn default() -> Self {
        Self {
            binary: String::new(),
            profile: BrowserProfile::Project,
            block_out_of_scope: false,
            extra_flags: Vec::new(),
            extra_disable_features: Vec::new(),
            extension: true,
            extensions: BTreeMap::new(),
        }
    }
}

impl BrowserConfig {
    /// The engine's settings.
    pub fn to_core(&self) -> hexe_core::browser::BrowserSettings {
        hexe_core::browser::BrowserSettings {
            binary: self.binary.clone(),
            profile: match self.profile {
                BrowserProfile::Project => hexe_core::browser::ProfileMode::Project,
                BrowserProfile::Throwaway => hexe_core::browser::ProfileMode::Throwaway,
            },
            block_out_of_scope: self.block_out_of_scope,
            extra_flags: self.extra_flags.clone(),
            extra_disable_features: self.extra_disable_features.clone(),
            extension: self.extension,
            user_extensions: self
                .extensions
                .iter()
                .map(|(k, v)| {
                    let p = crate::engine::scope_file::expand_home(v);
                    (k.clone(), p.to_string_lossy().into_owned())
                })
                .collect(),
        }
    }
}

/// Most `[browser.extensions]` entries.
pub const MAX_BROWSER_EXTENSIONS: usize = 64;

fn browser_extensions<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<BTreeMap<String, String>, D::Error> {
    let v = BTreeMap::<String, String>::deserialize(d)?;
    if v.len() > MAX_BROWSER_EXTENSIONS {
        return Err(serde::de::Error::custom(format!(
            "[browser.extensions]: more than {MAX_BROWSER_EXTENSIONS} entries"
        )));
    }
    for (name, path) in &v {
        if !hexe_core::browser::user_ext::valid_name(name) {
            return Err(serde::de::Error::custom(format!(
                "[browser.extensions] {name:?}: a name is 1-32 of letters, digits, - and _"
            )));
        }
        let absolute = std::path::Path::new(path).is_absolute() || path.starts_with("~/");
        if !absolute || path.chars().any(char::is_control) {
            return Err(serde::de::Error::custom(format!(
                "[browser.extensions] {name}: the folder must be an absolute path (or ~/…)"
            )));
        }
    }
    Ok(v)
}

fn browser_extra_flags<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let v = Vec::<String>::deserialize(d)?;
    hexe_core::browser::guard::check_extra_flags(&v).map_err(serde::de::Error::custom)?;
    Ok(v)
}

fn browser_extra_features<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let v = Vec::<String>::deserialize(d)?;
    hexe_core::browser::guard::check_extra_features(&v).map_err(serde::de::Error::custom)?;
    Ok(v)
}

/// Longest `[apprentice] model` (bytes).
pub const MAX_MODEL: usize = 128;

/// The text of a secret under `[apprentice]` (§7; the value never echoed).
pub const SECRET_IN_CONFIG: &str = "[apprentice] secrets do not belong in config.toml · set the API key in Settings or HEXE_APPRENTICE_API_KEY";

impl ApprenticeConfig {
    /// The budget values in `engine::apprentice::BUDGETS` order.
    pub fn budget_values(&self) -> [u64; 7] {
        [
            self.answer_timeout_secs,
            self.idle_timeout_secs,
            self.max_rounds,
            self.answer_bytes,
            self.tool_result_bytes,
            self.context_exchanges,
            self.context_bytes,
        ]
    }

    /// The parsed endpoint, if one is set and valid.
    pub fn parsed_endpoint(
        &self,
    ) -> Option<Result<hexe_core::apprentice::driver::endpoint::Endpoint, String>> {
        self.endpoint.as_deref().map(|e| {
            hexe_core::apprentice::driver::endpoint::Endpoint::parse(e.trim())
                .map_err(|e| e.to_string())
        })
    }

    /// Why `model` is not a usable model id, if it is not.
    fn model_problem(&self) -> Option<&'static str> {
        let m = self.model.as_deref()?;
        if m.trim().is_empty() {
            Some("is empty")
        } else if m.len() > MAX_MODEL {
            Some("is longer than 128 bytes")
        } else if m.chars().any(char::is_control) {
            Some("contains a control character")
        } else {
            None
        }
    }

    /// Whether the built-in model may be used at all (a valid endpoint and
    /// model, no secret in the file). Remote rules are the engine's.
    pub fn driver_usable(&self) -> bool {
        !self.secret_in_config
            && matches!(self.parsed_endpoint(), Some(Ok(_)))
            && self.model.is_some()
            && self.model_problem().is_none()
    }

    /// A quiet note while the built-in model is half set up (playtest #9):
    /// `needs a model` / `needs an endpoint`; `None` when neither or both
    /// are set. Never a warning, so either can be entered first.
    pub fn setup_note(&self) -> Option<&'static str> {
        match (self.endpoint.is_some(), self.model.is_some()) {
            (true, false) => Some("needs a model"),
            (false, true) => Some("needs an endpoint"),
            _ => None,
        }
    }

    /// The load problems of the driver keys (warnings; a bad value leaves
    /// the built-in model off, a budget out of range is clamped).
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        let endpoint = self.parsed_endpoint();
        if let Some(Err(e)) = &endpoint {
            out.push(format!(
                "[apprentice] endpoint: {e}; the built-in model stays off"
            ));
        }
        if let Some(why) = self.model_problem() {
            out.push(format!(
                "[apprentice] model {why}; the built-in model stays off"
            ));
        }
        // Playtest #9 (QA-2323): one of endpoint and model set without the
        // other is a step of setting it up, not a problem. A warning here
        // made Settings refuse whichever came first (a new loader warning
        // fails its dry run); [`Self::setup_note`] says it quietly instead.
        if let Some(Ok(ep)) = &endpoint {
            if !ep.class().is_loopback() && !self.allow_remote {
                out.push(format!(
                    "[apprentice] endpoint {} is not loopback; the built-in model is refused until allow_remote = true",
                    ep.label()
                ));
            } else if ep.is_remote_plaintext() && !self.allow_remote_plaintext {
                out.push(format!(
                    "[apprentice] endpoint {} is plain http to another machine; refused until allow_remote_plaintext = true (or use https)",
                    ep.label()
                ));
            }
        }
        let extra = [
            (
                crate::engine::apprentice::MEMORY_CONTEXT_BYTES,
                self.memory_context_bytes,
            ),
            (crate::engine::apprentice::MAX_TASKS, self.max_tasks),
            (
                crate::engine::apprentice::OBSERVE_INTERVAL_SECS,
                self.observe_interval_secs,
            ),
        ];
        for (b, v) in crate::engine::apprentice::BUDGETS
            .iter()
            .copied()
            .zip(self.budget_values())
            .chain(extra)
        {
            if b.clamp(v) != v {
                out.push(format!(
                    "[apprentice] {} {v} is out of range {}..={}; using {}",
                    b.key,
                    b.min,
                    b.max,
                    b.clamp(v)
                ));
            }
        }
        out
    }
}

/// `[tutorial]` (Q6, `docs/ux/tour.md` §3.3, §16): only the mode lives in
/// the config; progress is the state directory's `tutorial.toml`.
/// Hot-reloaded.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct TutorialConfig {
    /// `"full"`, `"tips"` or `"off"`; unset until the first-start question
    /// (Q8) answers it, and then read as `tips`, as is an unknown value
    /// (with a warning).
    pub mode: Option<String>,
}

impl TutorialConfig {
    /// The mode in effect.
    pub fn mode(&self) -> crate::tutorial::Mode {
        self.mode
            .as_deref()
            .and_then(crate::tutorial::Mode::parse)
            .unwrap_or_default()
    }
}

/// `[a11y]` (ST4, `docs/arch/semantic-tree.md` §11): the window's semantic
/// tree published to AT-SPI. Needs a build with the `a11y` feature; off by
/// default, and nothing contacts D-Bus while it is off. Hot-reloaded.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct A11yConfig {
    /// Publish the tree to local assistive technology (screen readers).
    pub enabled: bool,
}

/// `[launch]`: which terminal `hexe launch` opens. Read by `hexe launch`
/// before anything else starts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct LaunchConfig {
    /// `"auto"` (unset) or a terminal id (`kitty`, `wezterm`, `ghostty`);
    /// anything else is a warning and means auto.
    pub terminal: Option<String>,
}

impl LaunchConfig {
    /// The choice in effect: `None` is auto (also for an unknown value).
    pub fn terminal(&self) -> Option<crate::launch::Terminal> {
        self.terminal
            .as_deref()
            .and_then(crate::launch::TerminalSetting::parse)
            .and_then(crate::launch::TerminalSetting::fixed)
    }
}

/// `[scanner]`: the Scanner's check policy. Read at startup.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ScannerConfig {
    /// Offer and run checks that send requests (FIRSTRUN). Off, HEXE offers
    /// and starts no active check anywhere. A missing key means on (as
    /// before 0.4.2); the first-start card writes `false` for a new user.
    pub active_checks: bool,
    /// Offer and run checks whose class is `intrusive` (they change state on
    /// the target or can lock an account). Off by default; needs
    /// `active_checks`.
    pub intrusive_checks: bool,
    /// Run the passive checks over recorded, in-scope traffic, and
    /// `referer-leakage` also over requests an in-scope page made to a host
    /// out of scope (zero requests). On by default.
    pub passive: bool,
    /// Origins the project trusts: `cors-reflected-origin` stays quiet when
    /// the reflected origin is one of them (`https://partner.test`).
    pub trusted_origins: Vec<String>,
}

impl Default for ScannerConfig {
    fn default() -> Self {
        Self {
            active_checks: true,
            intrusive_checks: false,
            passive: true,
            trusted_origins: Vec::new(),
        }
    }
}

/// `[transmutations]` (TX-T10): what recipes that run unattended may use.
/// Applied to the engine's operation registry when the engine starts and
/// on every reload; never readable from a recipe, a check or a share
/// string.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct TransmutationsConfig {
    /// Plugin operations may be built where a recipe runs per payload or as
    /// the Apprentice's sample, with 250 ms of plugin time per run. Off by
    /// default: there they are refused.
    pub plugin_ops_outside_workbench: bool,
    /// The master switch of process steps (`shell`, `python`; PT-L3.3,
    /// decision 4: on, since every new command is confirmed anyway). Only
    /// `config.toml` sets it, never a project or a recipe.
    pub process_steps: bool,
    /// The operations the Transmuter lists first, by id, in this order. An
    /// id no operation has (a plugin that is not loaded) is skipped.
    pub favourites: Vec<String>,
    /// `[transmutations.python]` (PT-L2.2).
    pub python: PythonStepsConfig,
}

/// The favourites a new install starts with: what turns up in tokens,
/// parameters and cookies, decodes before encodes.
const DEFAULT_FAVOURITES: [&str; 12] = [
    "url-decode",
    "base64-decode",
    "hex-decode",
    "html-decode",
    "jwt-decode",
    "json-beautify",
    "gzip-decode",
    "url-encode",
    "base64-encode",
    "hex-encode",
    "find-replace",
    "sha256",
];

impl Default for TransmutationsConfig {
    fn default() -> Self {
        Self {
            plugin_ops_outside_workbench: false,
            process_steps: true,
            favourites: DEFAULT_FAVOURITES.map(str::to_owned).to_vec(),
            python: PythonStepsConfig::default(),
        }
    }
}

/// `[transmutations.python]` (PT-L2.2): the interpreter python steps run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct PythonStepsConfig {
    /// The python 3 to run (a path, or a name on `PATH`; a virtual
    /// environment's interpreter to use its packages). Empty: the first
    /// `python3` on `PATH`, else a `python` that is version 3 (Windows:
    /// `py -3`).
    pub interpreter: String,
}

fn apprentice_timeout_secs<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    in_range(d, 1, 600)
}

/// Where copies go (E2; see `crate::clipboard`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClipboardBackend {
    /// OSC 52 through the terminal, plus the native clipboard when hexe
    /// runs on a local desktop (not over SSH).
    #[default]
    Auto,
    /// OSC 52 only: the terminal sets the clipboard, also over SSH.
    Osc52,
    /// The native (X11, macOS, Windows) clipboard only.
    Native,
    /// hexe's own clipboard only; nothing leaves the process.
    Internal,
}

/// `[clipboard]`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ClipboardConfig {
    /// The write path.
    pub backend: ClipboardBackend,
    /// Largest OSC 52 escape sequence sent (base64 grows text by a third);
    /// bigger copies stay in hexe, with a warning (1024..=10485760).
    #[serde(deserialize_with = "osc52_max_bytes")]
    pub osc52_max_bytes: usize,
}

impl Default for ClipboardConfig {
    fn default() -> Self {
        Self {
            backend: ClipboardBackend::Auto,
            osc52_max_bytes: 100_000,
        }
    }
}

fn osc52_max_bytes<'de, D: Deserializer<'de>>(d: D) -> Result<usize, D::Error> {
    let v = in_range(d, 1024, 10 * 1024 * 1024)?;
    usize::try_from(v).map_err(serde::de::Error::custom)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_directives_parse() {
        for l in [
            LogLevel::Error,
            LogLevel::Warn,
            LogLevel::Info,
            LogLevel::Debug,
            LogLevel::Trace,
        ] {
            assert!(
                tracing_subscriber::EnvFilter::try_new(l.directive()).is_ok(),
                "{l:?}"
            );
        }
    }

    #[test]
    fn key_labels_accepts_full_alias() {
        let ui: UiConfig = toml::from_str("key_labels = \"full\"").unwrap();
        assert_eq!(ui.key_labels, KeyLabels::Physical);
        let ui: UiConfig = toml::from_str("key_labels = \"produced\"").unwrap();
        assert_eq!(ui.key_labels, KeyLabels::Produced);
    }

    #[test]
    fn apprentice_section_parses_and_defaults() {
        // Defaults match M11 behaviour: confirm mutations only, 30 s timeout.
        let d = ApprenticeConfig::default();
        assert_eq!(d.confirm, ApprenticeConfirm::Mutations);
        assert_eq!(d.timeout_secs, 30);
        let c: ApprenticeConfig = toml::from_str("confirm = \"all\"\ntimeout_secs = 120").unwrap();
        assert_eq!(c.confirm, ApprenticeConfirm::All);
        assert_eq!(c.timeout_secs, 120);
        assert_eq!(
            toml::from_str::<ApprenticeConfig>("confirm = \"none\"")
                .unwrap()
                .confirm,
            ApprenticeConfirm::None
        );
        // Out-of-range timeout and an unknown confirm value are rejected.
        assert!(toml::from_str::<ApprenticeConfig>("timeout_secs = 0").is_err());
        assert!(toml::from_str::<ApprenticeConfig>("timeout_secs = 601").is_err());
        assert!(toml::from_str::<ApprenticeConfig>("confirm = \"sometimes\"").is_err());
    }

    #[test]
    fn oracle_section_parses() {
        let c: OracleConfig = toml::from_str(
            "backend = \"interactsh\"\nserver_url = \"https://oast.example\"\n\
             token = \"s3cret\"\npoll_interval_secs = 10",
        )
        .unwrap();
        assert_eq!(c.backend, OracleBackend::Interactsh);
        assert_eq!(c.server_url.as_deref(), Some("https://oast.example"));
        assert_eq!(c.token.as_deref(), Some("s3cret"));
        assert_eq!(c.poll_interval_secs, 10);
        assert!(!c.accept_invalid_certs);
        let k: OracleConfig = toml::from_str("accept_invalid_certs = true").unwrap();
        assert!(k.accept_invalid_certs);
        assert!(!format!("{c:?}").contains("s3cret"), "token redacted");
        // K3: hexe's own server, either spelling.
        for spelling in ["hexe-oracle", "hexe_oracle"] {
            let h: OracleConfig = toml::from_str(&format!(
                "backend = \"{spelling}\"\nserver_url = \"https://oast.example\""
            ))
            .unwrap();
            assert_eq!(h.backend, OracleBackend::HexeOracle, "{spelling}");
        }
        let d: OracleConfig = toml::from_str("").unwrap();
        assert_eq!(d, OracleConfig::default());
        assert_eq!(d.backend, OracleBackend::None);
        assert_eq!(d.poll_interval_secs, 5);
        for bad in [
            "poll_interval_secs = 0",
            "poll_interval_secs = 3601",
            "backend = \"bogus\"",
        ] {
            assert!(toml::from_str::<OracleConfig>(bad).is_err(), "{bad}");
        }
        let s: Settings = toml::from_str("[oracle]\nbackend = \"interactsh\"").unwrap();
        assert_eq!(s.oracle.backend, OracleBackend::Interactsh);
        assert_eq!(s.oracle.poll_interval_secs, 5);
    }

    #[test]
    fn clipboard_section_parses() {
        let c: ClipboardConfig = toml::from_str("").unwrap();
        assert_eq!(c, ClipboardConfig::default());
        assert_eq!(c.backend, ClipboardBackend::Auto);
        for (text, want) in [
            ("auto", ClipboardBackend::Auto),
            ("osc52", ClipboardBackend::Osc52),
            ("native", ClipboardBackend::Native),
            ("internal", ClipboardBackend::Internal),
        ] {
            let c: ClipboardConfig = toml::from_str(&format!("backend = \"{text}\"")).unwrap();
            assert_eq!(c.backend, want);
        }
        let c: ClipboardConfig = toml::from_str("osc52_max_bytes = 2048").unwrap();
        assert_eq!(c.osc52_max_bytes, 2048);
        for bad in [
            "backend = \"x11\"",
            "osc52_max_bytes = 10",
            "osc52_max_bytes = 99999999",
        ] {
            assert!(toml::from_str::<ClipboardConfig>(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn ranges_enforced() {
        assert!(toml::from_str::<MouseConfig>("scroll_lines = 0").is_err());
        assert!(toml::from_str::<MouseConfig>("scroll_lines = -1").is_err());
        assert!(toml::from_str::<MouseConfig>("double_click_ms = 5000").is_err());
        let m: Result<MouseConfig, _> = toml::from_str("scroll_lines = 100");
        assert_eq!(m.map(|m| m.scroll_lines).ok(), Some(100));
        assert!(MouseConfig::default().hover);
        let m: Result<MouseConfig, _> = toml::from_str("hover = false");
        assert_eq!(m.map(|m| m.hover).ok(), Some(false));
        assert!(toml::from_str::<MouseConfig>("hover = \"yes\"").is_err());
    }

    /// PC7: `plugin:<id>/<name>` is a plugin's provider; a malformed one
    /// is refused, and the built-in values read as before.
    #[test]
    fn a_plugin_backend_parses_and_a_bad_one_is_refused() {
        let read = |v: &str| {
            toml::from_str::<OracleConfig>(&format!("backend = \"{v}\""))
                .map(|c| c.backend)
                .map_err(|e| e.to_string())
        };
        assert_eq!(
            read("plugin:acme.oast/acme").unwrap(),
            OracleSel::Plugin {
                plugin: "acme.oast".into(),
                name: "acme".into()
            }
        );
        for bad in [
            "plugin:",
            "plugin:acme",
            "plugin:Acme/x",
            "plugin:a/Bad Name",
            "plugin:a/",
        ] {
            let e = read(bad).unwrap_err();
            assert!(
                e.contains("is not plugin:<plugin id>/<provider name>"),
                "{bad}: {e}"
            );
        }
        assert_eq!(read("hexe_oracle").unwrap(), OracleBackend::HexeOracle);
        assert!(read("nope").unwrap_err().contains("unknown variant"));
    }
}
