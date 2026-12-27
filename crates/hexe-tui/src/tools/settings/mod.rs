//! Settings (J5, `docs/ux/settings.md`): an editor for `config.toml`.
//!
//! Two panes, Sections and Settings (one deck slot below 80 columns). The
//! rows come from the schema ([`crate::config::schema`]); the values from
//! the text of `config.toml` as last loaded ([`model::FileView`]) over the
//! embedded defaults. Every committed change is one write (§6.1): a
//! toggle, a chip, `Enter` in an input, a reset, or a debounced run of
//! steps. A write goes through [`SettingsApi::save`] (the engine's one
//! config write queue, off the UI thread), which checks the key still holds
//! what this tool saw (`expect`), dry-runs the loader and writes
//! atomically; then this tool asks for a reload ([`SettingsApi::reload`])
//! rather than waiting for the watcher. The live check while typing runs
//! the same dry run on the text in memory ([`crate::config::edit::check_candidate_file`]),
//! so its messages are the loader's.
//!
//! Values that weaken a security property ask first (§5.4); secrets are
//! masked and shown for 30 s on request (§4.8); `Ctrl+Z` undoes the last
//! write of this session through the same pipeline (§6.5). A reload that
//! failed makes the pane show the last good config with the problem
//! (§8): read-only when the file does not parse, otherwise the broken row
//! can be fixed or removed in place.
//!
//! Settings › Keymap is the keymap editor (J2, [`keys`]): it edits
//! `keymap.toml` through the same writes, undo and reload.

pub mod actions;
mod api_key;
pub mod browser_ext;
pub mod browser_ext_actions;
pub mod keys;
mod keys_render;
mod keys_ui;
pub mod model;
mod model_setup;
pub mod plugin;
mod plugin_render;
mod render;
pub mod rules;
pub mod rules_actions;
mod rules_form;
mod rules_ui;
#[cfg(test)]
mod tests;
pub(crate) mod tree;
mod upstream;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ratatui::layout::{Position, Rect};

use self::actions::{ButtonId, SettingsCmd};
use self::model::{FileView, Problem, Row, Val};
use super::{
    deck, hint_field_enter, AppRequest, Handled, Hint, PaneSet, PaneSpec, Split, ToolCx, ToolId,
    ToolView, STACK_BELOW,
};
use crate::action::{Action, MouseAt};
use crate::config::edit::{ConfigFile, EditOp, EditValue, RestoreLine, SaveError, SettingsEdit};
use crate::config::schema::{self, Guard, Kind, SectionId, Setting};
use crate::config::{Config, ConfigError};
use crate::dialog::{Button, Dialog, DialogId, Questions};
use crate::engine::{EngineHandle, EngineNotice, PathKind, RequestId};
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::chord::Key;
use crate::keymap::{Context, KeyChord, Mods};
use crate::menu::{Entry, Item, Menu, MenuTarget};
use crate::toast::ToastLevel;
use crate::tools::recast::input::{InputOutcome, LineInput};
use crate::tools::tab::TabId;
use crate::tools::target::scope::CompletionNote;
use crate::tools::RenderCx;

/// The Sections pane.
pub const SECTIONS: usize = 0;
/// The Settings (fields) pane.
pub const FIELDS: usize = 1;

/// A run of steps on one key is written this long after the last step.
pub const STEP_DEBOUNCE: Duration = Duration::from_millis(300);
/// The live loader dry-run while typing a value runs this long after the
/// last keystroke (QA-173): the dry run re-parses the whole config, so
/// running it per key made a fast burst crawl. The typed text itself shows
/// at once; only its inline validation waits for typing to settle.
pub const LIVE_DEBOUNCE: Duration = Duration::from_millis(150);
/// A revealed secret hides again after this.
pub const REVEAL_FOR: Duration = Duration::from_secs(30);
/// Undo entries kept (the session's last changes).
pub const UNDO_DEPTH: usize = 50;

const PANES: &[PaneSpec] = &[
    PaneSpec {
        title: "Sections",
        context: Context::SettingsSections,
        empty: &[],
        hints: &[],
    },
    PaneSpec {
        title: "Settings",
        context: Context::SettingsFields,
        empty: &[],
        hints: &[],
    },
];

const HINTS_SECTIONS: &[Hint] = &[Hint::with_key(Action::Confirm, "open", "enter")];
const HINTS_BOOL: &[Hint] = &[
    Hint::new(Action::Settings(SettingsCmd::Toggle), "toggle"),
    Hint::new(Action::Settings(SettingsCmd::Reset), "reset"),
    Hint::new(Action::Settings(SettingsCmd::Undo), "undo"),
];
const HINTS_ENUM: &[Hint] = &[
    Hint::with_key(Action::Settings(SettingsCmd::NextValue), "next", "right"),
    Hint::with_key(Action::Settings(SettingsCmd::PrevValue), "prev", "left"),
    Hint::new(Action::Settings(SettingsCmd::Edit), "values"),
    Hint::new(Action::Settings(SettingsCmd::Reset), "reset"),
];
const HINTS_NUMBER: &[Hint] = &[
    Hint::with_key(Action::Settings(SettingsCmd::NextValue), "more", "right"),
    Hint::with_key(Action::Settings(SettingsCmd::PrevValue), "less", "left"),
    Hint::new(Action::Settings(SettingsCmd::Edit), "edit"),
    Hint::new(Action::Settings(SettingsCmd::Reset), "reset"),
];
const HINTS_TEXT: &[Hint] = &[
    Hint::new(Action::Settings(SettingsCmd::Edit), "edit"),
    Hint::new(Action::Settings(SettingsCmd::Reset), "reset"),
];
const HINTS_SECRET: &[Hint] = &[
    Hint::new(Action::Settings(SettingsCmd::Reveal), "show"),
    Hint::new(Action::Settings(SettingsCmd::Edit), "edit"),
    Hint::new(Action::Settings(SettingsCmd::Reset), "reset"),
];
/// A shown secret: the reveal key now hides it (F-KA-11, the same word as
/// the row's `v hide`).
const HINTS_SECRET_SHOWN: &[Hint] = &[
    Hint::new(Action::Settings(SettingsCmd::Reveal), "hide"),
    Hint::new(Action::Settings(SettingsCmd::Edit), "edit"),
    Hint::new(Action::Settings(SettingsCmd::Reset), "reset"),
];
const HINTS_UNKNOWN: &[Hint] = &[Hint::new(Action::Settings(SettingsCmd::Reset), "remove")];
const HINTS_WORDLIST: &[Hint] = &[
    Hint::new(Action::Settings(SettingsCmd::Edit), "edit"),
    Hint::new(Action::Settings(SettingsCmd::Reset), "remove"),
];
const HINTS_BUTTON: &[Hint] = &[Hint::new(Action::Settings(SettingsCmd::Edit), "run")];
/// An extension row (BX-E): on/off for the project, its folder, remove.
const HINTS_EXTENSION: &[Hint] = &[
    Hint::new(Action::Settings(SettingsCmd::Toggle), "on/off"),
    Hint::new(Action::Settings(SettingsCmd::Edit), "folder"),
    Hint::new(Action::Settings(SettingsCmd::Reset), "remove"),
];
/// A tip's box in Settings › Tutorial (Q8).
/// The setting search (Q8): Enter keeps the found row, Esc goes back.
const HINTS_FIND: &[Hint] = &[
    hint_field_enter("keep"),
    Hint::with_key(Action::Cancel, "back", "esc"),
];
const HINTS_TIP: &[Hint] = &[Hint::new(
    Action::Settings(SettingsCmd::Toggle),
    "show or hide",
)];
/// The API key row (AP6): set it (a masked field) or remove it.
const HINTS_API_KEY: &[Hint] = &[
    Hint::new(Action::Settings(SettingsCmd::Edit), "set"),
    Hint::new(Action::Settings(SettingsCmd::Reset), "remove"),
];
/// An upstream proxy rule: one line, and its place counts.
const HINTS_UPSTREAM_RULE: &[Hint] = &[
    Hint::new(Action::Settings(SettingsCmd::Edit), "edit"),
    Hint::new(Action::Settings(SettingsCmd::MoveUp), "up"),
    Hint::new(Action::Settings(SettingsCmd::MoveDown), "down"),
    Hint::new(Action::Settings(SettingsCmd::Reset), "remove"),
];
/// A Problems row: Enter goes to the setting (UX §16.2: not a button).
const HINTS_PROBLEM: &[Hint] = &[Hint::new(Action::Settings(SettingsCmd::Edit), "go to")];
const HINTS_READ_ONLY: &[Hint] = &[Hint::new(Action::Settings(SettingsCmd::OpenFile), "path")];
const HINTS_INPUT: &[Hint] = &[
    hint_field_enter("save"),
    Hint::with_key(Action::Cancel, "cancel", "esc"),
];
const HINTS_CONFLICT: &[Hint] = &[
    hint_field_enter("overwrite"),
    Hint::with_key(Action::Cancel, "keep theirs", "esc"),
];
/// Keymap editor: a binding row.
const HINTS_BINDING: &[Hint] = &[
    Hint::new(Action::Settings(SettingsCmd::Edit), "change"),
    Hint::new(Action::Settings(SettingsCmd::Reset), "remove"),
    Hint::new(Action::Search, "search"),
    Hint::with_key(
        Action::Settings(SettingsCmd::NextValue),
        "next key",
        "right",
    ),
];
/// Keymap editor: the context row.
const HINTS_KEY_CONTEXT: &[Hint] = &[
    Hint::with_key(Action::Settings(SettingsCmd::NextValue), "next", "right"),
    Hint::with_key(Action::Settings(SettingsCmd::PrevValue), "prev", "left"),
    Hint::new(Action::Settings(SettingsCmd::Edit), "contexts"),
    Hint::new(Action::Search, "search"),
];
/// Keymap editor: the search row.
const HINTS_KEY_SEARCH: &[Hint] = &[
    Hint::new(Action::Settings(SettingsCmd::Edit), "search"),
    Hint::with_key(Action::Cancel, "clear", "esc"),
];
/// Keymap editor: waiting for the key.
const HINTS_CAPTURE: &[Hint] = &[Hint::with_key(Action::Cancel, "cancel", "esc")];
/// Keymap editor: the captured key shown.
const HINTS_REVIEW: &[Hint] = &[
    hint_field_enter("choose"),
    Hint::with_key(Action::Settings(SettingsCmd::NextValue), "next", "right"),
    Hint::with_key(Action::Cancel, "cancel", "esc"),
];

/// True for `[oracle] backend`, the row that lists plugin providers (PC7).
pub(crate) fn is_oracle_backend(s: &Setting) -> bool {
    s.path == ["oracle"] && s.key == "backend"
}

/// The value a plugin provider row shows, when `value` names one
/// (`plugin:<id>/<name>`): its title when registered, else the id and
/// whether it is loaded (PC7).
pub(crate) fn provider_label(
    providers: &[hexe_core::plugin::OracleProviderInfo],
    value: &str,
) -> Option<(String, bool)> {
    let crate::config::OracleSel::Plugin { plugin, name } =
        crate::config::OracleSel::parse_plugin(value)?
    else {
        return None;
    };
    Some(
        match providers
            .iter()
            .find(|p| p.plugin_id == plugin && p.name == name)
        {
            Some(p) => (
                format!("◇ {}", crate::ui::escape::escaped_text(&p.title)),
                true,
            ),
            None => (format!("◇ {plugin} · unavailable"), false),
        },
    )
}

/// The engine calls Settings makes (a fake in tests).
pub trait SettingsApi {
    /// Queues a write; answered by [`EngineNotice::SettingsSaved`].
    fn save(&self, dir: PathBuf, edit: SettingsEdit) -> RequestId;
    /// Reads and loads the files; answered by [`EngineNotice::ConfigLoaded`].
    fn reload(&self, dir: PathBuf) -> RequestId;
    /// Looks at a path; answered by [`EngineNotice::PathStat`].
    fn stat(&self, path: String) -> RequestId;
    /// Completes a typed path off the UI thread (K4: `~` kept, bounded);
    /// answered by [`EngineNotice::Assets`] with
    /// [`crate::engine::assets::AssetsReply::Completed`]. `None`: no engine to ask.
    fn complete_path(&self, _typed: String) -> Option<RequestId> {
        None
    }
    /// Stores (`Some`) or removes (`None`) the built-in model's API key in
    /// the keychain (AP6); answered by `ApprenticeNotice::ApiKeySaved`.
    /// `None`: no engine to ask.
    fn set_api_key(&self, _key: Option<hexe_core::creds::Secret>) -> Option<RequestId> {
        None
    }
    /// Where the API key comes from (never the key).
    fn api_key(&self) -> Option<crate::engine::apprentice::KeyView> {
        None
    }
    /// Lists the models of `cfg`'s endpoint (Test connection, playtest
    /// #9); answered by `ApprenticeNotice::ModelsProbed`. `None`: no
    /// engine to ask.
    fn test_model(&self, _cfg: crate::engine::apprentice::DriverConfig) -> Option<RequestId> {
        None
    }
    /// The upstream proxies with a user name and what is known about their
    /// passwords (never a password). `None`: no engine to ask.
    fn upstream_passwords(&self) -> Option<Vec<crate::engine::upstream::PasswordView>> {
        None
    }
    /// Stores (`Some`) or removes (`None`) an upstream proxy's password in
    /// the keychain; answered by [`EngineNotice::Upstream`].
    fn set_upstream_password(
        &self,
        _proxy: &hexe_core::net::upstream::ProxyAddr,
        _password: Option<hexe_core::creds::Secret>,
    ) -> Option<RequestId> {
        None
    }
    /// Connects to every upstream proxy and nothing else; answered by
    /// [`EngineNotice::Upstream`]. False: there is none.
    fn test_upstream(&self) -> bool {
        false
    }
    /// The Oracle providers plugins registered (PC7; a registry read).
    fn oracle_providers(&self) -> Vec<hexe_core::plugin::OracleProviderInfo> {
        Vec::new()
    }
    /// Stores (`Some`) or removes (`None`) a plugin's secret in the
    /// keychain (PC2); answered by [`EngineNotice::PluginSecretSaved`].
    /// `None`: no engine to ask.
    fn set_plugin_secret(
        &self,
        _key: String,
        _field: String,
        _value: Option<hexe_core::creds::Secret>,
    ) -> Option<RequestId> {
        None
    }
    /// Reads a plugin's secret for the reveal (PC2); answered by
    /// [`EngineNotice::PluginSecret`].
    fn reveal_plugin_secret(&self, _key: String, _field: String) -> Option<RequestId> {
        None
    }
    /// The proxy's match-and-replace rules (MR; a sync read). `None`: no
    /// engine to ask.
    fn proxy_rules(&self) -> Option<rules::RulesView> {
        None
    }
    /// Writes a rule change to `origin`'s `hooks.toml` (MR); the reload
    /// follows as [`EngineNotice::HooksChanged`]. `Err`: why not now.
    fn rule_edit(
        &self,
        _origin: hexe_core::hooks::HookOrigin,
        _edit: crate::engine::user_hooks::RuleEdit,
    ) -> Result<(), String> {
        Err("the engine is not running".to_owned())
    }
    /// Pauses (or resumes) every proxy rule for this session (MR).
    fn rules_set_paused(&self, _paused: bool) {}
    /// Inspects the browser extension list `catalogue` for the open
    /// project (BX-E); answered by [`EngineNotice::BrowserExtensions`].
    fn browser_ext_inspect(&self, _catalogue: Vec<(String, String)>) {}
    /// Turns extension `name` on or off for the project (BX-E); answered
    /// by [`EngineNotice::BrowserExtensions`].
    fn browser_ext_set(&self, _catalogue: Vec<(String, String)>, _name: String, _on: bool) {}
    /// Allows `items` (name, fingerprint) on this machine (BX-E).
    fn browser_ext_allow(&self, _catalogue: Vec<(String, String)>, _items: Vec<(String, String)>) {}
    /// The project's proxy rules waiting for consent (MR review).
    fn rules_waiting(&self) -> Vec<hexe_core::hooks::rules::WaitingRule> {
        Vec::new()
    }
    /// Allows the project's proxy rules `rules` (id, fingerprint) on this
    /// machine; the reload follows as [`EngineNotice::HooksChanged`].
    fn rules_allow(&self, _rules: Vec<(String, String)>) {}
    /// Turns rule `id` of `origin`'s file on or off (MR): at once, the
    /// file follows. `Err`: why not.
    fn rule_set_enabled(
        &self,
        _origin: hexe_core::hooks::HookOrigin,
        _id: &str,
        _on: bool,
    ) -> Result<(), String> {
        Err("the engine is not running".to_owned())
    }
}

impl SettingsApi for EngineHandle {
    fn upstream_passwords(&self) -> Option<Vec<crate::engine::upstream::PasswordView>> {
        Some(EngineHandle::upstream_passwords(self))
    }

    fn set_upstream_password(
        &self,
        proxy: &hexe_core::net::upstream::ProxyAddr,
        password: Option<hexe_core::creds::Secret>,
    ) -> Option<RequestId> {
        Some(self.upstream_set_password(proxy, password))
    }

    fn test_upstream(&self) -> bool {
        self.upstream_test()
    }

    fn oracle_providers(&self) -> Vec<hexe_core::plugin::OracleProviderInfo> {
        self.plugin_registry().oracle_providers()
    }

    fn proxy_rules(&self) -> Option<rules::RulesView> {
        Some(rules::RulesView {
            set: self.hooks(),
            stats: self.proxy_rules_stats(),
            paused: self.proxy_rules_paused(),
            default_origin: self.proxy_rules_default_origin(),
            not_loaded: self.hooks_not_loaded(),
            scope: Some(self.scope().get()),
        })
    }

    fn rule_edit(
        &self,
        origin: hexe_core::hooks::HookOrigin,
        edit: crate::engine::user_hooks::RuleEdit,
    ) -> Result<(), String> {
        self.proxy_rule_edit(origin, edit)
            .map_err(|e| e.to_string())
    }

    fn rules_set_paused(&self, paused: bool) {
        self.proxy_rules_set_paused(paused);
    }

    fn browser_ext_inspect(&self, catalogue: Vec<(String, String)>) {
        EngineHandle::browser_ext_inspect(self, catalogue);
    }

    fn browser_ext_set(&self, catalogue: Vec<(String, String)>, name: String, on: bool) {
        EngineHandle::browser_ext_set(self, catalogue, name, on);
    }

    fn browser_ext_allow(&self, catalogue: Vec<(String, String)>, items: Vec<(String, String)>) {
        EngineHandle::browser_ext_allow(self, catalogue, items);
    }

    fn rules_waiting(&self) -> Vec<hexe_core::hooks::rules::WaitingRule> {
        self.proxy_rules_waiting()
    }

    fn rules_allow(&self, rules: Vec<(String, String)>) {
        self.proxy_rules_allow(rules);
    }

    fn rule_set_enabled(
        &self,
        origin: hexe_core::hooks::HookOrigin,
        id: &str,
        on: bool,
    ) -> Result<(), String> {
        self.hook_set_enabled(origin, id, on)
            .map_err(|e| e.to_string())
    }

    fn set_plugin_secret(
        &self,
        key: String,
        field: String,
        value: Option<hexe_core::creds::Secret>,
    ) -> Option<RequestId> {
        Some(self.plugin_settings().set_secret(key, field, value))
    }

    fn reveal_plugin_secret(&self, key: String, field: String) -> Option<RequestId> {
        Some(self.plugin_settings().reveal_secret(key, field))
    }

    fn save(&self, dir: PathBuf, edit: SettingsEdit) -> RequestId {
        self.save_settings(dir, edit)
    }

    fn reload(&self, dir: PathBuf) -> RequestId {
        self.reload_config(dir)
    }

    fn complete_path(&self, typed: String) -> Option<RequestId> {
        Some(self.assets().complete(typed))
    }

    fn stat(&self, path: String) -> RequestId {
        self.stat_path(path)
    }

    fn set_api_key(&self, key: Option<hexe_core::creds::Secret>) -> Option<RequestId> {
        Some(self.apprentice().set_api_key(key))
    }

    fn api_key(&self) -> Option<crate::engine::apprentice::KeyView> {
        Some(self.apprentice().api_key_view())
    }

    fn test_model(&self, cfg: crate::engine::apprentice::DriverConfig) -> Option<RequestId> {
        Some(self.apprentice().test_connection(cfg))
    }
}

/// What a write changes: a schema setting, an unknown key, or a keymap
/// entry (J2).
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    /// The file.
    pub file: ConfigFile,
    /// The table.
    pub path: Vec<String>,
    /// The key.
    pub key: String,
    /// The schema entry, if it is a known key.
    pub setting: Option<&'static Setting>,
    /// What toasts call it (`Scroll lines`).
    pub label: String,
}

impl Target {
    fn of(setting: &'static Setting) -> Self {
        Self {
            file: ConfigFile::Config,
            path: setting.path.iter().map(|s| (*s).to_owned()).collect(),
            key: setting.key.to_owned(),
            setting: Some(setting),
            label: setting.label.to_owned(),
        }
    }

    /// `mouse.scroll_lines`; `keymap:recast.recast.cast` for a keymap
    /// entry (never the same as a config key).
    pub fn dotted(&self) -> String {
        match self.file {
            ConfigFile::Config => format!("{}.{}", self.path.join("."), self.key),
            ConfigFile::Keymap => format!("keymap:{}.{}", self.path.join("."), self.key),
        }
    }
}

/// A key changed in the same write as the main one (J2: an old spelling
/// removed, the other side of a key conflict unbound).
#[derive(Clone)]
struct Also {
    target: Target,
    op: EditOp,
    /// Its raw value before (undo restores it).
    before: Option<String>,
}

/// Where a write came from (what its answer does).
#[derive(Clone, PartialEq)]
enum Origin {
    /// A toggle, chip, menu pick or step run.
    OneShot,
    /// `Enter` in an input with this text.
    Input(String),
    /// Reset to default (or removing an unknown key).
    Reset,
    /// Undo.
    Undo,
}

/// A write on its way.
#[derive(Clone)]
struct Write {
    target: Target,
    op: EditOp,
    origin: Origin,
    /// The key's raw value the write expects in the file.
    expect: Option<String>,
    /// Keys changed with it.
    also: Vec<Also>,
    /// The success toast instead of `Saved <label>` (`Bound Ctrl+I`).
    say: Option<String>,
}

/// A write sent and not answered yet.
#[derive(Debug, Clone)]
struct InFlight {
    request: RequestId,
    write: Write,
}

/// One undoable change of this session (§6.5); held in memory only.
#[derive(Clone)]
struct Undo {
    target: Target,
    /// The raw value before (`None`: absent).
    before: Option<String>,
    /// The raw value it wrote (`None`: removed).
    after: Option<String>,
    /// Keys changed with it: target, before, after.
    also: Vec<(Target, Option<String>, Option<String>)>,
    /// For undoing a removal (QA-208): the removed key's own line and where
    /// it sat, so it returns to its place with its comment. `None` for any
    /// other change (or a removal that shared its line).
    restore: Option<RestoreLine>,
}

impl std::fmt::Debug for Undo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // A secret's old value is never logged.
        f.debug_struct("Undo")
            .field("target", &self.target.dotted())
            .finish_non_exhaustive()
    }
}

/// The open inline input (§4.9).
#[derive(Clone)]
struct Input {
    target: Target,
    line: LineInput,
    /// The key's raw value when the input opened (the write's `expect`).
    expect: Option<String>,
    /// The live check's message.
    error: Option<String>,
    /// The file changed this key meanwhile: its raw value now (§7).
    conflict: Option<Option<String>>,
    /// `+ add wordlist` (§4.6, L3): the step this input is.
    adding: Option<Adding>,
    /// An upstream proxy rule: its place in the list (the end: a new one).
    rule: Option<usize>,
}

/// The two steps of `+ add wordlist` (§4.6): the name, then the path.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Adding {
    /// Typing the name.
    Name,
    /// Typing the path of the named entry.
    Path,
}

/// The table of the wordlist rows.
const WORDLISTS: &str = "wordlists";
/// The table of the browser extension rows (BX-E).
const EXTENSIONS: [&str; 2] = ["browser", "extensions"];

/// True when `path` is a name-to-path table edited like the wordlists
/// (`[wordlists]`, `[browser.extensions]`).
fn is_map(path: &[String]) -> bool {
    path == [WORDLISTS] || path == EXTENSIONS
}

/// True when `path` is `[browser.extensions]`.
fn is_ext_map(path: &[String]) -> bool {
    path == EXTENSIONS
}

/// The `name = "path"` entries of the table at `path` in `user`, by name.
fn map_entries(user: &toml::Table, path: &[&str]) -> Vec<(String, String)> {
    let mut t = Some(user);
    for p in path {
        t = t.and_then(|t| t.get(*p)).and_then(toml::Value::as_table);
    }
    let mut out: Vec<(String, String)> = t
        .map(|t| {
            t.iter()
                .map(|(k, v)| {
                    let p = v.as_str().map_or_else(|| v.to_string(), str::to_owned);
                    (k.clone(), p)
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

// `Debug` of the write path shows keys and sizes only: the typed text, the
// expected raw value and the conflict value may be an Oracle token.
impl std::fmt::Debug for Origin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Origin::OneShot => f.write_str("OneShot"),
            Origin::Input(t) => write!(f, "Input(<{} bytes>)", t.len()),
            Origin::Reset => f.write_str("Reset"),
            Origin::Undo => f.write_str("Undo"),
        }
    }
}

impl std::fmt::Debug for Write {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Write")
            .field("target", &self.target.dotted())
            .field("op", &self.op)
            .field("origin", &self.origin)
            .field("expect", &self.expect.as_ref().map(|_| "<raw>"))
            .field(
                "also",
                &self
                    .also
                    .iter()
                    .map(|a| a.target.dotted())
                    .collect::<Vec<_>>(),
            )
            .finish()
    }
}

/// Every input is zeroed when it goes, the way `api_key::KeyInput` is: a
/// plugin secret is typed here too, and which one held a secret is not
/// worth tracking for the cost of zeroing a line (QA, PC2 review).
impl Drop for Input {
    fn drop(&mut self) {
        self.line.wipe();
    }
}

impl std::fmt::Debug for Input {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Input")
            .field("target", &self.target.dotted())
            .field("bytes", &self.line.text().len())
            .field("error", &self.error.is_some())
            .field("conflict", &self.conflict.is_some())
            .finish_non_exhaustive()
    }
}

/// A run of steps waiting for its write (§4.3).
#[derive(Debug, Clone)]
struct StepRun {
    setting: &'static Setting,
    value: Val,
    due: Instant,
}

/// A failed reload (§8); the file's text is in [`Settings::file`] once
/// read.
#[derive(Debug, Clone)]
struct Failure {
    error: ConfigError,
}

/// What a dialog of this tool confirms.
#[derive(Debug, Clone)]
enum Pending {
    /// A write landing on an unsafe value (§5.4); for an undo, its entry,
    /// back on the stack if the guard is cancelled (QA-170).
    Write(Box<Write>, Option<Box<Undo>>),
    /// Remove the built-in model's API key from the keychain (AP6 review:
    /// asks first, Cancel the default).
    RemoveApiKey,
    /// Remove an upstream proxy's password from the keychain.
    RemoveUpstreamPassword(Arc<hexe_core::net::upstream::ProxyAddr>),
    /// Remove a plugin's secret from the keychain (PC2 §18.5): the
    /// section's config key and the field.
    RemovePluginSecret(String, String),
    /// Delete a match-and-replace rule from its file (MR): the file and
    /// the id.
    DeleteRule(hexe_core::hooks::HookOrigin, String),
    /// Allow the project's proxy rules on this machine (MR review): each
    /// rule's id and the fingerprint of the content the question showed.
    AllowRules(Vec<(String, String)>),
    /// Allow the project's browser extensions on this machine (BX-E):
    /// each one's name and the fingerprint of the files the question
    /// showed.
    AllowExtensions(Vec<(String, String)>),
}

/// How [`Settings::send_checked`] went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sent {
    /// Sent to the engine.
    Yes,
    /// The dry run refused it: it cannot apply to the file as it is.
    Invalid,
    /// Not now (no engine yet).
    Unavailable,
}

/// The Settings tool. `Debug` shows its position only: the file's text,
/// the values and an open input may hold a secret.
pub struct Settings {
    /// The Oracle providers plugins registered (PC7), as last read from
    /// the engine: listed after the built-in backends.
    pub(crate) oracle_providers: Vec<hexe_core::plugin::OracleProviderInfo>,
    /// The last single click on a field row acted (UX-02-01): the double
    /// click that follows it does not act again.
    click_acted: bool,
    panes: PaneSet,
    config: Option<Arc<Config>>,
    failure: Option<Failure>,
    file: FileView,
    project: (String, Option<PathBuf>),
    section: SectionId,
    sec_scroll: usize,
    /// Selected row of the section (index into its rows).
    row: usize,
    /// First line shown in the Settings pane.
    scroll: usize,
    /// Lines the Settings pane showed last frame.
    view_rows: u16,
    /// The Settings pane's row area last frame (menu anchors).
    view_area: Rect,
    /// The shown section's rows the last frame drew, first and one past
    /// the last (ST5: the tree's window over them).
    shown_rows: (usize, usize),
    /// The Settings pane's buttons the last frame drew (ST5: the tree's
    /// `controls`, `tree.rs`).
    controls: Vec<(Option<usize>, Action)>,
    /// Lines the Sections pane showed last frame.
    sec_rows: u16,
    input: Option<Input>,
    /// Tab completion of the open wordlist path (K4).
    path_complete: crate::ui::kit::form::PathComplete,
    step: Option<StepRun>,
    /// When the debounced live check of the open input is due (QA-173).
    live_due: Option<Instant>,
    /// Tests: how many times the full live dry-run actually ran.
    #[cfg(test)]
    live_checks: usize,
    inflight: Vec<InFlight>,
    /// Raw values written but not yet reloaded, per dotted key.
    shown: HashMap<String, Option<String>>,
    /// `✗ not saved: …` / a refused value, per dotted key.
    row_errors: HashMap<String, String>,
    undo: Vec<Undo>,
    reveal: Option<(String, Instant)>,
    /// Every write fails the same way (`permission denied`).
    read_only: Option<String>,
    questions: Questions<Pending>,
    stats: HashMap<String, PathKind>,
    stat_asked: HashSet<String>,
    restart_changed: HashSet<String>,
    reloads: HashSet<RequestId>,
    now: Option<Instant>,
    /// The keymap editor (J2).
    keys: keys::Keys,
    /// The built-in model's API key row (AP6).
    api_key: api_key::ApiKey,
    /// Settings › Upstream proxy: passwords and the test.
    upstream: upstream::UpstreamState,
    /// The last Test connection (playtest #9).
    model_probe: model_setup::ModelProbe,
    /// The setting search field (Q8, `{nav.search}`): typing selects the
    /// first setting whose name or key holds the text, in any section.
    find: Option<LineInput>,
    /// The text of the last search applied with `Enter` (the tutorial's
    /// `search is` check, QA-2301).
    found: String,
    /// Where the search started (`Esc` goes back there).
    find_from: Option<(SectionId, usize)>,
    /// The tutorial's Settings chapter previews (Q8): changes apply in
    /// memory only and nothing is written.
    preview: bool,
    /// Settings › Tutorial's tips (Q8), from the app.
    pub(crate) tutorial_rows: crate::tutorial::SettingsRows,
    /// Plugin sections (PC2): the registry and what is open in one.
    pub(crate) plugins: plugin::PluginState,
    /// Settings › Proxy › Match and replace (MR): the rules, the open
    /// form, the request a test runs on.
    pub(crate) rules: rules::RulesState,
    /// Settings › Browser › Extensions (BX-E): the engine's last look.
    pub(crate) ext: browser_ext::ExtState,
    /// Tests: the engine calls go here instead of `cx.engine()`.
    #[cfg(test)]
    pub(crate) test_api: Option<TestApi>,
}

impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Settings")
            .field("section", &self.section)
            .field("row", &self.row)
            .field("focus", &self.panes.focus())
            .field("input", &self.input.is_some())
            .field("inflight", &self.inflight.len())
            .field("undo", &self.undo.len())
            .finish_non_exhaustive()
    }
}

/// A stand-in for the engine in tests (the testkit has no engine).
#[cfg(test)]
#[derive(Clone)]
pub(crate) struct TestApi(pub std::sync::Arc<dyn SettingsApi + Send + Sync>);

#[cfg(test)]
impl std::fmt::Debug for TestApi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TestApi")
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            oracle_providers: Vec::new(),
            click_acted: false,
            panes: PaneSet::new(PANES, Split::Cols(&[24, 76])),
            config: None,
            failure: None,
            file: FileView::default(),
            project: (String::new(), None),
            section: SectionId::Proxy,
            sec_scroll: 0,
            row: 0,
            scroll: 0,
            view_rows: 0,
            view_area: Rect::default(),
            shown_rows: (0, 0),
            controls: Vec::new(),
            sec_rows: 0,
            input: None,
            path_complete: crate::ui::kit::form::PathComplete::default(),
            step: None,
            live_due: None,
            #[cfg(test)]
            live_checks: 0,
            inflight: Vec::new(),
            shown: HashMap::new(),
            row_errors: HashMap::new(),
            undo: Vec::new(),
            reveal: None,
            read_only: None,
            questions: Questions::default(),
            stats: HashMap::new(),
            stat_asked: HashSet::new(),
            restart_changed: HashSet::new(),
            reloads: HashSet::new(),
            now: None,
            keys: keys::Keys::default(),
            api_key: api_key::ApiKey::default(),
            upstream: upstream::UpstreamState::default(),
            model_probe: model_setup::ModelProbe::default(),
            find: None,
            found: String::new(),
            find_from: None,
            preview: false,
            tutorial_rows: crate::tutorial::SettingsRows::default(),
            plugins: plugin::PluginState::default(),
            rules: rules::RulesState::default(),
            ext: browser_ext::ExtState::default(),
            #[cfg(test)]
            test_api: None,
        }
    }
}

fn api_of(cx: &ToolCx) -> Option<EngineHandle> {
    cx.engine().cloned()
}

impl Settings {
    /// Runs `f` with the engine (or the test stand-in).
    fn with_api<R>(
        &mut self,
        cx: &mut ToolCx,
        f: impl FnOnce(&mut Self, Option<&dyn SettingsApi>, &mut ToolCx) -> R,
    ) -> R {
        #[cfg(test)]
        if let Some(t) = self.test_api.clone() {
            return f(self, Some(&*t.0), cx);
        }
        let api = api_of(cx);
        f(self, api.as_ref().map(|a| a as &dyn SettingsApi), cx)
    }
}

/// The Sections column width at `width` (§3): `clamp(18, 24 %, 26)`.
pub fn sections_width(width: u16) -> u16 {
    // 24 % rounded up: 20 cells at 80 columns.
    let w = u32::from(width) * 24;
    u16::try_from(w.div_ceil(100))
        .unwrap_or(u16::MAX)
        .clamp(18, 26)
}

impl Settings {
    // ---- state read by rendering and tests --------------------------------

    /// The config directory, once a config is known.
    pub fn dir(&self) -> Option<&Path> {
        self.config.as_ref().map(|c| c.dir.as_path())
    }

    /// The Sections list: `None` is the `read-only` separator; Problems
    /// only while there is one.
    pub fn sections(&self) -> Vec<Option<SectionId>> {
        let mut v = Vec::new();
        if !self.problems().is_empty() {
            v.push(Some(SectionId::Problems));
        }
        // Wordlists are edited as a map (§4.6, L3) and the keymap by the
        // keymap editor (J2): listed with the editable sections.
        let listed =
            |s: &SectionId| s.editable() || matches!(s, SectionId::Wordlists | SectionId::Keymap);
        let registry = &self.plugins.registry;
        v.extend(registry.builtin_sections().filter(listed).map(Some));
        // Editors are listed read-only in J5 (spec §13 tier 3), after the
        // separator with Tools, Actions, Project, Keymap and Files.
        v.push(None);
        v.extend(
            registry
                .builtin_sections()
                .filter(|s| !listed(s) && *s != SectionId::Problems)
                .map(Some),
        );
        v
    }

    /// Every error and warning of the last load (§8.3).
    pub fn problems(&self) -> Vec<Problem> {
        let mut out = Vec::new();
        if let Some(f) = &self.failure {
            let line = f.error.location().map(|l| l.line);
            out.push(Problem {
                error: true,
                place: place(f.error.path(), line),
                message: self.short_error(&f.error),
                jump: line.and_then(|l| self.row_at_line(l)),
                plugin: None,
            });
        }
        if let Some(c) = &self.config {
            for w in &c.warnings {
                let (line, jump) = self.warning_target(&w.message);
                out.push(Problem {
                    error: false,
                    place: place(Some(&w.file), line),
                    message: w.message.clone(),
                    jump,
                    plugin: None,
                });
            }
        }
        // PC2 §18.6: the values of loaded plugins that do not fit.
        out.extend(self.plugin_problems());
        out
    }

    /// The line and row a warning maps to (unknown keys, bad values).
    fn warning_target(&self, message: &str) -> (Option<usize>, Option<(SectionId, String)>) {
        if let Some(u) = self
            .file
            .unknown
            .iter()
            .find(|u| message.contains(&format!("`{}`", u.dotted())))
        {
            return (Some(u.line), Some((u.section, u.dotted())));
        }
        for s in self.plugins.registry.all_rows() {
            let key = format!("{} ", s.key);
            let table = format!("[{}]", s.path.join("."));
            if message.starts_with(&table) && message.contains(&key) {
                return (self.file.line(s), Some((s.section, s.dotted())));
            }
        }
        (None, None)
    }

    /// The setting whose value is on `line` of the file.
    fn row_at_line(&self, line: usize) -> Option<(SectionId, String)> {
        self.plugins
            .registry
            .all_rows()
            .find(|s| self.file.line(s) == Some(line))
            .map(|s| (s.section, s.dotted()))
            .or_else(|| {
                self.file
                    .unknown
                    .iter()
                    .find(|u| u.line == line)
                    .map(|u| (u.section, u.dotted()))
            })
    }

    /// `error` with the config directory cut to the file name.
    fn short_error(&self, error: &ConfigError) -> String {
        let text = error.to_string();
        match self.dir() {
            Some(d) => text.replace(&format!("{}/", d.display()), ""),
            None => text,
        }
    }

    /// The dotted key of the setting a failed reload's error is on.
    pub fn broken_key(&self) -> Option<String> {
        let f = self.failure.as_ref()?;
        self.file.unparseable.as_ref().map_or(Some(()), |_| None)?;
        let line = f.error.location()?.line;
        self.row_at_line(line).map(|(_, k)| k)
    }

    /// The `[wordlists]` entries in the file (name, path), by name.
    pub fn wordlists(&self) -> Vec<(String, String)> {
        map_entries(&self.file.user, &[WORDLISTS])
    }

    /// The entries of the map table at `path` (wordlists or extensions).
    fn map_entries_of(&self, path: &[String]) -> Vec<(String, String)> {
        if is_ext_map(path) {
            self.extensions()
        } else {
            self.wordlists()
        }
    }

    /// The `[[actions]]` that use wordlist `name` (§4.6 `used by …`).
    pub fn wordlist_users(&self, name: &str) -> Vec<String> {
        self.config.as_ref().map_or_else(Vec::new, |c| {
            c.actions
                .actions()
                .iter()
                .filter(|a| a.wordlist.as_deref() == Some(name))
                // `ffuf: common paths (http.ffuf.common)` (review
                // should-fix 6): the label people know, the id to find it.
                .map(|a| format!("{} ({})", a.label, a.id))
                .collect()
        })
    }

    /// The `+ add wordlist` input while it is open: the name typed so
    /// far (`None` on the name step), the line and its error.
    pub fn adding_wordlist(&self) -> Option<(Option<&str>, &LineInput, Option<&str>)> {
        self.adding_to(false)
    }

    /// The `+ add extension` input while it is open (BX-E), as
    /// [`Self::adding_wordlist`].
    pub fn adding_extension(&self) -> Option<(Option<&str>, &LineInput, Option<&str>)> {
        self.adding_to(true)
    }

    fn adding_to(&self, ext: bool) -> Option<(Option<&str>, &LineInput, Option<&str>)> {
        let i = self
            .input
            .as_ref()
            .filter(|i| is_ext_map(&i.target.path) == ext && is_map(&i.target.path))?;
        let name = match i.adding.as_ref()? {
            Adding::Name => None,
            Adding::Path => Some(i.target.key.as_str()),
        };
        Some((name, &i.line, i.error.as_deref()))
    }

    /// Whether the open input is a wordlist's path (K4: Tab completes it).
    pub fn completes_path(&self) -> bool {
        self.input
            .as_ref()
            .is_some_and(|i| is_map(&i.target.path) && i.adding != Some(Adding::Name))
    }

    /// What the last Tab found for the open wordlist path, while the field
    /// still holds the text it was asked for (K4).
    pub fn path_candidates(&self) -> Option<&CompletionNote> {
        let i = self.input.as_ref().filter(|_| self.completes_path())?;
        self.path_complete.note(i.line.text())
    }

    /// Tab in the open wordlist path (K4; rule 12: a `Field(Path)`'s
    /// completion, the kit's): asks for the completion. False when there
    /// is nothing to complete, so Tab leaves the field as it always did.
    fn complete_path(&mut self, api: Option<&dyn SettingsApi>) -> bool {
        if !self.completes_path() {
            return false;
        }
        let Some(input) = self.input.as_ref() else {
            return false;
        };
        let text = input.line.text().to_owned();
        self.path_complete
            .ask(&text, |t| api.and_then(|a| a.complete_path(t)))
    }

    /// A click on candidate `n` of the listed names (K4): the path's last
    /// component becomes that name.
    fn path_pick(&mut self, n: usize, cx: &mut ToolCx) {
        if !self.completes_path() {
            return;
        }
        let Some(input) = self.input.as_mut() else {
            return;
        };
        if self.path_complete.pick(n, &mut input.line) {
            self.live_check(cx);
        }
    }

    /// The open input's line and error for key `dotted`, if one is open.
    pub fn input_line(&self, dotted: &str) -> Option<(&LineInput, Option<&str>)> {
        self.input_for(dotted)
            .map(|i| (&i.line, i.error.as_deref()))
    }

    /// The target of wordlist `name`.
    fn wordlist_target(name: &str) -> Target {
        Self::map_target(false, name)
    }

    /// The target of entry `name` of the wordlists (`ext`: the browser
    /// extensions).
    fn map_target(ext: bool, name: &str) -> Target {
        let (path, label) = if ext {
            (
                EXTENSIONS.iter().map(|s| (*s).to_owned()).collect(),
                format!("extension {name}"),
            )
        } else {
            (vec![WORDLISTS.to_owned()], format!("wordlist {name}"))
        };
        Target {
            file: ConfigFile::Config,
            path,
            key: name.to_owned(),
            setting: None,
            label,
        }
    }

    /// Why nothing can be written now, if so.
    pub fn read_only_reason(&self) -> Option<String> {
        if self.file.unparseable.is_some() {
            return Some("the file does not parse".to_owned());
        }
        if self.config.is_none() {
            return Some("no config loaded".to_owned());
        }
        None
    }

    /// The raw value of `setting` as this tool believes the file holds it
    /// (a write in flight counts).
    pub fn current_raw(&self, setting: &Setting) -> Option<String> {
        let dotted = setting.dotted();
        if let Some(v) = self.shown.get(&dotted) {
            return v.clone();
        }
        if setting.is(&["render"], "protocol") && self.file.raw(setting).is_none() {
            // The R2 name, still read (§4.2 aliases).
            return self.file.raw(&model::GRAPHICS).map(str::to_owned);
        }
        self.file.raw(setting).map(str::to_owned)
    }

    /// Why nothing can be written to `file` now, if so.
    fn read_only_reason_for(&self, file: ConfigFile) -> Option<String> {
        match file {
            ConfigFile::Config => self.read_only_reason(),
            ConfigFile::Keymap => {
                if self.config.is_none() {
                    return Some("no config loaded".to_owned());
                }
                self.failure
                    .as_ref()
                    .filter(|f| matches!(f.error, ConfigError::Keymap { .. }))
                    .map(|_| "keymap.toml does not load".to_owned())
            }
        }
    }

    /// The text of `keymap.toml` as last loaded.
    fn keymap_text(&self) -> Option<&str> {
        self.config
            .as_ref()
            .and_then(|c| c.sources.keymap.as_deref())
    }

    /// The raw value the file holds for `target` (the write's `expect`).
    fn expect_of(&self, target: &Target) -> Option<String> {
        let dotted = target.dotted();
        if let Some(v) = self.shown.get(&dotted) {
            return v.clone();
        }
        if target.file == ConfigFile::Keymap {
            let path: Vec<&str> = target.path.iter().map(String::as_str).collect();
            return self
                .keymap_text()
                .and_then(|t| crate::config::edit::raw_value(t, &path, &target.key));
        }
        match target.setting {
            Some(s) => self.file.raw(s).map(str::to_owned),
            // L3: wordlist entries are read straight from the text.
            None if is_map(&target.path) => self.file.text.as_deref().and_then(|text| {
                let path: Vec<&str> = target.path.iter().map(String::as_str).collect();
                crate::config::edit::raw_value(text, &path, &target.key)
            }),
            // PC2: a plugin field, read from `[plugins.<key>]`.
            None if target.path.first().map(String::as_str)
                == Some(crate::config::registry::PLUGINS_TABLE) =>
            {
                target
                    .path
                    .get(1)
                    .and_then(|key| self.file.plugin_raw(key, &target.key))
                    .map(|(raw, _)| raw.to_owned())
            }
            None => self
                .file
                .unknown
                .iter()
                .find(|u| u.dotted() == dotted)
                .map(|u| u.raw.clone()),
        }
    }

    /// The value of `setting` shown, and whether the file sets it.
    pub fn value(&self, setting: &Setting) -> (Option<Val>, bool) {
        if let Some(step) = self.step.as_ref().filter(|s| s.setting == setting) {
            return (Some(step.value.clone()), true);
        }
        match self.current_raw(setting) {
            Some(raw) => (Some(Val::parse(&raw)), true),
            None => (schema::default_of(setting).map(Val::of_toml), false),
        }
    }

    /// The value of `setting` as a canonical choice (`full` → `physical`).
    pub fn canonical(&self, setting: &Setting) -> Option<String> {
        let (v, _) = self.value(setting);
        let s = v?.as_str()?.to_owned();
        Some(schema::alias_of(setting, &s).map_or(s, str::to_owned))
    }

    /// True if a write of `setting` is in flight or waiting (`…`).
    pub fn pending(&self, setting: &Setting) -> bool {
        let dotted = setting.dotted();
        self.step.as_ref().is_some_and(|s| s.setting == setting)
            || self
                .inflight
                .iter()
                .any(|f| f.write.target.dotted() == dotted)
    }

    /// The `✗ not saved` text of `dotted`, if its last write failed.
    pub fn row_error(&self, dotted: &str) -> Option<&str> {
        self.row_errors.get(dotted).map(String::as_str)
    }

    /// True if the value of `setting` weakens a security property (§5.4).
    pub fn guard_holds(&self, setting: &Setting) -> bool {
        let (v, _) = self.value(setting);
        v.is_some_and(|v| guard_trips(setting, &v).is_some())
    }

    /// True while the secret of `dotted` is shown.
    pub fn revealed(&self, dotted: &str) -> bool {
        self.reveal.as_ref().is_some_and(|(k, _)| k == dotted)
    }

    /// What is at a path setting's path, once known.
    pub fn stat(&self, path: &str) -> Option<PathKind> {
        self.stats.get(path).copied()
    }

    /// The value the open project sets for `setting` (§11.3), shown with
    /// `◆`. `project.toml [settings]` holds no setting keys yet (only
    /// trusted actions), so this is `None` until R10 adds the first one;
    /// rows and the footer already draw it.
    pub fn project_override(&self, _setting: &Setting) -> Option<Val> {
        None
    }

    /// True if a `restart` key changed this session.
    pub fn restart_pending(&self, dotted: &str) -> bool {
        self.restart_changed.contains(dotted)
    }

    /// The rows of `section`.
    pub fn rows(&self, section: SectionId) -> Vec<Row> {
        // PC2: a plugin section shows its fields, whatever built-in the
        // list would return to.
        if let Some(sec) = self.plugin_section() {
            return self.plugin_rows(sec);
        }
        render::rows(self, section)
    }

    /// The selected row of the shown section.
    pub fn selected(&self) -> Option<Row> {
        self.rows(self.section).into_iter().nth(self.row)
    }

    fn selected_setting(&self) -> Option<&'static Setting> {
        match self.selected()? {
            Row::Setting(s) => Some(s),
            _ => None,
        }
    }

    /// The selected row's target (a setting, a wordlist or an unknown key).
    fn selected_target(&self) -> Option<Target> {
        match self.selected()? {
            Row::Plugin(_) => self.plugin_selected_target(),
            Row::Setting(s) => Some(Target::of(s)),
            Row::Wordlist(name) => Some(Self::wordlist_target(&name)),
            Row::UpstreamRule(_) => schema::find(&["upstream_proxy"], "rules").map(Target::of),
            Row::Extension(name) => Some(Self::map_target(true, &name)),
            Row::Unknown(i) => self.file.unknown.get(i).map(|u| Target {
                file: ConfigFile::Config,
                path: u.path.clone(),
                key: u.key.clone(),
                setting: None,
                label: u.key.clone(),
            }),
            _ => None,
        }
    }

    /// The open input of key `dotted` (not the `+ add` one).
    fn input_for(&self, dotted: &str) -> Option<&Input> {
        self.input
            .as_ref()
            .filter(|i| i.adding.is_none() && i.rule.is_none() && i.target.dotted() == dotted)
    }

    /// True while a value, the API key, a key capture or a search is being
    /// typed (the fields pane holds a text field).
    fn typing(&self) -> bool {
        self.input.is_some()
            || self.api_key.input.is_some()
            || self.upstream.input.is_some()
            || self.keys.capture.is_some()
            || self.keys_searching()
            || self.find.is_some()
            // PC2: an item being typed in the list and map editor.
            || self
                .plugins
                .editor
                .as_ref()
                .is_some_and(|e| e.input.is_some())
    }

    /// The keys of the Sections rows as drawn (`shell.md` L19 "second-level
    /// letters"): per listed section, the first chord of its
    /// [`SettingsCmd::GoSection`] that the Sections list's chain really
    /// delivers to it (an inner binding such as `j` wins and leaves the row
    /// without a key) and no earlier row took. The same rule as the quick
    /// menus' [`crate::shell::quick_menu::assign_keys`].
    pub fn section_keys(
        &self,
        keymap: &crate::keymap::Keymap,
    ) -> Vec<(SectionId, Option<KeyChord>)> {
        let chain = self.pane_chain_sections();
        let mut taken: Vec<KeyChord> = Vec::new();
        self.sections()
            .into_iter()
            .flatten()
            .map(|s| {
                let action = Action::Settings(SettingsCmd::GoSection(s));
                let key = keymap
                    .bindings_for(&action, &chain)
                    .into_iter()
                    .find(|c| !taken.contains(c));
                if let Some(k) = key {
                    taken.push(k);
                }
                (s, key)
            })
            .collect()
    }

    /// The Sections list's focus chain.
    fn pane_chain_sections(&self) -> Vec<Context> {
        vec![Context::List, Context::SettingsSections, Context::Settings]
    }

    /// True while the deck shows Sections instead of Settings (narrow).
    fn focus(&self) -> usize {
        self.panes.focus()
    }

    /// The config's sources with `config.toml` replaced by the text shown.
    fn sources(&self) -> Option<crate::config::Sources> {
        let c = self.config.as_ref()?;
        Some(crate::config::Sources {
            config: self.file.text.clone(),
            keymap: c.sources.keymap.clone(),
            theme: c.sources.theme.clone(),
        })
    }

    /// The removed key's own line and neighbours, read from the text as it
    /// stands before the removal, so the undo can put it back in place with
    /// its comment (QA-208). `None` when the key shares its line or the text
    /// is not available.
    fn restore_for(&self, target: &Target) -> Option<RestoreLine> {
        let c = self.config.as_ref()?;
        let text = match target.file {
            ConfigFile::Config => self.file.text.as_deref()?,
            ConfigFile::Keymap => c.sources.keymap.as_deref()?,
        };
        let path: Vec<&str> = target.path.iter().map(String::as_str).collect();
        crate::config::edit::restore_of(text, &path, &target.key)
    }

    // ---- validation --------------------------------------------------------

    /// The §5.1 check on the text in memory: `Err` is the inline message.
    fn check(&self, target: &Target, op: &EditOp, also: &[Also]) -> Result<(), String> {
        let (Some(c), Some(sources)) = (&self.config, self.sources()) else {
            return Err("no config loaded".to_owned());
        };
        let next = self.candidate(target, op, also)?;
        crate::config::edit::check_candidate_file(&c.dir, &sources, target.file, &next)
            .map_err(|e| self.inline_error(&e))
    }

    /// The text of `target`'s file once the edit (and its `also`) applies.
    fn candidate(&self, target: &Target, op: &EditOp, also: &[Also]) -> Result<String, String> {
        let Some(c) = &self.config else {
            return Err("no config loaded".to_owned());
        };
        let text = match target.file {
            ConfigFile::Config => self.file.text.clone(),
            ConfigFile::Keymap => c.sources.keymap.clone(),
        }
        .unwrap_or_default();
        let edit = crate::config::edit::KeyEdit {
            path: target.path.clone(),
            key: target.key.clone(),
            op: op.clone(),
        };
        let mut next = crate::config::edit::apply(&text, &edit).map_err(|e| e.to_string())?;
        let more = also.iter().map(|a| model_key_edit(&a.target, a.op.clone()));
        for also in also_remove(target).into_iter().chain(more) {
            next = crate::config::edit::apply(&next, &also).map_err(|e| e.to_string())?;
        }
        Ok(next)
    }

    /// The tutorial's Settings chapter (Q8, brief Open 1): `write` applies
    /// in memory only. The config built from the edited text goes to the
    /// app as a preview; nothing is written, no write queue is used.
    fn send_preview(&mut self, write: Write, cx: &mut ToolCx) -> Sent {
        let built = (write.target.file == ConfigFile::Config)
            .then(|| {
                let c = self.config.as_ref()?;
                let next = self.candidate(&write.target, &write.op, &write.also).ok()?;
                let sources = crate::config::Sources {
                    config: Some(next),
                    keymap: c.sources.keymap.clone(),
                    theme: c.sources.theme.clone(),
                };
                crate::config::from_sources(&c.dir, &sources).ok()
            })
            .flatten();
        let Some(config) = built else {
            cx.toast("Preview · nothing is saved", ToastLevel::Info);
            return Sent::Invalid;
        };
        self.row_errors.remove(&write.target.dotted());
        cx.request(AppRequest::PreviewConfig(Arc::new(config)));
        cx.toast("Preview · nothing is saved", ToastLevel::Info);
        Sent::Yes
    }

    /// A dry-run error as the row shows it.
    fn inline_error(&self, e: &ConfigError) -> String {
        if let Some(f) = &self.failure {
            let same = match (&f.error, e) {
                (ConfigError::Parse { message: a, .. }, ConfigError::Parse { message: b, .. }) => {
                    a == b
                }
                _ => false,
            };
            if same {
                let at = f
                    .error
                    .location()
                    .map_or_else(String::new, |l| format!(":{l}"));
                return format!("Fix config.toml{at} first");
            }
        }
        match e {
            ConfigError::Parse { message, .. } => model::inline_message(message),
            other => self.short_error(other),
        }
    }

    // ---- writes ------------------------------------------------------------

    /// Starts `write`: asks first when it lands on an unsafe value, checks
    /// it, and sends it. Returns false if it was refused here.
    fn commit(&mut self, write: Write, api: Option<&dyn SettingsApi>, cx: &mut ToolCx) -> bool {
        self.commit_with(write, None, api, cx)
    }

    /// [`Self::commit`] for an undo whose entry `undo` was popped: it goes
    /// back on the stack unless the write is sent, or can never apply
    /// (QA-170, QA-171).
    fn commit_with(
        &mut self,
        write: Write,
        undo: Option<Undo>,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) -> bool {
        if let Some(why) = self.read_only_reason_for(write.target.file) {
            cx.toast(
                crate::ui::ellipsize(&format!("Read-only · {why}"), 44),
                ToastLevel::Info,
            );
            self.undo.extend(undo);
            return false;
        }
        if let Some(s) = write.target.setting {
            // The value the write lands on. A Restore (undo of a removal)
            // carries it as raw text; a removal (a reset, or a write of the
            // default) lands on the default, which is itself an unsafe value
            // for `upstream_tls_verify` (off by default, playtest B1).
            let landing = match &write.op {
                EditOp::Set(v) => Some(Val::landing(v)),
                EditOp::Restore(r) => Some(Val::landing(&EditValue::Raw(r.value.clone()))),
                EditOp::Remove => schema::default_of(s).map(Val::of_toml),
            };
            // A write that changes nothing in effect (dropping an explicit
            // `false` that is also the default, or undoing that) never asks.
            // Judged against the file, not a pending step.
            let current = match self.current_raw(s) {
                Some(raw) => Some(Val::parse(&raw)),
                None => schema::default_of(s).map(Val::of_toml),
            };
            let changes = landing != current;
            if let Some(val) = landing.filter(|_| changes) {
                if let Some(g) = guard_trips(s, &val) {
                    let d = guard_dialog(g, &val);
                    self.questions
                        .ask(&d, Pending::Write(Box::new(write), undo.map(Box::new)));
                    cx.request(AppRequest::Confirm(Box::new(d)));
                    return true;
                }
            }
        }
        self.send_undo(write, undo, api, cx)
    }

    /// Sends `write`; `undo` goes back on the stack if it could apply later.
    fn send_undo(
        &mut self,
        write: Write,
        undo: Option<Undo>,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) -> bool {
        match self.send_checked(write, api, cx) {
            Sent::Yes => true,
            // It can never apply to the file as it is (an unknown key
            // the loader would warn about): dropped, so older entries stay
            // reachable; the toast said why.
            Sent::Invalid => false,
            Sent::Unavailable => {
                self.undo.extend(undo);
                false
            }
        }
    }

    /// Checks and sends `write` (no guard).
    fn send_checked(
        &mut self,
        write: Write,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) -> Sent {
        let dotted = write.target.dotted();
        if let Err(msg) = self.check(&write.target, &write.op, &write.also) {
            if write.target.file == ConfigFile::Keymap && write.origin != Origin::Undo {
                // The keymap row may be far from the footer: say it too.
                cx.toast(
                    crate::ui::ellipsize(&format!("Not saved · {msg}"), 44),
                    ToastLevel::Warn,
                );
            }
            match &write.origin {
                Origin::Input(_) => {
                    if let Some(i) = self.input.as_mut() {
                        i.error = Some(msg);
                    }
                }
                // Its row may be gone (a reset unknown key): said in a
                // toast, not only on the row (QA-171).
                Origin::Undo => {
                    let why = if write.target.setting.is_none() {
                        format!(
                            "{} is an unknown key",
                            crate::tools::proxy::columns::clean(&write.target.key)
                        )
                    } else {
                        msg.clone()
                    };
                    cx.toast(
                        crate::ui::ellipsize(&format!("Not undone · {why}"), 44),
                        ToastLevel::Warn,
                    );
                    self.row_errors.insert(dotted, msg);
                }
                _ => {
                    self.row_errors.insert(dotted, msg);
                }
            }
            return Sent::Invalid;
        }
        // Q8: during the tutorial's Settings chapter nothing is written.
        if self.preview {
            return self.send_preview(write, cx);
        }
        let (Some(api), Some(dir)) = (api, self.dir().map(Path::to_path_buf)) else {
            cx.toast("Not saved · hexe is still starting", ToastLevel::Warn);
            return Sent::Unavailable;
        };
        let mut edit = SettingsEdit::new(
            model_key_edit(&write.target, write.op.clone()),
            write.expect.clone(),
        );
        edit.file = write.target.file;
        edit.also = also_remove(&write.target);
        edit.also.extend(
            write
                .also
                .iter()
                .map(|a| model_key_edit(&a.target, a.op.clone())),
        );
        // The other entries are checked like the main one (QA-262).
        edit.also_expect = write
            .also
            .iter()
            .map(|a| {
                (
                    a.target.path.clone(),
                    a.target.key.clone(),
                    a.before.clone(),
                )
            })
            .collect();
        let request = api.save(dir, edit);
        self.row_errors.remove(&dotted);
        self.shown.insert(dotted, model::raw_after(&write.op));
        for a in &write.also {
            self.shown
                .insert(a.target.dotted(), model::raw_after(&a.op));
        }
        self.inflight.push(InFlight { request, write });
        Sent::Yes
    }

    /// The write that sets `setting` to `val` from where the file is.
    fn write_value(&self, setting: &'static Setting, val: &Val, origin: Origin) -> Write {
        let target = Target::of(setting);
        Write {
            expect: self.expect_of(&target),
            op: model::op_for(setting, val),
            target,
            origin,
            also: Vec::new(),
            say: None,
        }
    }

    fn on_saved(
        &mut self,
        request: RequestId,
        result: &Result<crate::config::edit::Saved, SaveError>,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) {
        let Some(i) = self.inflight.iter().position(|f| f.request == request) else {
            return;
        };
        let f = self.inflight.remove(i);
        let dotted = f.write.target.dotted();
        let label = f.write.target.label.clone();
        match result {
            Ok(saved) => {
                self.read_only = None;
                if f.write.origin != Origin::Undo {
                    // A removal's own line, captured from the text as it was
                    // before this write, so undo puts it back in place (QA-208).
                    let restore = (f.write.op == EditOp::Remove)
                        .then(|| self.restore_for(&f.write.target))
                        .flatten();
                    self.undo.push(Undo {
                        target: f.write.target.clone(),
                        before: f.write.expect.clone(),
                        after: model::raw_after(&f.write.op),
                        also: f
                            .write
                            .also
                            .iter()
                            .map(|a| (a.target.clone(), a.before.clone(), model::raw_after(&a.op)))
                            .collect(),
                        restore,
                    });
                    if self.undo.len() > UNDO_DEPTH {
                        self.undo.remove(0);
                    }
                }
                let restart = f
                    .write
                    .target
                    .setting
                    .is_some_and(|s| s.applies == schema::Applies::Restart);
                if restart {
                    self.restart_changed.insert(dotted);
                }
                if saved.created {
                    cx.toast(
                        format!("Created {} · see Files", f.write.target.file.name()),
                        ToastLevel::Success,
                    );
                } else {
                    match f.write.origin {
                        Origin::Undo => cx.toast(
                            crate::ui::ellipsize(&format!("Undid {label}"), 44),
                            ToastLevel::Info,
                        ),
                        _ if restart => {
                            cx.toast("Saved · applies on next start", ToastLevel::Success);
                        }
                        _ if f.write.say.is_some() => {
                            saved_toast(cx, f.write.say.as_deref().unwrap_or("Saved"), "");
                        }
                        Origin::Reset => saved_toast(cx, "Reset", &label),
                        _ => saved_toast(cx, "Saved", &label),
                    }
                }
                if let (Some(api), Some(dir)) = (api, self.dir().map(Path::to_path_buf)) {
                    self.reloads.insert(api.reload(dir));
                }
            }
            Err(SaveError::Superseded) => {}
            Err(e) => {
                self.shown.remove(&dotted);
                for a in &f.write.also {
                    self.shown.remove(&a.target.dotted());
                }
                match e {
                    SaveError::Conflict { now } => {
                        cx.toast(
                            format!(
                                "Not saved · {} changed meanwhile",
                                f.write.target.file.name()
                            ),
                            ToastLevel::Warn,
                        );
                        if let Origin::Input(text) = &f.write.origin {
                            self.reopen_input(&f.write.target, text, Some(now.clone()));
                        }
                    }
                    SaveError::Invalid(err) => {
                        let msg = self.inline_error(err);
                        if f.write.target.file == ConfigFile::Keymap {
                            cx.toast(
                                crate::ui::ellipsize(&format!("Not saved · {msg}"), 44),
                                ToastLevel::Warn,
                            );
                        }
                        if let Origin::Input(text) = &f.write.origin {
                            self.reopen_input(&f.write.target, text, None);
                            if let Some(i) = self.input.as_mut() {
                                i.error = Some(msg);
                            }
                        } else {
                            self.row_errors.insert(dotted, msg);
                        }
                    }
                    other => {
                        let reason = other.reason();
                        if other.is_read_only() {
                            self.read_only = Some(reason.clone());
                        }
                        cx.toast(
                            crate::ui::ellipsize(&format!("Not saved · {reason}"), 44),
                            ToastLevel::Error,
                        );
                        self.row_errors
                            .insert(dotted, format!("not saved: {reason}"));
                    }
                }
                // The file may differ from what this tool showed.
                if let (Some(api), Some(dir)) = (api, self.dir().map(Path::to_path_buf)) {
                    self.reloads.insert(api.reload(dir));
                }
            }
        }
    }

    fn reopen_input(&mut self, target: &Target, text: &str, conflict: Option<Option<String>>) {
        // F-KA-11 (ux-loop iter 2): a secret is typed masked, whatever
        // was shown before; the reveal key shows it on request.
        self.reveal = None;
        let expect = conflict.clone().unwrap_or_else(|| self.expect_of(target));
        // A new wordlist's path step reopens where it was typed.
        let adding = (is_map(&target.path)
            && !self
                .map_entries_of(&target.path)
                .iter()
                .any(|(n, _)| *n == target.key))
        .then_some(Adding::Path);
        self.input = Some(Input {
            target: target.clone(),
            line: LineInput::new(text),
            expect,
            error: None,
            conflict,
            adding,
            rule: None,
        });
        self.panes.set_focus(FIELDS);
    }

    // ---- the config --------------------------------------------------------

    /// Takes a (re)loaded config.
    pub fn set_config(&mut self, config: &Arc<Config>, api: Option<&dyn SettingsApi>) {
        // Capture the selected keymap row against the *old* config, before its
        // warning rows (a legacy entry's deprecation notes) change under us and
        // shift the row the selection points at (QA-330).
        let keep_keys = self.keep_key_selection();
        self.config = Some(Arc::clone(config));
        self.failure = None;
        // What a write still in flight will leave stays shown: a reload
        // that an earlier write caused must not hide it, or the next edit
        // (a list's next item) is built on the older text and the queued
        // ones are lost (QA-2707).
        let pending: std::collections::HashSet<String> = self
            .inflight
            .iter()
            .flat_map(|f| {
                std::iter::once(f.write.target.dotted())
                    .chain(f.write.also.iter().map(|a| a.target.dotted()))
            })
            .collect();
        self.shown.retain(|k, _| pending.contains(k));
        self.file = FileView::build(config.sources.config.as_deref());
        if let Some(input) = &mut self.input {
            let now = match input.target.setting {
                Some(s) => self.file.raw(s).map(str::to_owned),
                // PC2: a plugin field's raw value in its table.
                None => match input.target.path.as_slice() {
                    [table, key] if table == crate::config::registry::PLUGINS_TABLE => self
                        .file
                        .plugin_raw(key, &input.target.key)
                        .map(|(r, _)| r.to_owned()),
                    _ => None,
                },
            };
            if now != input.expect && input.conflict.is_none() {
                input.conflict = Some(now);
            }
        }
        if self.section == SectionId::Problems && self.problems().is_empty() {
            self.section = SectionId::Proxy;
            self.row = 0;
            self.scroll = 0;
        }
        self.keys_config_changed(keep_keys);
        self.model_config_changed();
        self.clamp_row();
        // A path may have appeared or gone: ask again (§4.5).
        self.stat_asked.clear();
        self.ask_stats(api);
    }

    /// Takes a failed reload; the text follows from [`SettingsApi::reload`].
    pub fn set_failure(&mut self, error: &ConfigError, api: Option<&dyn SettingsApi>) {
        self.failure = Some(Failure {
            error: error.clone(),
        });
        // Playtest #6: started with config.toml broken, its text came with
        // the config (read before the engine was up): show it now, like
        // a failed reload would.
        let is_config = error
            .path()
            .and_then(Path::file_name)
            .is_some_and(|n| n == crate::config::CONFIG_FILE);
        let text = self
            .config
            .as_ref()
            .and_then(|c| c.broken_sources.config.clone())
            .filter(|_| is_config);
        if let Some(t) = text {
            self.shown.clear();
            self.file = FileView::build(Some(&t));
            if self.file.unparseable.is_some() {
                let reason = self.file.unparseable.clone();
                self.file = FileView::build(None);
                self.file.unparseable = reason;
            }
            self.clamp_row();
        }
        if let (Some(api), Some(dir)) = (api, self.dir().map(Path::to_path_buf)) {
            self.reloads.insert(api.reload(dir));
        }
    }

    fn on_loaded(
        &mut self,
        request: RequestId,
        sources: Option<&crate::config::Sources>,
        result: &Result<Arc<Config>, ConfigError>,
    ) {
        if !self.reloads.remove(&request) {
            return;
        }
        if let Err(e) = result {
            let text = sources.map(|s| s.config.clone());
            self.failure = Some(Failure { error: e.clone() });
            self.shown.clear();
            if let Some(Some(t)) = text {
                self.file = FileView::build(Some(&t));
                // A file that does not parse shows the last good values.
                if self.file.unparseable.is_some() {
                    let reason = self.file.unparseable.clone();
                    let good = self.config.as_ref().and_then(|c| c.sources.config.clone());
                    self.file = FileView::build(good.as_deref());
                    self.file.unparseable = reason;
                }
            }
            self.clamp_row();
        }
    }

    /// Asks what is at the paths the shown section names (§4.5).
    fn ask_stats(&mut self, api: Option<&dyn SettingsApi>) {
        let Some(api) = api else { return };
        if self.section == SectionId::Wordlists {
            // §4.5: each path gets `✓` / `! not found` (a stat off the UI
            // thread).
            for (_, path) in self.wordlists() {
                if path.trim().is_empty() || self.stat_asked.contains(&path) {
                    continue;
                }
                self.stat_asked.insert(path.clone());
                api.stat(path);
            }
        }
        for s in self.plugins.registry.rows(self.section) {
            if !matches!(s.kind, Kind::Path { .. }) {
                continue;
            }
            let Some(path) = self.value(s).0.and_then(|v| v.as_str().map(str::to_owned)) else {
                continue;
            };
            if path.trim().is_empty() || self.stat_asked.contains(&path) {
                continue;
            }
            self.stat_asked.insert(path.clone());
            api.stat(path);
        }
    }

    // ---- selection -----------------------------------------------------------

    fn clamp_row(&mut self) {
        let rows = self.rows(self.section);
        if rows.get(self.row).is_none_or(|r| !r.selectable()) {
            self.row = rows.iter().position(Row::selectable).unwrap_or(0);
        }
    }

    /// Shows `section` with its first row selected.
    fn open_section(&mut self, section: SectionId, api: Option<&dyn SettingsApi>) {
        // PC2: leaving a plugin section closes what was open in it.
        if self.plugins.selected.take().is_some() {
            self.plugins.editor = None;
            self.plugins.shown = None;
            self.plugins.step = None;
            self.row = 0;
            self.scroll = 0;
            self.reveal = None;
            self.row_errors.clear();
        }
        if self.section != section {
            self.section = section;
            self.row = 0;
            self.scroll = 0;
            self.reveal = None;
            self.row_errors.clear();
            self.stat_asked.clear();
        }
        self.clamp_row();
        self.ask_stats(api);
        // BX-E: what the extension folders hold now.
        if section == SectionId::Browser {
            self.ext_refresh(api);
        }
    }

    /// Moves the selection to the next selectable row in direction `d`.
    fn move_row(&mut self, d: isize) {
        let rows = self.rows(self.section);
        let mut i = self.row;
        loop {
            let next = i.checked_add_signed(d);
            match next {
                Some(n) if n < rows.len() => {
                    i = n;
                    if rows.get(n).is_some_and(Row::selectable) {
                        self.select_row(n);
                        return;
                    }
                }
                _ => return,
            }
        }
    }

    fn select_row(&mut self, n: usize) {
        if n != self.row {
            self.reveal = None;
            self.keys.chip = 0;
        }
        self.row = n;
        self.keep_visible();
    }

    /// Scrolls so the selected row is on screen.
    fn keep_visible(&mut self) {
        let lines = render::lines(self, self.section);
        let Some(at) = lines.iter().position(|l| l.row == Some(self.row)) else {
            return;
        };
        let h = usize::from(self.view_rows.max(1));
        if at < self.scroll {
            self.scroll = at;
        } else if at >= self.scroll + h {
            self.scroll = at + 1 - h;
        }
    }

    fn move_section(&mut self, d: isize, api: Option<&dyn SettingsApi>) {
        use plugin::SectionRow;
        let list = self.section_list();
        let sel = self.selected_section_row();
        let Some(at) = list.iter().position(|s| *s == sel) else {
            return;
        };
        // A step larger than the list lands on its first or last section.
        let last = list.len().saturating_sub(1);
        let mut i = at
            .saturating_add_signed(d)
            .min(last)
            .saturating_add_signed(-d.signum());
        if d.unsigned_abs() <= 1 {
            i = at;
        }
        while let Some(n) = i.checked_add_signed(d.signum()).filter(|n| *n < list.len()) {
            i = n;
            match list.get(n) {
                Some(SectionRow::Builtin(s)) => self.open_section(*s, api),
                Some(SectionRow::Plugin(key)) => {
                    let key = key.clone();
                    self.open_plugin(&key);
                }
                _ => continue,
            }
            let h = usize::from(self.sec_rows.max(1));
            if n < self.sec_scroll {
                self.sec_scroll = n;
            } else if n >= self.sec_scroll + h {
                self.sec_scroll = n + 1 - h;
            }
            return;
        }
    }

    // ---- editing -------------------------------------------------------------

    /// Opens the inline input on the selected setting (`first`: a typed
    /// digit replaces the value).
    /// Opens the input on the selected wordlist's path, or the name step
    /// of `+ add wordlist` (§4.6).
    fn open_wordlist_input(&mut self, add: bool, cx: &mut ToolCx) {
        self.open_map_input(false, add, cx);
    }

    /// [`Self::open_wordlist_input`] for the wordlists or (`ext`) the
    /// browser extensions (BX-E).
    fn open_map_input(&mut self, ext: bool, add: bool, cx: &mut ToolCx) {
        if let Some(why) = self.read_only_reason() {
            cx.toast(
                crate::ui::ellipsize(&format!("Read-only · {why}"), 44),
                ToastLevel::Info,
            );
            return;
        }
        if add {
            self.input = Some(Input {
                target: Self::map_target(ext, ""),
                line: LineInput::default(),
                expect: None,
                error: None,
                conflict: None,
                adding: Some(Adding::Name),
                rule: None,
            });
            return;
        }
        let name = match self.selected() {
            Some(Row::Wordlist(name)) if !ext => name,
            Some(Row::Extension(name)) if ext => name,
            _ => return,
        };
        let target = Self::map_target(ext, &name);
        let path = self
            .map_entries_of(&target.path)
            .into_iter()
            .find(|(n, _)| *n == name)
            .map(|(_, p)| p)
            .unwrap_or_default();
        self.input = Some(Input {
            expect: self.expect_of(&target),
            target,
            line: LineInput::selected(&path),
            error: None,
            conflict: None,
            adding: None,
            rule: None,
        });
        self.live_check(cx);
    }

    /// Why `name` cannot be a new entry of the wordlists or (`ext`) the
    /// browser extensions.
    fn map_name_error(&self, ext: bool, name: &str) -> Option<String> {
        if ext {
            if !hexe_core::browser::user_ext::valid_name(name) {
                return Some("a name is 1-32 of letters, digits, - and _".to_owned());
            }
            if self.extensions().iter().any(|(n, _)| n == name) {
                return Some(format!("{name} already exists"));
            }
            return None;
        }
        let valid = !name.is_empty()
            && name.len() <= 64
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
            && !name.starts_with('-');
        if !valid {
            return Some("a name is 1-64 of a-z 0-9 _ - (actions name it)".to_owned());
        }
        if self.wordlists().iter().any(|(n, _)| n == name) {
            return Some(format!("{name} already exists"));
        }
        None
    }

    fn open_input(&mut self, first: Option<char>, cx: &mut ToolCx) {
        // F-KA-11 (ux-loop iter 2): a secret is typed masked, whatever
        // was shown before; the reveal key shows it on request.
        self.reveal = None;
        let Some(s) = self.selected_setting() else {
            return;
        };
        if let Some(why) = self.read_only_reason() {
            cx.toast(
                crate::ui::ellipsize(&format!("Read-only · {why}"), 44),
                ToastLevel::Info,
            );
            return;
        }
        let target = Target::of(s);
        let text = match first {
            Some(c) => c.to_string(),
            None => match self.value(s).0 {
                // A password does not belong there: saving takes it out.
                Some(Val::Str(v)) if upstream::is_address(s) => {
                    hexe_core::net::upstream::without_password(&v, "")
                }
                Some(Val::Str(v)) => v,
                Some(Val::Int(i)) => i.to_string(),
                Some(Val::Float(f)) => model::float(f),
                Some(Val::Bool(b)) => b.to_string(),
                Some(Val::Other(raw)) if s.is_list() => model::list_text(&raw).unwrap_or(raw),
                Some(Val::Other(raw)) => raw,
                None => String::new(),
            },
        };
        let line = if first.is_some() {
            LineInput::new(&text)
        } else {
            LineInput::selected(&text)
        };
        self.input = Some(Input {
            expect: self.expect_of(&target),
            target,
            line,
            error: None,
            conflict: None,
            adding: None,
            rule: None,
        });
        self.live_check(cx);
    }

    /// The op the input's text writes.
    fn input_op(&self) -> Option<(Target, EditOp)> {
        let i = self.input.as_ref()?;
        let text = i.line.text();
        if let Some(rule) = i.rule {
            return self.rule_input_op(rule, text);
        }
        if is_map(&i.target.path) && i.target.setting.is_none() {
            // The name step writes nothing; a path is a string (an empty
            // one removes the entry).
            if i.adding == Some(Adding::Name) {
                return None;
            }
            let t = text.trim();
            let op = if t.is_empty() {
                EditOp::Remove
            } else {
                EditOp::Set(EditValue::Str(t.to_owned()))
            };
            return Some((i.target.clone(), op));
        }
        let s = i.target.setting?;
        let t = text.trim();
        let val = match s.kind {
            // SC2: a list row's comma-separated text is a TOML array; an
            // empty one removes the key (its default is none).
            // A list with a default of its own (B8: `[proxy] history_hide`)
            // has an empty value that differs from it: `[]` is written.
            Kind::Str { .. } if s.is_list() => Val::Other(if t.is_empty() && s.unset.is_some() {
                String::new()
            } else {
                model::list_toml(t)
            }),
            Kind::Int { .. } => t
                .parse::<i64>()
                .map_or_else(|_| Val::Other(t.to_owned()), Val::Int),
            Kind::Float { .. } => t
                .parse::<f64>()
                .map_or_else(|_| Val::Other(t.to_owned()), Val::Float),
            Kind::AutoOrInt { .. } => match t.parse::<i64>() {
                Ok(n) => Val::Int(n),
                Err(_) if t.chars().all(|c| c.is_ascii_alphanumeric()) => Val::Str(t.to_owned()),
                Err(_) => Val::Other(t.to_owned()),
            },
            Kind::Bool => match t {
                "true" | "on" => Val::Bool(true),
                "false" | "off" => Val::Bool(false),
                _ => Val::Other(t.to_owned()),
            },
            _ => Val::Str(text.to_owned()),
        };
        let op = match (&val, s.unset) {
            (Val::Other(raw), _) if raw.is_empty() => EditOp::Remove,
            (Val::Str(v), Some(_)) if v.is_empty() => EditOp::Remove,
            _ => model::op_for(s, &val),
        };
        Some((i.target.clone(), op))
    }

    /// Queues the live check of the open input. The new-wordlist name check
    /// is cheap and runs at once; the value dry-run re-parses the whole
    /// config, so it is debounced ([`LIVE_DEBOUNCE`], QA-173) and run by
    /// [`Self::flush_live_check`] once typing settles.
    fn live_check(&mut self, cx: &mut ToolCx) {
        if self.plugin_input_open() {
            self.plugin_live_check();
            return;
        }
        if let Some(i) = self
            .input
            .as_ref()
            .filter(|i| i.adding == Some(Adding::Name))
        {
            let name = i.line.text().trim().to_owned();
            let ext = is_ext_map(&i.target.path);
            let err = if name.is_empty() {
                None
            } else {
                self.map_name_error(ext, &name)
            };
            if let Some(i) = self.input.as_mut() {
                i.error = err;
            }
            self.live_due = None;
            return;
        }
        if self.input_op().is_none() {
            self.live_due = None;
            return;
        }
        self.live_due = Some(cx.now() + LIVE_DEBOUNCE);
    }

    /// Runs the debounced value dry-run of the open input (QA-173).
    fn flush_live_check(&mut self) {
        self.live_due = None;
        let Some((target, op)) = self.input_op() else {
            return;
        };
        #[cfg(test)]
        {
            self.live_checks += 1;
        }
        let err = self.check(&target, &op, &[]).err();
        if let Some(i) = self.input.as_mut() {
            i.error = err;
        }
    }

    /// `Enter` in the input: commit if valid (asks first when unsafe).
    fn commit_input(&mut self, api: Option<&dyn SettingsApi>, cx: &mut ToolCx) {
        // F-KA-11: an entered secret is masked as soon as it is entered.
        self.reveal = None;
        if self.plugin_input_open() {
            self.plugin_commit_input(false, api, cx);
            return;
        }
        // `+ add wordlist`, step 1: a valid new name moves to the path.
        if let Some(i) = self
            .input
            .as_ref()
            .filter(|i| i.adding == Some(Adding::Name))
        {
            let name = i.line.text().trim().to_owned();
            let ext = is_ext_map(&i.target.path);
            if let Some(e) = self.map_name_error(ext, &name) {
                if let Some(i) = self.input.as_mut() {
                    i.error = Some(e);
                }
                return;
            }
            self.input = Some(Input {
                target: Self::map_target(ext, &name),
                line: LineInput::default(),
                expect: None,
                error: None,
                conflict: None,
                adding: Some(Adding::Path),
                rule: None,
            });
            return;
        }
        if self
            .input
            .as_ref()
            .is_some_and(|i| i.adding == Some(Adding::Path) && i.line.text().trim().is_empty())
        {
            if let Some(i) = self.input.as_mut() {
                i.error = Some(if is_ext_map(&i.target.path) {
                    "Type the extension's folder".to_owned()
                } else {
                    "Type the wordlist's path".to_owned()
                });
            }
            return;
        }
        let Some((target, op)) = self.input_op() else {
            self.input = None;
            return;
        };
        let Some(input) = self.input.clone() else {
            return;
        };
        if let Err(msg) = self.check(&target, &op, &[]) {
            if let Some(i) = self.input.as_mut() {
                i.error = Some(msg);
            }
            return;
        }
        // A rule's text is not the list's: it does not reopen from it.
        let origin = match input.rule {
            Some(_) => Origin::OneShot,
            None => Origin::Input(input.line.text().to_owned()),
        };
        let expect = match &input.conflict {
            // An explicit overwrite: expect what the file holds now.
            Some(now) => now.clone(),
            None => input.expect.clone(),
        };
        self.input = None;
        let write = Write {
            target,
            op,
            origin,
            expect,
            also: Vec::new(),
            say: None,
        };
        if !self.commit(write, api, cx) {
            self.input = Some(input);
        }
    }

    /// A click elsewhere while the input is open (§4.9): commit if valid.
    fn leave_input(&mut self, api: Option<&dyn SettingsApi>, cx: &mut ToolCx) {
        if self.plugin_input_open() {
            self.plugin_commit_input(true, api, cx);
            return;
        }
        // A half-typed new wordlist is dropped, never written.
        if self.input.as_ref().is_some_and(|i| i.adding.is_some()) {
            self.input = None;
            return;
        }
        let Some((target, op)) = self.input_op() else {
            self.input = None;
            return;
        };
        let Some(input) = self.input.take() else {
            return;
        };
        if let Err(msg) = self.check(&target, &op, &[]) {
            cx.toast(
                crate::ui::ellipsize(&format!("Not saved · {msg}"), 44),
                ToastLevel::Warn,
            );
            return;
        }
        if let (Some(s), EditOp::Set(v)) = (target.setting, &op) {
            if guard_trips(s, &Val::landing(v)).is_some() {
                cx.toast("Not saved · Enter asks first", ToastLevel::Warn);
                return;
            }
        }
        let origin = match input.rule {
            Some(_) => Origin::OneShot,
            None => Origin::Input(input.line.text().to_owned()),
        };
        let expect = input.conflict.clone().unwrap_or(input.expect.clone());
        let write = Write {
            target,
            op,
            origin,
            expect,
            also: Vec::new(),
            say: None,
        };
        let _ = self.commit(write, api, cx);
    }

    fn input_action(
        &mut self,
        action: &Action,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) -> Handled {
        // Undo while typing drops the typing (nothing was written yet).
        if matches!(action, Action::Settings(SettingsCmd::Undo)) {
            self.input = None;
            return Handled::Yes;
        }
        // K4: in a wordlist's path Tab completes; a click on a listed name
        // takes it. Shift+Tab (and Tab with nothing to complete) leaves the
        // field.
        if self.completes_path()
            && crate::dispatch::completes(&crate::ui::roles::field::PATH, action)
            && self.complete_path(api)
        {
            return Handled::Yes;
        }
        // QA-2916: leaving by Tab or Shift+Tab ends the input as a click
        // elsewhere does (commit if valid, §4.9), then the focus moves.
        // The pane focus moved while the field stayed open and kept taking
        // the typing: two owners of the keyboard.
        if matches!(action, Action::FocusNext | Action::FocusPrev) {
            let dropped = self
                .input
                .as_ref()
                .is_some_and(|i| i.adding.is_some() && !i.line.text().is_empty());
            self.leave_input(api, cx);
            if dropped {
                // A new wordlist is only written by Enter; say it went.
                cx.toast("New wordlist dropped · not saved", ToastLevel::Info);
            }
            return Handled::No;
        }
        if let Action::Settings(SettingsCmd::PathPick(n)) = action {
            self.path_pick(*n, cx);
            return Handled::Yes;
        }
        // The press on a listed name is not a click away from the field:
        // its release picks the name.
        if let Action::Click(at) | Action::DoubleClick(at) = action {
            if matches!(
                &at.target,
                Some(HitTarget::Button(a))
                    if matches!(**a, Action::Settings(SettingsCmd::PathPick(_)))
            ) {
                return Handled::Yes;
            }
        }
        // Clicks leave the input (commit if valid) and then act.
        if matches!(
            action,
            Action::Click(_) | Action::DoubleClick(_) | Action::ContextMenuAt(_)
        ) || matches!(action, Action::Settings(c) if !matches!(c, SettingsCmd::Edit))
        {
            self.leave_input(api, cx);
            return Handled::No;
        }
        let Some(input) = self.input.as_mut() else {
            return Handled::No;
        };
        match input.line.handle(action) {
            InputOutcome::Commit => self.commit_input(api, cx),
            InputOutcome::Cancel => self.input = None,
            InputOutcome::Edited => self.live_check(cx),
            InputOutcome::Ignored => {
                if matches!(action, Action::Settings(SettingsCmd::Edit)) {
                    self.commit_input(api, cx);
                } else {
                    return Handled::No;
                }
            }
        }
        Handled::Yes
    }

    /// `→`/`←` (`big`: ×10) on the selected setting.
    fn step(&mut self, forward: bool, big: bool, wrap: bool, cx: &mut ToolCx) {
        if self.plugin_field().is_some() {
            self.with_api(cx, |t, api, cx| t.plugin_step(forward, big, wrap, api, cx));
            return;
        }
        let Some(s) = self.selected_setting() else {
            self.read_only_toast(cx);
            return;
        };
        if self.read_only_reason().is_some() {
            self.read_only_toast(cx);
            return;
        }
        let (current, _) = self.value(s);
        let next = match (s.kind, current) {
            // A bool step is one write at once (the caller sends it).
            (Kind::Bool, _) => None,
            (Kind::Enum(choices), _) => {
                let now = self.canonical(s);
                let at = now
                    .as_deref()
                    .and_then(|v| choices.iter().position(|c| c.value == v));
                step_choice(choices, at, forward, wrap)
                    .and_then(|i| choices.get(i))
                    .map(|c| Val::Str(c.value.to_owned()))
            }
            (Kind::Int { min, max, step, .. }, v) => {
                let n = match v {
                    Some(Val::Int(n)) => n.clamp(min, max),
                    _ => min,
                };
                let by = if big { step * 10 } else { step };
                let next = if forward {
                    n.saturating_add(by)
                } else {
                    n.saturating_sub(by)
                };
                Some(Val::Int(next.clamp(min, max)))
            }
            (Kind::Float { min, max, step }, v) => {
                let n = match v {
                    Some(Val::Float(f)) if f.is_finite() => f.clamp(min, max),
                    _ => min,
                };
                let by = if big { step * 10.0 } else { step };
                let next = if forward { n + by } else { n - by };
                Some(Val::Float(((next * 100.0).round() / 100.0).clamp(min, max)))
            }
            (Kind::AutoOrInt { min, max }, v) => match v {
                Some(Val::Int(n)) => {
                    let by = if big { 100 } else { 10 };
                    let next = if forward {
                        n.saturating_add(by)
                    } else {
                        n.saturating_sub(by)
                    };
                    Some(Val::Int(next.clamp(min, max)))
                }
                _ if forward => Some(Val::Int(1280)),
                _ => None,
            },
            _ => None,
        };
        let Some(next) = next else { return };
        if self.value(s).0.as_ref() == Some(&next) {
            return;
        }
        self.step = Some(StepRun {
            setting: s,
            value: next,
            due: cx.now() + STEP_DEBOUNCE,
        });
    }

    fn read_only_toast(&self, cx: &mut ToolCx) {
        cx.toast_keys(
            "Read-only here · {settings.open_file} copies the path",
            ToastLevel::Info,
        );
    }

    /// Writes a due step run.
    fn flush_step(&mut self, api: Option<&dyn SettingsApi>, cx: &mut ToolCx) {
        self.plugin_flush_step(api, cx);
        let Some(run) = self.step.take() else { return };
        let w = self.write_value(run.setting, &run.value, Origin::OneShot);
        let _ = self.commit(w, api, cx);
    }

    /// Toggles the selected bool / next enum value (wrapping).
    fn toggle(&mut self, api: Option<&dyn SettingsApi>, cx: &mut ToolCx) {
        if let Some(Row::Rule(i)) = self.selected() {
            self.rule_toggle(i, api, cx);
            return;
        }
        if let Some(Row::Extension(name)) = self.selected() {
            self.ext_toggle(&name, api, cx);
            return;
        }
        if self.plugin_field().is_some() {
            self.plugin_toggle(api, cx);
            return;
        }
        let Some(s) = self.selected_setting() else {
            self.read_only_toast(cx);
            return;
        };
        match s.kind {
            Kind::Bool => {
                let on = matches!(self.value(s).0, Some(Val::Bool(true)));
                let w = self.write_value(s, &Val::Bool(!on), Origin::OneShot);
                let _ = self.commit(w, api, cx);
            }
            Kind::Enum(_) => {
                self.step(true, false, true, cx);
                self.flush_step(api, cx);
            }
            Kind::AutoOrInt { .. } => {
                let v = match self.value(s).0 {
                    Some(Val::Int(_)) => Val::Str("auto".to_owned()),
                    _ => Val::Int(1280),
                };
                let w = self.write_value(s, &v, Origin::OneShot);
                let _ = self.commit(w, api, cx);
            }
            _ => self.open_input(None, cx),
        }
    }

    /// Reset to default; on an unknown key, removes it.
    fn reset(&mut self, api: Option<&dyn SettingsApi>, cx: &mut ToolCx) {
        if let Some(Row::Rule(_)) = self.selected() {
            self.rule_delete(false, api, cx);
            return;
        }
        match self.selected() {
            Some(Row::UpstreamRule(i)) => return self.remove_upstream_rule(i, api, cx),
            Some(Row::UpstreamPassword(i)) => return self.ask_remove_password(i, cx),
            _ => {}
        }
        // BX-E: a removed extension is turned off in the project too.
        if let (Some(Row::Extension(name)), Some(api)) = (self.selected(), api) {
            if self.ext_view(&name).is_some_and(|v| v.on) {
                api.browser_ext_set(self.ext_catalogue(), name, false);
            }
        }
        if self.on_api_key_row() {
            self.remove_api_key(false, api, cx);
            return;
        }
        // PC2: a plugin secret asks first and leaves the keychain.
        if self.plugin_reset(false, api, cx) {
            return;
        }
        let Some(target) = self.selected_target() else {
            self.read_only_toast(cx);
            return;
        };
        if self.expect_of(&target).is_none() {
            cx.toast(
                crate::ui::ellipsize(&format!("{} is already the default", target.label), 44),
                ToastLevel::Info,
            );
            return;
        }
        self.step = None;
        let w = Write {
            expect: self.expect_of(&target),
            target,
            op: EditOp::Remove,
            origin: Origin::Reset,
            also: Vec::new(),
            say: None,
        };
        let _ = self.commit(w, api, cx);
    }

    fn undo_last(&mut self, api: Option<&dyn SettingsApi>, cx: &mut ToolCx) {
        let Some(u) = self.undo.pop() else {
            cx.toast("Nothing to undo", ToastLevel::Info);
            return;
        };
        let op_of = |before: &Option<String>| match before {
            // The rules' comments come back with them.
            Some(raw) if u.target.setting.is_some_and(upstream::is_rules) => {
                EditOp::Set(EditValue::Lines(raw.clone()))
            }
            Some(raw) => EditOp::Set(EditValue::Raw(raw.clone())),
            None => EditOp::Remove,
        };
        // QA-331: the forward bind migrated a legacy entry (e.g. wrote
        // `[recast] recast.cast` and removed `[repeater] repeater.send`).
        // Restoring that legacy spelling verbatim would re-introduce the
        // deprecation warning the dry run now rejects, so fold the legacy
        // also's old value into the canonical entry instead: the binding
        // returns to what it was, without the legacy name coming back.
        let main_key = canonical_keymap_key(&u.target);
        let mut folded: Option<String> = None;
        let mut also: Vec<Also> = Vec::new();
        for (target, before, after) in &u.also {
            let same_action = u.target.file == ConfigFile::Keymap
                && u.before.is_none()
                && canonical_keymap_key(target) == main_key;
            match (same_action, before) {
                (true, Some(value)) if folded.is_none() => folded = Some(value.clone()),
                _ => also.push(Also {
                    target: target.clone(),
                    op: op_of(before),
                    before: after.clone(),
                }),
            }
        }
        // Undo of a removal: put the whole line back in its old place with
        // its comment, not a bare value at the table's end (QA-208).
        let op = match (&folded, &u.restore, &u.before) {
            (Some(value), _, _) => EditOp::Set(EditValue::Raw(value.clone())),
            (None, Some(r), Some(_)) => EditOp::Restore(Box::new(r.clone())),
            _ => op_of(&u.before),
        };
        let w = Write {
            target: u.target.clone(),
            op,
            origin: Origin::Undo,
            expect: u.after.clone(),
            also,
            say: None,
        };
        let _ = self.commit_with(w, Some(u), api, cx);
    }

    fn toggle_reveal(&mut self, cx: &mut ToolCx) {
        if self.plugin_field().is_some() {
            self.with_api(cx, |t, api, cx| t.plugin_reveal(api, cx));
            return;
        }
        let Some(s) = self.selected_setting().filter(|s| s.kind == Kind::Secret) else {
            cx.toast("Nothing to show here", ToastLevel::Info);
            return;
        };
        let dotted = s.dotted();
        if self.revealed(&dotted) {
            self.reveal = None;
        } else {
            self.reveal = Some((dotted, cx.now() + REVEAL_FOR));
        }
    }

    /// Copies the selected value (secrets only while shown).
    fn copy_value(&self, cx: &mut ToolCx) {
        match self.selected() {
            Some(Row::Plugin(_)) => self.plugin_copy(cx),
            Some(Row::Setting(s)) => {
                if s.kind == Kind::Secret && !self.revealed(&s.dotted()) {
                    cx.toast_keys(
                        "Token hidden · {settings.reveal} shows it first",
                        ToastLevel::Info,
                    );
                    return;
                }
                let text = match self.value(s).0 {
                    Some(Val::Str(v)) => upstream::shown_text(s, &v),
                    Some(Val::Int(i)) => i.to_string(),
                    Some(Val::Float(f)) => model::float(f),
                    Some(Val::Bool(b)) => b.to_string(),
                    Some(Val::Other(r)) => r,
                    None => String::new(),
                };
                cx.request(AppRequest::Copy {
                    text,
                    what: "value",
                });
            }
            Some(Row::UpstreamRule(i)) => {
                if let Some(text) = self.rule_views().get(i).map(|r| r.shown.clone()) {
                    cx.request(AppRequest::Copy { text, what: "rule" });
                }
            }
            Some(Row::Entry { copy, .. }) => cx.request(AppRequest::Copy {
                text: copy,
                what: "value",
            }),
            Some(Row::Extension(name)) => {
                if let Some((_, path)) = self.extensions().into_iter().find(|(n, _)| *n == name) {
                    cx.request(AppRequest::Copy {
                        text: path,
                        what: "path",
                    });
                }
            }
            Some(Row::Wordlist(name)) => {
                if let Some((_, path)) = self.wordlists().into_iter().find(|(n, _)| *n == name) {
                    cx.request(AppRequest::Copy {
                        text: path,
                        what: "path",
                    });
                }
            }
            Some(Row::Unknown(i)) => {
                if let Some(u) = self.file.unknown.get(i) {
                    cx.request(AppRequest::Copy {
                        text: u.raw.clone(),
                        what: "value",
                    });
                }
            }
            _ => cx.toast("Nothing to copy here", ToastLevel::Info),
        }
    }

    fn copy_key(&self, cx: &mut ToolCx) {
        match self.selected_target() {
            Some(t) => cx.request(AppRequest::Copy {
                text: t.dotted(),
                what: "key",
            }),
            None => cx.toast("No setting selected", ToastLevel::Info),
        }
    }

    fn copy_path(&self, file: bool, cx: &mut ToolCx) {
        match self.dir() {
            Some(d) => {
                let p = if file && self.section == SectionId::Keymap {
                    d.join(crate::config::KEYMAP_FILE)
                } else if file {
                    d.join(crate::config::CONFIG_FILE)
                } else {
                    d.to_path_buf()
                };
                cx.request(AppRequest::Copy {
                    text: p.display().to_string(),
                    what: "path",
                });
            }
            None => cx.toast("No config directory", ToastLevel::Info),
        }
    }

    /// `Enter` on the selected row.
    fn edit(&mut self, api: Option<&dyn SettingsApi>, cx: &mut ToolCx) -> Handled {
        match self.selected() {
            Some(Row::Setting(s)) => match s.kind {
                Kind::Bool => self.toggle(api, cx),
                Kind::Enum(_) => self.value_menu(s, cx),
                _ => self.open_input(None, cx),
            },
            Some(Row::Plugin(_)) => self.plugin_edit(api, cx),
            Some(Row::Rule(_)) => self.rule_form_open(false, api, cx),
            Some(Row::Button(b, _)) => return self.button(b, api, cx),
            Some(Row::Tip(n)) => {
                return Handled::Instead(Action::Tutorial(crate::tutorial::TutorialCmd::TipBox(n)))
            }
            Some(Row::Wordlist(_)) => self.open_wordlist_input(false, cx),
            Some(Row::Extension(_)) => self.open_map_input(true, false, cx),
            Some(Row::ApiKey) => self.open_api_key(cx),
            Some(Row::UpstreamRule(i)) => self.open_upstream_rule(i, cx),
            Some(Row::UpstreamPassword(i)) => self.open_upstream_password(i, cx),
            Some(Row::Problem(i)) => self.jump(i, api, cx),
            Some(Row::Unknown(_)) => cx.toast_keys(
                "Unknown key · {settings.reset} removes it",
                ToastLevel::Info,
            ),
            Some(Row::Entry { .. }) => self.read_only_toast(cx),
            _ => {}
        }
        Handled::Yes
    }

    fn button(&mut self, b: ButtonId, api: Option<&dyn SettingsApi>, cx: &mut ToolCx) -> Handled {
        match b {
            ButtonId::AddRule => self.rule_form_open(true, api, cx),
            ButtonId::PauseRules => self.rules_pause(api, cx),
            ButtonId::AllowRules => self.rules_consent(false, api, cx),
            ButtonId::CopyDir => self.copy_path(false, cx),
            ButtonId::CopyFile => self.copy_path(true, cx),
            ButtonId::ShowKeys => return Handled::Instead(Action::Help),
            ButtonId::Reset => self.reset(api, cx),
            ButtonId::TestUpstream => self.test_upstream(api, cx),
            ButtonId::AddUpstreamRule => self.add_upstream_rule(cx),
            ButtonId::AddWordlist => self.open_wordlist_input(true, cx),
            ButtonId::AddExtension => self.open_map_input(true, true, cx),
            ButtonId::AllowExtensions => self.ext_consent(api, cx),
            ButtonId::ChooseTerminal => {
                return Handled::Instead(Action::Terminal(
                    crate::onboarding::terminal::TermCmd::Choose,
                ))
            }
            ButtonId::ChooseColours => {
                return Handled::Instead(Action::Colours(
                    crate::onboarding::colours::ColCmd::Choose,
                ))
            }
            ButtonId::OpenSetup => {
                return Handled::Instead(Action::Setup(crate::setup::SetupCmd::Open))
            }
            ButtonId::AllTips => {
                let on = self.tutorial_rows.tips.iter().all(|r| r.on);
                return Handled::Instead(Action::Tutorial(crate::tutorial::TutorialCmd::TipsAll(
                    !on,
                )));
            }
            ButtonId::StartTutorial => {
                return Handled::Instead(Action::Tutorial(crate::tutorial::TutorialCmd::Start))
            }
            ButtonId::OpenExample => return Handled::Instead(Action::ExampleOpen),
            ButtonId::Practice => {
                return Handled::Instead(Action::Tutorial(crate::tutorial::TutorialCmd::Practice))
            }
            ButtonId::ResetTutorial => {
                return Handled::Instead(Action::Tutorial(crate::tutorial::TutorialCmd::Reset))
            }
            ButtonId::TestModel => self.test_model(api, cx),
            ButtonId::UseModel(i) => self.use_model(i, api, cx),
            ButtonId::ApprenticeStart => {
                return Handled::Instead(Action::Apprentice(
                    crate::apprentice::ApprenticeCmd::Start,
                ))
            }
            // The app asks before every Tier 2 start (user decision
            // 2026-12-06), wherever it comes from.
            ButtonId::ApprenticeStartTier2 => {
                return Handled::Instead(Action::Apprentice(
                    crate::apprentice::ApprenticeCmd::StartTier2,
                ));
            }
            ButtonId::ApprenticeStop => {
                return Handled::Instead(Action::Apprentice(crate::apprentice::ApprenticeCmd::Halt))
            }
        }
        Handled::Yes
    }

    /// What `Enter` on problem `p` does (`Enter goes to Display › Theme`,
    /// `Not a setting · fix it in keymap.toml`; UX §16.5).
    pub fn problem_outcome(&self, p: &model::Problem) -> String {
        match &p.jump {
            Some((section, key)) => {
                let label = self
                    .plugins
                    .registry
                    .find_dotted(key)
                    .map_or_else(|| key.clone(), |s| s.label.to_owned());
                format!("Enter goes to {} › {label}", section.title())
            }
            None if p.plugin.is_some() => "Enter goes to the plugin's setting".to_owned(),
            None => format!("Not a setting · fix it in {}", problem_file(p)),
        }
    }

    fn jump(&mut self, i: usize, api: Option<&dyn SettingsApi>, cx: &mut ToolCx) {
        let problems = self.problems();
        if let Some((key, field)) = problems.get(i).and_then(|p| p.plugin.clone()) {
            self.jump_plugin(&key, Some(&field));
            return;
        }
        let Some((section, key)) = problems.get(i).and_then(|p| p.jump.clone()) else {
            let file = problems.get(i).map_or("config.toml", problem_file);
            cx.toast(
                crate::ui::ellipsize(&format!("Not a setting · fix it in {file}"), 44),
                ToastLevel::Info,
            );
            return;
        };
        self.open_section(section, api);
        let rows = self.rows(section);
        let at = rows.iter().position(|r| match r {
            Row::Setting(s) => s.dotted() == key,
            Row::Unknown(u) => self.file.unknown.get(*u).is_some_and(|u| u.dotted() == key),
            _ => false,
        });
        if let Some(at) = at {
            self.select_row(at);
        }
        self.panes.set_focus(FIELDS);
    }

    /// The value menu of an enum (§4.2): every choice with its doc.
    fn value_menu(&mut self, s: &'static Setting, cx: &mut ToolCx) {
        let Kind::Enum(choices) = s.kind else { return };
        if self.read_only_reason().is_some() {
            self.read_only_toast(cx);
            return;
        }
        let now = self.canonical(s);
        // PC7: the plugins' providers after the built-ins (§6.9), one
        // column with them.
        let providers: Vec<(String, String)> = if is_oracle_backend(s) {
            self.oracle_providers
                .iter()
                .map(|p| {
                    (
                        format!("◇ {}", crate::ui::escape::escaped_text(&p.title)),
                        p.backend_value(),
                    )
                })
                .collect()
        } else {
            Vec::new()
        };
        let w = choices
            .iter()
            .map(|c| crate::ui::width(c.value))
            .chain(providers.iter().map(|(l, _)| crate::ui::width(l)))
            .max()
            .unwrap_or(0);
        let entries: Vec<Entry> = choices
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let pad = usize::from(w.saturating_sub(crate::ui::width(c.value)));
                let label = format!("{}{}   {}", c.value, " ".repeat(pad), c.doc);
                let item = Item::new(Action::Settings(SettingsCmd::MenuPick(i)))
                    .label(label)
                    .checked(now.as_deref() == Some(c.value));
                match c.unavailable {
                    Some(why) => item.enabled_if(false, why).into(),
                    None => item.into(),
                }
            })
            .collect();
        let mut entries = entries;
        for (i, ((label, value), p)) in providers.iter().zip(&self.oracle_providers).enumerate() {
            let pad = usize::from(w.saturating_sub(crate::ui::width(label)));
            entries.push(
                Item::new(Action::Settings(SettingsCmd::MenuPick(choices.len() + i)))
                    .label(format!(
                        "{label}{}   plugin {}",
                        " ".repeat(pad),
                        p.plugin_id
                    ))
                    .checked(now.as_deref() == Some(value.as_str()))
                    .into(),
            );
        }
        let mut menu = Menu::new(entries);
        menu.select_first();
        if let Some(p) = self.row_cell() {
            menu = menu.at(p);
        }
        cx.request(AppRequest::OpenOverlay(Box::new(
            crate::app::Overlay::Menu(menu),
        )));
    }

    /// Screen cell of the selected row's value, from the last frame.
    fn row_cell(&self) -> Option<Position> {
        let lines = render::lines(self, self.section);
        let at = lines.iter().position(|l| l.row == Some(self.row))?;
        let y = at.checked_sub(self.scroll)?;
        let y = u16::try_from(y).ok()?;
        (y < self.view_area.height)
            .then(|| Position::new(self.view_area.x + 2, self.view_area.y + y))
    }

    fn pick(&mut self, row: usize, choice: usize, api: Option<&dyn SettingsApi>, cx: &mut ToolCx) {
        self.select_row(row);
        if self.plugin_field().is_some() {
            self.plugin_pick(choice, api, cx);
            return;
        }
        let Some(s) = self.selected_setting() else {
            return;
        };
        let Kind::Enum(choices) = s.kind else { return };
        if is_oracle_backend(s) && choice >= choices.len() {
            let Some(p) = self.oracle_providers.get(choice - choices.len()) else {
                return;
            };
            let value = p.backend_value();
            if self.canonical(s).as_deref() == Some(value.as_str()) {
                return;
            }
            let w = self.write_value(s, &Val::Str(value), Origin::OneShot);
            let _ = self.commit(w, api, cx);
            return;
        }
        let Some(c) = choices.get(choice) else { return };
        if let Some(why) = c.unavailable {
            cx.toast(
                crate::ui::ellipsize(&format!("{} · {why}", c.value), 44),
                ToastLevel::Info,
            );
            return;
        }
        if self.canonical(s).as_deref() == Some(c.value) {
            return;
        }
        let w = self.write_value(s, &Val::Str(c.value.to_owned()), Origin::OneShot);
        let _ = self.commit(w, api, cx);
    }

    /// The row and pane a mouse position hits.
    fn row_hit(at: &MouseAt) -> Option<(usize, usize)> {
        match at.target.as_ref()? {
            HitTarget::Row { pane, row, .. } => Some((*pane, usize::try_from(*row).ok()?)),
            _ => None,
        }
    }

    /// The whole action handler, with an explicit api (tests).
    pub fn handle_with(
        &mut self,
        action: &Action,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) -> Handled {
        self.now = Some(cx.now());
        if let Some(api) = api {
            self.oracle_providers = api.oracle_providers();
        }
        // Rule 12: the wordlist path's completion (the role's action);
        // with nothing to complete it is the Tab it rides.
        if matches!(action, Action::FieldComplete) {
            if self.complete_path(api) {
                return Handled::Yes;
            }
            return self.handle_with(&Action::FocusNext, api, cx);
        }
        if self.find.is_some() {
            if let Some(h) = self.find_action(action) {
                return h;
            }
        }
        if self.api_key.input.is_some() {
            if let Handled::Yes = self.api_key_action(action, api, cx) {
                return Handled::Yes;
            }
        }
        if self.upstream.input.is_some() {
            if let Handled::Yes = self.upstream_password_action(action, api, cx) {
                return Handled::Yes;
            }
        }
        if self.plugins.editor.is_some() {
            if let Some(h) = self.editor_action(action, api, cx) {
                return h;
            }
        }
        // MR: the open rule form takes every key; the rule commands run
        // here from anywhere.
        if let Some(h) = self.rule_form_action(action, api, cx) {
            return h;
        }
        if let Action::Rules(cmd) = action {
            return self.rules_command(*cmd, api, cx);
        }
        if let Action::BrowserExt(cmd) = action {
            return self.ext_command(*cmd, api, cx);
        }
        if self.input.is_some() {
            if let Handled::Yes = self.input_action(action, api, cx) {
                return Handled::Yes;
            }
        }
        if self.section == SectionId::Keymap && self.plugins.selected.is_none() {
            if let Some(h) = self.keys_action(action, api, cx) {
                return h;
            }
        }
        let fields = self.focus() == FIELDS;
        match action {
            Action::Settings(cmd) => return self.command(*cmd, api, cx),
            Action::FocusNext | Action::FocusPrev => {
                self.flush_step(api, cx);
                let other = if fields { SECTIONS } else { FIELDS };
                self.panes.set_focus(other);
            }
            Action::ScrollUp if fields => self.move_row(-1),
            Action::ScrollDown if fields => self.move_row(1),
            Action::ScrollUp => self.move_section(-1, api),
            Action::ScrollDown => self.move_section(1, api),
            Action::ScrollTop | Action::PageUp if fields => {
                let d = if *action == Action::ScrollTop {
                    -10_000
                } else {
                    -10
                };
                for _ in 0..(-d) {
                    let before = self.row;
                    self.move_row(-1);
                    if before == self.row {
                        break;
                    }
                }
            }
            Action::ScrollBottom | Action::PageDown if fields => {
                let d = if *action == Action::ScrollBottom {
                    10_000
                } else {
                    10
                };
                for _ in 0..d {
                    let before = self.row;
                    self.move_row(1);
                    if before == self.row {
                        break;
                    }
                }
            }
            Action::ScrollTop | Action::PageUp => self.move_section(-100, api),
            Action::ScrollBottom | Action::PageDown => self.move_section(100, api),
            Action::Confirm if !fields => {
                self.panes.set_focus(FIELDS);
            }
            Action::Confirm => return self.edit(api, cx),
            Action::Cancel if fields => {
                if self.step.is_some() {
                    self.flush_step(api, cx);
                }
                self.panes.set_focus(SECTIONS);
            }
            Action::Copy if fields => self.copy_value(cx),
            // Q8: find a setting by typing (any section).
            Action::Search => self.open_find(),
            // The terminal lost focus: a shown secret hides (§4.8).
            Action::FocusChanged(false) => self.reveal = None,
            Action::Key(KeyChord { mods, key }) if *mods == Mods::NONE => match key {
                Key::Right if !fields => {
                    self.panes.set_focus(FIELDS);
                }
                // UX-02-08 #6: Left on a row it does not step goes back to
                // the section list, as Esc does.
                Key::Left
                    if fields
                        && !self.plugin_field().is_some_and(|(_, f)| {
                            !f.secret && crate::ui::kit::form::steppable(&f.kind)
                        })
                        && !self.selected_setting().is_some_and(|s| {
                            matches!(
                                s.kind,
                                Kind::Enum(_)
                                    | Kind::Int { .. }
                                    | Kind::Float { .. }
                                    | Kind::AutoOrInt { .. }
                            )
                        }) =>
                {
                    self.panes.set_focus(SECTIONS);
                }
                Key::Char(c) if fields && (c.is_ascii_digit() || *c == '-' || *c == '.') => {
                    if self.plugin_field().is_some_and(|(_, f)| {
                        !f.secret
                            && matches!(
                                f.kind,
                                hexe_core::field::FieldKind::Int { .. }
                                    | hexe_core::field::FieldKind::Float { .. }
                            )
                    }) {
                        self.plugin_open_input(Some(*c), cx);
                    } else if self.selected_setting().is_some_and(|s| {
                        matches!(
                            s.kind,
                            Kind::Int { .. } | Kind::Float { .. } | Kind::AutoOrInt { .. }
                        )
                    }) {
                        self.open_input(Some(*c), cx);
                    }
                }
                _ => return Handled::No,
            },
            Action::Click(at) | Action::DoubleClick(at) => {
                let double = matches!(action, Action::DoubleClick(_));
                match Self::row_hit(at) {
                    Some((SECTIONS, row)) => {
                        self.panes.set_focus(SECTIONS);
                        match self.section_list().get(row) {
                            Some(plugin::SectionRow::Builtin(s)) => self.open_section(*s, api),
                            Some(plugin::SectionRow::Plugin(key)) => {
                                let key = key.clone();
                                self.open_plugin(&key);
                            }
                            // A heading is not a target.
                            _ => {}
                        }
                    }
                    Some((_, row)) => {
                        let again = self.panes.focus() == FIELDS && self.row == row;
                        self.panes.set_focus(FIELDS);
                        self.select_row(row);
                        // PC2: a plugin row. A box flips on one click; a
                        // click on the selected row (or a double click)
                        // does what `Enter` does, once per click pair.
                        if let Some((_, f)) = self.plugin_field() {
                            let is_bool = !f.secret
                                && matches!(f.kind, hexe_core::field::FieldKind::Bool { .. });
                            let is_choice = !f.secret
                                && matches!(f.kind, hexe_core::field::FieldKind::Choice { .. });
                            if is_bool {
                                if !double {
                                    self.plugin_toggle(api, cx);
                                }
                                return Handled::Yes;
                            }
                            let again = again && !is_choice;
                            let act = if double { !self.click_acted } else { again };
                            self.click_acted = !double && again;
                            if act {
                                self.plugin_edit(api, cx);
                            }
                            return Handled::Yes;
                        }
                        // A rule or a password opens as a text setting does.
                        if matches!(
                            self.selected(),
                            Some(Row::UpstreamRule(_) | Row::UpstreamPassword(_))
                        ) {
                            let act = if double { !self.click_acted } else { again };
                            self.click_acted = !double && again;
                            if act {
                                return self.edit(api, cx);
                            }
                            return Handled::Yes;
                        }
                        let Some(s) = self.selected_setting() else {
                            return Handled::Yes;
                        };
                        // UX-02-01: a box flips on one click anywhere on its
                        // row (label, box or word); the double click that
                        // follows does not flip it back.
                        if s.kind == Kind::Bool && s.guard.is_none() {
                            if !double {
                                self.toggle(api, cx);
                            }
                            return Handled::Yes;
                        }
                        // A click on the row already selected does what
                        // `Enter` does (UX-02-01), as a double click does
                        // (QA-2052): a text field opens, a choice lists its
                        // values, a button runs; once per click pair.
                        // A choice's values are click targets of their own
                        // (chips, `‹`/`›`); its menu opens on a double click
                        // only, so the double click's second half never
                        // lands on (and closes) the menu its first opened.
                        let again = again && !matches!(s.kind, Kind::Enum(_));
                        let act = if double { !self.click_acted } else { again };
                        self.click_acted = !double && again;
                        if act {
                            return self.edit(api, cx);
                        }
                    }
                    None => match at.target.as_ref().and_then(HitTarget::pane) {
                        Some((_, pane)) => {
                            self.panes.set_focus(pane);
                        }
                        None => return Handled::No,
                    },
                }
            }
            Action::Paste(_) | Action::Key(_) => return Handled::No,
            _ => return Handled::No,
        }
        Handled::Yes
    }

    // ---- the setting search (Q8) ------------------------------------------

    /// Opens the search field (`{nav.search}` outside the keymap editor).
    fn open_find(&mut self) {
        self.find_from = Some((self.section, self.row));
        self.find = Some(LineInput::new(""));
        self.panes.set_focus(FIELDS);
    }

    /// The first editable setting whose label or dotted key holds `text`
    /// (any case): its section and row.
    fn find_setting(&self, text: &str) -> Option<(SectionId, usize)> {
        let want = text.trim().to_lowercase();
        if want.is_empty() {
            return None;
        }
        self.sections().into_iter().flatten().find_map(|section| {
            render::rows(self, section)
                .iter()
                .position(|r| match r {
                    Row::Setting(s) => {
                        s.label.to_lowercase().contains(&want) || s.dotted().contains(&want)
                    }
                    _ => false,
                })
                .map(|row| (section, row))
        })
    }

    /// An action while the search field is open; `None` closes it (the
    /// selection stays) and lets the action through.
    fn find_action(&mut self, action: &Action) -> Option<Handled> {
        let line = self.find.as_mut()?;
        match line.handle(action) {
            InputOutcome::Commit => {
                self.found = line.text().to_owned();
                self.find = None;
                self.find_from = None;
                self.panes.set_focus(FIELDS);
            }
            InputOutcome::Cancel => {
                self.find = None;
                if let Some((section, row)) = self.find_from.take() {
                    self.open_section(section, None);
                    self.select_row(row);
                }
            }
            InputOutcome::Edited => {
                let text = line.text().to_owned();
                if let Some((section, row)) = self.find_setting(&text) {
                    self.open_section(section, None);
                    self.select_row(row);
                } else if let Some((key, row)) =
                    self.find_plugin_field(text.trim().to_lowercase().as_str())
                {
                    // PC2 §18.1: plugin rows are searched last, so the
                    // first match is a built-in one whenever there is one.
                    if !text.trim().is_empty() && self.open_plugin(&key) {
                        self.select_row(row);
                    }
                }
            }
            InputOutcome::Ignored => {
                self.find = None;
                self.find_from = None;
                return None;
            }
        }
        Some(Handled::Yes)
    }

    fn command(
        &mut self,
        cmd: SettingsCmd,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) -> Handled {
        // Bindable row commands act on the Settings pane.
        let on_rows = !matches!(
            cmd,
            SettingsCmd::Show
                | SettingsCmd::ShowForTool
                | SettingsCmd::OpenSection(_)
                | SettingsCmd::GoSection(_)
                | SettingsCmd::ShowPane(_)
                | SettingsCmd::Undo
                | SettingsCmd::OpenFile
                | SettingsCmd::Button(_)
                | SettingsCmd::MenuPick(_)
                | SettingsCmd::OpenPlugin(_)
        );
        if cmd == SettingsCmd::Edit && self.focus() == SECTIONS {
            self.panes.set_focus(FIELDS);
            return Handled::Yes;
        }
        if on_rows {
            self.panes.set_focus(FIELDS);
        }
        if !matches!(
            cmd,
            SettingsCmd::NextValue
                | SettingsCmd::PrevValue
                | SettingsCmd::NextValueBig
                | SettingsCmd::PrevValueBig
        ) {
            self.flush_step(api, cx);
        }
        match cmd {
            // Arriving (the navigation menu, the palette): the Sections
            // list takes focus, so the next key can be a section's letter
            // (`shell.md` L19 "second-level letters"). A value being typed
            // keeps its focus.
            SettingsCmd::Show if !self.typing() => {
                self.panes.set_focus(SECTIONS);
            }
            SettingsCmd::Show | SettingsCmd::ShowForTool => {}
            // The keymap editor's commands from elsewhere (the palette):
            // they act in Settings › Keymap, so go there.
            SettingsCmd::KeyAdd
            | SettingsCmd::KeyRemove
            | SettingsCmd::KeyReset
            | SettingsCmd::KeyChip(..)
            | SettingsCmd::KeyCapture(..)
            | SettingsCmd::KeyContext(_)
            | SettingsCmd::KeyContextStep(_)
            | SettingsCmd::CaptureButton(_) => {
                self.open_section(SectionId::Keymap, api);
                self.panes.set_focus(FIELDS);
                cx.toast("Select an action, then run it again", ToastLevel::Info);
            }
            SettingsCmd::OpenSection(s) | SettingsCmd::GoSection(s) => {
                self.open_section(s, api);
                self.panes.set_focus(FIELDS);
            }
            SettingsCmd::Edit => return self.edit(api, cx),
            // Q8: a tip's box and `All tips` toggle like a bool.
            SettingsCmd::Toggle
                if matches!(
                    self.selected(),
                    Some(Row::Tip(_) | Row::Button(ButtonId::AllTips, _))
                ) =>
            {
                return self.edit(api, cx)
            }
            SettingsCmd::Toggle => self.toggle(api, cx),
            SettingsCmd::NextValue
            | SettingsCmd::PrevValue
            | SettingsCmd::NextValueBig
            | SettingsCmd::PrevValueBig => {
                let forward = matches!(cmd, SettingsCmd::NextValue | SettingsCmd::NextValueBig);
                let big = matches!(cmd, SettingsCmd::NextValueBig | SettingsCmd::PrevValueBig);
                // PC2: a plugin field steps by its kind; `←` on one that
                // has no step goes back to the list.
                if let Some((_, f)) = self.plugin_field() {
                    if !f.secret && crate::ui::kit::form::steppable(&f.kind) {
                        self.plugin_step(forward, big, false, api, cx);
                    } else if !forward {
                        self.panes.set_focus(SECTIONS);
                    }
                    return Handled::Yes;
                }
                // `←` on a row without a value to step goes back (§3.3).
                let steppable = self.selected_setting().is_some_and(|s| {
                    !matches!(s.kind, Kind::Str { .. } | Kind::Path { .. } | Kind::Secret)
                });
                if !steppable && !forward {
                    self.panes.set_focus(SECTIONS);
                    return Handled::Yes;
                }
                if !steppable {
                    return Handled::Yes;
                }
                let bool_row = self
                    .selected_setting()
                    .is_some_and(|s| s.kind == Kind::Bool);
                self.step(forward, big, false, cx);
                if bool_row {
                    // A bool step is one write at once.
                    if let Some(s) = self.selected_setting() {
                        let on = forward;
                        if self.value(s).0 != Some(Val::Bool(on)) {
                            let w = self.write_value(s, &Val::Bool(on), Origin::OneShot);
                            let _ = self.commit(w, api, cx);
                        }
                    }
                }
            }
            SettingsCmd::Reset => self.reset(api, cx),
            SettingsCmd::Undo => self.undo_last(api, cx),
            SettingsCmd::Reveal => self.toggle_reveal(cx),
            SettingsCmd::OpenFile => self.copy_path(true, cx),
            SettingsCmd::CopyKey => self.copy_key(cx),
            SettingsCmd::Pick(row, c) => self.pick(row, c, api, cx),
            SettingsCmd::MenuPick(c) => {
                let row = self.row;
                self.pick(row, c, api, cx);
            }
            SettingsCmd::ToggleAt(row) => {
                self.select_row(row);
                self.toggle(api, cx);
            }
            // Only meaningful while a wordlist's path is typed (handled
            // by the input); stale otherwise.
            SettingsCmd::PathPick(_) => {}
            SettingsCmd::StepAt(row, forward) => {
                self.select_row(row);
                self.step(forward, false, false, cx);
            }
            SettingsCmd::RevealAt(row) => {
                self.select_row(row);
                self.toggle_reveal(cx);
            }
            SettingsCmd::Button(b) => return self.button(b, api, cx),
            SettingsCmd::ShowPane(p) => {
                self.panes.set_focus(p);
            }
            SettingsCmd::OpenPlugin(n) => {
                let key = self
                    .plugins
                    .registry
                    .plugins()
                    .get(usize::from(n))
                    .map(|p| p.key.clone());
                match key {
                    Some(key) => {
                        self.jump_plugin(&key, None);
                    }
                    None => cx.toast("No plugin has settings", ToastLevel::Info),
                }
            }
            SettingsCmd::EditAt(row) => {
                self.select_row(row);
                return self.edit(api, cx);
            }
            SettingsCmd::MoveUp | SettingsCmd::MoveDown
                if matches!(self.selected(), Some(Row::UpstreamRule(_))) =>
            {
                if let Some(Row::UpstreamRule(i)) = self.selected() {
                    self.move_upstream_rule(i, cmd == SettingsCmd::MoveUp, api, cx);
                }
            }
            // The list editor's commands, with no editor open.
            SettingsCmd::MoveUp | SettingsCmd::MoveDown
                if matches!(self.selected(), Some(Row::Rule(_))) =>
            {
                self.rule_move(cmd == SettingsCmd::MoveUp, api, cx);
            }
            SettingsCmd::MoveUp
            | SettingsCmd::MoveDown
            | SettingsCmd::EditorRow(_)
            | SettingsCmd::EditorMove(..)
            | SettingsCmd::EditorRemove(_)
            | SettingsCmd::EditorAdd
            | SettingsCmd::EditorClose => {}
        }
        Handled::Yes
    }

    /// [`ToolView::on_engine`] with an explicit api (tests).
    pub fn notice(
        &mut self,
        notice: &EngineNotice,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) {
        match notice {
            EngineNotice::SettingsSaved { request, result } => {
                self.on_saved(*request, result, api, cx);
            }
            EngineNotice::ConfigLoaded {
                request,
                sources,
                result,
            } => {
                self.on_loaded(*request, sources.as_ref(), result);
                // BX-E: a changed list is inspected again.
                if self.section == SectionId::Browser {
                    self.ext_refresh(api);
                }
            }
            EngineNotice::PathStat { path, kind, .. } => {
                self.stats.insert(path.clone(), *kind);
            }
            // K4: the answer to a Tab in a wordlist's path.
            EngineNotice::Assets { request, result } if self.path_complete.waits_for(*request) => {
                // A stale answer (typing since, or the field closed) is
                // dropped by the kit.
                let line = self
                    .input
                    .as_mut()
                    .filter(|i| is_map(&i.target.path) && i.adding != Some(Adding::Name))
                    .map(|i| &mut i.line);
                let changed = match line {
                    Some(line) => self.path_complete.on_notice(*request, result, line),
                    None => {
                        self.path_complete
                            .on_notice(*request, result, &mut LineInput::default())
                    }
                };
                if changed == Some(true) {
                    self.live_check(cx);
                }
            }
            EngineNotice::Apprentice(_) => {
                self.model_notice(notice);
                self.api_key_notice(notice, api, cx);
            }
            EngineNotice::Upstream(n) => self.upstream_notice(n, api, cx),
            // MR: a rule written, toggled or reloaded.
            EngineNotice::HooksChanged => self.refresh_rules(api),
            // BX-E: the extension list as the engine found it.
            EngineNotice::BrowserExtensions(report) => {
                self.ext.report = Some(report.clone());
                if self.section == SectionId::Browser {
                    self.clamp_row();
                }
            }
            // PC2: the plugin sections, their problems and secrets.
            EngineNotice::PluginSettings(update) => self.on_plugin_settings(update, cx),
            EngineNotice::PluginSecretSaved {
                request, result, ..
            } => self.on_plugin_secret_saved(*request, result, cx),
            EngineNotice::PluginSecret {
                request,
                key,
                field,
                value,
            } => self.on_plugin_secret(*request, key, field, value.as_ref(), cx),
            _ => {}
        }
    }

    /// [`crate::tools::Lifecycle::on_tick`] with an explicit api (tests).
    pub fn tick_with(&mut self, now: Instant, api: Option<&dyn SettingsApi>, cx: &mut ToolCx) {
        if self.step.as_ref().is_some_and(|s| s.due <= now)
            || self.plugins.step.as_ref().is_some_and(|s| s.due <= now)
        {
            self.flush_step(api, cx);
        }
        self.plugin_tick();
        if self.live_due.is_some_and(|due| due <= now) {
            self.flush_live_check();
        }
        if self.reveal.as_ref().is_some_and(|(_, until)| *until <= now) {
            self.reveal = None;
        }
    }

    /// The dialog answer, with an explicit api (tests).
    pub fn answer(
        &mut self,
        id: DialogId,
        confirmed: bool,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) {
        let (w, undo) = match self.questions.answer(id) {
            Some(Pending::Write(w, undo)) => (w, undo),
            Some(Pending::RemoveApiKey) => {
                if confirmed {
                    self.remove_api_key(true, api, cx);
                }
                return;
            }
            Some(Pending::RemoveUpstreamPassword(proxy)) => {
                if confirmed {
                    self.remove_password_now(&proxy, api, cx);
                }
                return;
            }
            Some(Pending::RemovePluginSecret(key, field)) => {
                if confirmed {
                    self.plugin_remove_secret(&key, &field, api, cx);
                }
                return;
            }
            Some(Pending::DeleteRule(origin, id)) => {
                if confirmed {
                    self.rule_delete_now(origin, &id, api, cx);
                }
                return;
            }
            Some(Pending::AllowRules(rules)) => {
                self.rules_consent_answer(confirmed, rules, api, cx);
                return;
            }
            Some(Pending::AllowExtensions(items)) => {
                self.ext_consent_answer(confirmed, items, api, cx);
                return;
            }
            None => return,
        };
        let undo = undo.map(|u| *u);
        if confirmed {
            let _ = self.send_undo(*w, undo, api, cx);
        } else {
            // A cancelled undo stays undoable (QA-170).
            self.undo.extend(undo);
        }
    }

    fn context_menu_for(&self) -> Menu {
        let row = self.selected();
        let setting = match &row {
            Some(Row::Setting(s)) => Some(*s),
            _ => None,
        };
        let target = self.selected_target();
        let set = target.as_ref().is_some_and(|t| self.expect_of(t).is_some());
        let wordlist = matches!(row, Some(Row::Wordlist(_)));
        let plugin_field = self.plugin_field();
        let rule = matches!(row, Some(Row::UpstreamRule(_)));
        let password = matches!(row, Some(Row::UpstreamPassword(_)));
        let editable =
            (setting.is_some() || wordlist || rule || password || plugin_field.is_some())
                && self.read_only_reason().is_none();
        let mut entries: Vec<Entry> = vec![
            Item::new(Action::Settings(SettingsCmd::Edit))
                .enabled_if(editable, "read-only")
                .into(),
            Item::new(Action::Settings(SettingsCmd::Toggle))
                .enabled_if(
                    editable
                        && (setting.is_some_and(|s| matches!(s.kind, Kind::Bool | Kind::Enum(_)))
                            || plugin_field.is_some_and(|(_, f)| {
                                !f.secret
                                    && matches!(
                                        f.kind,
                                        hexe_core::field::FieldKind::Bool { .. }
                                            | hexe_core::field::FieldKind::Choice { .. }
                                    )
                            })),
                    "not a choice",
                )
                .into(),
            Item::new(Action::Settings(SettingsCmd::Reset))
                .label(if setting.is_some() {
                    "Reset to default"
                } else if rule {
                    "Remove rule"
                } else if password {
                    "Remove password"
                } else if wordlist {
                    "Remove wordlist"
                } else {
                    "Remove key"
                })
                .enabled_if((set && target.is_some()) || password, "not set")
                .into(),
        ];
        if setting.is_some_and(|s| s.kind == Kind::Secret)
            || plugin_field.is_some_and(|(_, f)| f.secret)
        {
            let shown = setting.is_some_and(|s| self.revealed(&s.dotted()))
                || plugin_field
                    .is_some_and(|(s, f)| self.plugin_secret_shown(&s.key, &f.key).is_some());
            entries.push(
                Item::new(Action::Settings(SettingsCmd::Reveal))
                    .label(if shown { "Hide" } else { "Show" })
                    .into(),
            );
        }
        if rule {
            entries.push(Item::new(Action::Settings(SettingsCmd::MoveUp)).into());
            entries.push(Item::new(Action::Settings(SettingsCmd::MoveDown)).into());
        }
        entries.extend([
            Entry::Separator,
            Item::new(Action::Copy).label("Copy value").into(),
            Item::new(Action::Settings(SettingsCmd::CopyKey))
                .enabled_if(target.is_some(), "no setting")
                .into(),
            Item::new(Action::Settings(SettingsCmd::OpenFile)).into(),
            Entry::Separator,
            Item::new(Action::Settings(SettingsCmd::Undo))
                .enabled_if(!self.undo.is_empty(), "nothing to undo")
                .into(),
        ]);
        let menu = Menu::new(entries);
        match self.row_cell() {
            Some(p) => menu.at(p),
            None => menu,
        }
    }
}

/// The key edit of `target`.
fn model_key_edit(target: &Target, op: EditOp) -> crate::config::edit::KeyEdit {
    crate::config::edit::KeyEdit {
        path: target.path.clone(),
        key: target.key.clone(),
        op,
    }
}

/// The `(context, action id)` a keymap `target` names after legacy spellings
/// are resolved, so an undo can tell that `[repeater] repeater.send` and
/// `[recast] recast.cast` are the same binding (QA-331). `None` for a non-
/// keymap target or one whose table is not a context.
fn canonical_keymap_key(target: &Target) -> Option<(Context, String)> {
    if target.file != ConfigFile::Keymap {
        return None;
    }
    let table = target.path.first().map(String::as_str)?;
    let ctx = crate::keymap::legacy::moved_context(table, &target.key)
        .or_else(|| crate::keymap::legacy::legacy_context(table))
        .or_else(|| Context::from_name(table))?;
    let id = crate::keymap::legacy::legacy_id(&target.key).unwrap_or_else(|| target.key.clone());
    Some((ctx, id))
}

/// Keys a write of `target` also removes (the R2 name of `protocol`).
fn also_remove(target: &Target) -> Vec<crate::config::edit::KeyEdit> {
    if target.path == ["render"] && target.key == "protocol" {
        vec![crate::config::edit::KeyEdit::remove(
            &["render"],
            "graphics",
        )]
    } else {
        Vec::new()
    }
}

/// `Saved <Label> · ^Z undoes`, shortened as §6.4 says.
fn saved_toast(cx: &mut ToolCx, verb: &str, label: &str) {
    let text = if label.is_empty() {
        verb.to_owned()
    } else {
        format!("{verb} {label}")
    };
    let text = if crate::ui::width(&text) > 30 {
        verb.to_owned()
    } else {
        text
    };
    cx.request(AppRequest::ToastWithKey {
        text,
        level: ToastLevel::Success,
        action: Box::new(Action::Settings(SettingsCmd::Undo)),
        verb: "undoes",
    });
}

/// `file:line` for a problem row.
fn place(path: Option<&Path>, line: Option<usize>) -> String {
    let name = path.and_then(Path::file_name).map_or_else(
        || "built-in".to_owned(),
        |n| n.to_string_lossy().into_owned(),
    );
    match line {
        Some(l) => format!("{name}:{l}"),
        None => name,
    }
}

/// The next choice index from `at` (`None`: the value is not a choice),
/// skipping unavailable ones; `wrap` wraps around at the ends.
fn step_choice(
    choices: &[schema::Choice],
    at: Option<usize>,
    forward: bool,
    wrap: bool,
) -> Option<usize> {
    let n = choices.len();
    if n == 0 {
        return None;
    }
    let ok = |i: usize| choices.get(i).is_some_and(|c| c.unavailable.is_none());
    let mut i = match at {
        Some(i) => i,
        None => {
            // Off the list: the first (or last) available choice.
            let mut order: Vec<usize> = (0..n).collect();
            if !forward {
                order.reverse();
            }
            return order.into_iter().find(|i| ok(*i));
        }
    };
    for _ in 0..n {
        i = match (forward, wrap) {
            (true, _) if i + 1 < n => i + 1,
            (true, true) => 0,
            (false, _) if i > 0 => i - 1,
            (false, true) => n - 1,
            _ => return None,
        };
        if ok(i) {
            return Some(i);
        }
    }
    None
}

/// The file a problem is in (`keymap.toml` of `keymap.toml:3`).
fn problem_file(p: &model::Problem) -> &str {
    let f = p.place.split(':').next().unwrap_or_default();
    if f.is_empty() {
        "config.toml"
    } else {
        f
    }
}

/// The guard `val` trips for `setting`, if any (§5.4).
pub fn guard_trips(setting: &Setting, val: &Val) -> Option<Guard> {
    let g = setting.guard?;
    let trips = match (g, val) {
        (Guard::NonLoopback, Val::Str(s)) => s
            .trim()
            .parse::<std::net::SocketAddr>()
            .is_ok_and(|a| !a.ip().is_loopback()),
        (Guard::StopVerifying, Val::Bool(b)) => !b,
        (
            Guard::SkipCertChecks
            | Guard::UncheckedNames
            | Guard::TmuxPassthrough
            | Guard::RemoteModel
            | Guard::RemoteObserve,
            Val::Bool(b),
        ) => *b,
        (Guard::PlainHttp, Val::Str(s)) => super::oracle::text::plain_http_remote(s),
        _ => false,
    };
    trips.then_some(g)
}

/// Title, consequence and verb of a guard (§5.4).
pub fn guard_copy(g: Guard, val: &Val) -> (String, &'static str, &'static str) {
    match g {
        Guard::NonLoopback => {
            let addr = val.as_str().unwrap_or_default().trim().to_owned();
            (
                format!(
                    "Listen on {}?",
                    crate::ui::ellipsize(&model::escape(&addr), 40)
                ),
                "Anyone who can reach this machine on that port can use your proxy, and \
                 their traffic lands in your history. Only on networks you trust.",
                "Listen there",
            )
        }
        Guard::StopVerifying => (
            "Stop verifying upstream certificates?".to_owned(),
            "hexe then accepts any certificate from the servers you test, which hides \
             man-in-the-middle attacks on you. Off is the default.",
            "Stop verifying",
        ),
        Guard::SkipCertChecks => (
            "Skip Oracle certificate checks?".to_owned(),
            "Anyone on the path to the server can then read and change your \
             interactions. Only for a self-hosted server with a self-signed certificate.",
            "Skip checks",
        ),
        Guard::UncheckedNames => (
            "Let names through unchecked?".to_owned(),
            "With an upstream proxy HEXE cannot see when a name leads to an internal \
             address. A page in HEXE's browser, a confirmed redirect or a replay can then \
             reach internal services on the proxy's side.",
            "Allow",
        ),
        Guard::PlainHttp => (
            "Use plain http for Oracle?".to_owned(),
            "Interactions then cross the network unencrypted: anyone on the path can \
             read and change them. Use https unless the server is on a network you trust.",
            "Use http",
        ),
        Guard::RemoteModel => (
            "Let the built-in model leave this machine?".to_owned(),
            "Prompts and tool results, which carry target data, then go to the model \
             server named in endpoint; with plain http they cross the network \
             unencrypted. HEXE still asks once per session before the first prompt.",
            "Allow",
        ),
        Guard::RemoteObserve => (
            "Let the observer upload traffic in the background?".to_owned(),
            "With a remote model endpoint, every observer turn sends a digest of new \
             traffic (hosts, paths, parameter names, statuses) and MEMORY.md to that \
             machine, without you asking. HEXE still asks once per session first.",
            "Allow",
        ),
        Guard::TmuxPassthrough => (
            "Let ratatui-image change tmux?".to_owned(),
            "Inside tmux, ratatui-image runs `tmux set -p allow-passthrough on`, which \
             changes your pane's tmux option. The builtin backend never does.",
            "Allow",
        ),
    }
}

/// The §5.4 dialog: Cancel is the default and no letter confirms it.
fn guard_dialog(g: Guard, val: &Val) -> Dialog {
    let (title, body, verb) = guard_copy(g, val);
    let mut d = Dialog::confirm(
        ToolId::Settings,
        title,
        vec![body.to_owned()],
        format!("Tab, Enter {} · Esc cancels", verb.to_lowercase()),
        verb,
        true,
    );
    d.paragraphs = true;
    d.selected = Button::Cancel;
    d.accelerators = false;
    d
}

/// What the app knows about the Settings tab: its title, keymap context,
/// `[layout.settings]` key, lens placements and menu rows
/// (`docs/arch/tabs-and-views.md` section 6.3).
pub static DESCRIPTOR: crate::tools::descriptor::TabDescriptor = {
    use crate::action::Action;
    use crate::action::Category;
    use crate::action::SettingsCmd;
    use crate::keymap::Context;
    use crate::tools::descriptor::{GoList, PaletteEntry, TabDescriptor};
    use std::borrow::Cow;

    const PALETTE: &[PaletteEntry] = &[
        PaletteEntry::new(
            GoList::Pages,
            4,
            "Settings",
            Action::Settings(SettingsCmd::Show),
        ),
        PaletteEntry::new(
            GoList::App,
            0,
            "settings",
            Action::Settings(SettingsCmd::Show),
        ),
        PaletteEntry::new(
            GoList::Place,
            6,
            "Settings",
            Action::Settings(SettingsCmd::Show),
        ),
    ];
    TabDescriptor {
        title: Cow::Borrowed("Settings"),
        keymap_context: Some(Context::Settings),
        layout_key: Cow::Borrowed("settings"),
        category: Some(Category::Settings),
        settings_section: None,
        lens: Cow::Borrowed(&[]),
        bench: None,
        palette: Cow::Borrowed(PALETTE),
    }
};

impl ToolView for Settings {
    fn id(&self) -> ToolId {
        ToolId::Settings
    }

    crate::tools::lens_data_self!();
    crate::tools::lifecycle_self!();
    crate::tools::modal_self!();
    crate::tools::tutorial_self!();

    fn tool_context(&self) -> Option<Context> {
        DESCRIPTOR.keymap_context
    }

    fn panes(&self) -> &PaneSet {
        &self.panes
    }

    fn panes_mut(&mut self) -> &mut PaneSet {
        &mut self.panes
    }

    fn tree(&self) -> crate::dispatch::LensTree {
        // ST5: the tab is drawn from its tree.
        tree::lens_tree(self)
    }

    fn pane_chain(&self, pane: usize) -> Vec<Context> {
        // MR: the rule form's text fields keep every typing key; its
        // choices and boxes read Space and the arrows.
        if let Some(f) = &self.rules.form {
            return if f.focus.typed() {
                vec![Context::TextInput, Context::Settings]
            } else {
                vec![Context::Settings]
            };
        }
        match pane {
            SECTIONS => self.pane_chain_sections(),
            _ if self.input.is_some()
                || self.api_key.input.is_some()
                || self.upstream.input.is_some()
                || self.keys_searching()
                || self.find.is_some()
                // PC2: an item being typed in the list and map editor.
                || self
                    .plugins
                    .editor
                    .as_ref()
                    .is_some_and(|e| e.input.is_some()) =>
            {
                vec![
                    Context::TextInput,
                    Context::SettingsFields,
                    Context::Settings,
                ]
            }
            _ => vec![Context::List, Context::SettingsFields, Context::Settings],
        }
    }

    fn pane_rects(&self, area: Rect) -> Vec<Rect> {
        if area.width < STACK_BELOW {
            let slot = deck::Slot::deck(area, &[SECTIONS, FIELDS]);
            return deck::member_rects(&self.panes, &[slot], 2);
        }
        let w = sections_width(area.width).min(area.width);
        vec![
            Rect { width: w, ..area },
            Rect {
                x: area.x + w,
                width: area.width - w,
                ..area
            },
        ]
    }

    fn hints(&self) -> &'static [Hint] {
        if self.find.is_some() {
            return HINTS_FIND;
        }
        if self.focus() == SECTIONS {
            return HINTS_SECTIONS;
        }
        if self.api_key.input.is_some() || self.upstream.input.is_some() {
            return HINTS_INPUT;
        }
        if let Some(i) = &self.input {
            return if i.conflict.is_some() {
                HINTS_CONFLICT
            } else {
                HINTS_INPUT
            };
        }
        if self.section == SectionId::Keymap {
            if let Some(c) = &self.keys.capture {
                return match c.stage {
                    keys::Stage::Waiting => HINTS_CAPTURE,
                    keys::Stage::Review(_) => HINTS_REVIEW,
                };
            }
            if self.keys.search.is_some() {
                return HINTS_INPUT;
            }
            return match self.selected() {
                Some(Row::Binding(_)) => HINTS_BINDING,
                Some(Row::KeyContext) => HINTS_KEY_CONTEXT,
                Some(Row::KeySearch) => HINTS_KEY_SEARCH,
                Some(Row::Button(..)) => HINTS_BUTTON,
                _ => &[],
            };
        }
        if self.read_only_reason().is_some() {
            return HINTS_READ_ONLY;
        }
        match self.selected() {
            Some(Row::Setting(s)) => match s.kind {
                Kind::Bool => HINTS_BOOL,
                Kind::Enum(_) => HINTS_ENUM,
                Kind::Int { .. } | Kind::Float { .. } | Kind::AutoOrInt { .. } => HINTS_NUMBER,
                Kind::Secret if self.revealed(&s.dotted()) => HINTS_SECRET_SHOWN,
                Kind::Secret => HINTS_SECRET,
                Kind::Str { .. } | Kind::Path { .. } => HINTS_TEXT,
            },
            Some(Row::Plugin(_)) => match self.plugin_field() {
                Some((s, f)) if f.secret => {
                    if self.plugin_secret_shown(&s.key, &f.key).is_some() {
                        HINTS_SECRET_SHOWN
                    } else {
                        HINTS_SECRET
                    }
                }
                Some((_, f)) => match f.kind {
                    hexe_core::field::FieldKind::Bool { .. } => HINTS_BOOL,
                    hexe_core::field::FieldKind::Choice { .. } => HINTS_ENUM,
                    hexe_core::field::FieldKind::Int { .. }
                    | hexe_core::field::FieldKind::Float { .. } => HINTS_NUMBER,
                    _ => HINTS_TEXT,
                },
                None => HINTS_READ_ONLY,
            },
            Some(Row::Unknown(_)) => HINTS_UNKNOWN,
            Some(Row::Wordlist(_)) => HINTS_WORDLIST,
            Some(Row::Extension(_)) => HINTS_EXTENSION,
            Some(Row::ApiKey | Row::UpstreamPassword(_)) => HINTS_API_KEY,
            Some(Row::UpstreamRule(_)) => HINTS_UPSTREAM_RULE,
            Some(Row::Tip(_)) => HINTS_TIP,
            Some(Row::Button(..)) => HINTS_BUTTON,
            Some(Row::Problem(_)) => HINTS_PROBLEM,
            _ => HINTS_READ_ONLY,
        }
    }

    /// UX §16.8 #1: with the settings list focused the status bar names
    /// the section (`Settings › Mouse`), not the pane again.
    fn text_field(&mut self) -> Option<crate::ui::roles::field::TextField<'_>> {
        use crate::ui::roles::field::{help, TextField};
        if let Some(f) = &mut self.rules.form {
            let focus = f.focus;
            let help = match focus {
                rules::Field::Match if !f.literal => help::REGEX,
                rules::Field::With if !f.literal => help::REPLACE_REGEX,
                _ => help::LINE,
            };
            return f.input_mut(focus).map(|i| TextField::new(i, help));
        }
        if self.panes.focus() == SECTIONS {
            return None;
        }
        if let Some(f) = &mut self.find {
            return Some(TextField::new(f, help::SEARCH));
        }
        if let Some(i) = &mut self.api_key.input {
            return Some((&mut i.line).into());
        }
        if let Some((_, i)) = &mut self.upstream.input {
            return Some((&mut i.line).into());
        }
        if self.section == SectionId::Keymap {
            if let Some(f) = &mut self.keys.search {
                return Some(TextField::new(f, help::SEARCH));
            }
        }
        if let Some((_, i, _)) = self.plugins.editor.as_mut().and_then(|e| e.input.as_mut()) {
            return Some(i.into());
        }
        let i = self.input.as_mut()?;
        let path = is_map(&i.target.path) && i.adding != Some(Adding::Name);
        Some(TextField::new(
            &mut i.line,
            if path { help::PATH } else { help::LINE },
        ))
    }

    fn focused_title(&self) -> &str {
        if self.focus() == SECTIONS {
            "Sections"
        } else if self.plugins.selected.is_some() {
            // PC2: never a built-in's name over a plugin's rows; the
            // section's own cleaned title (§18.2).
            &self.plugins.crumb
        } else {
            self.section.title()
        }
    }

    fn scroll_pane(&mut self, pane: usize, delta: i32, _wheel: &Action, _cx: &mut ToolCx) {
        // The wheel scrolls; it never changes a value (§4.3).
        let d = isize::try_from(delta).unwrap_or(0);
        if pane == SECTIONS {
            // The plugin block too (QA-2702).
            let max = self
                .section_list()
                .len()
                .saturating_sub(usize::from(self.sec_rows.max(1)));
            self.sec_scroll = self.sec_scroll.saturating_add_signed(d).min(max);
        } else {
            let n = render::lines(self, self.section).len();
            let max = n.saturating_sub(usize::from(self.view_rows.max(1)));
            self.scroll = self.scroll.saturating_add_signed(d).min(max);
        }
    }

    fn on_engine(&mut self, notice: &EngineNotice, cx: &mut ToolCx) {
        self.with_api(cx, |t, api, cx| t.notice(notice, api, cx));
    }

    fn point_at(&mut self, at: &MouseAt, _cx: &mut ToolCx) {
        if let Some((pane, row)) = Self::row_hit(at) {
            if pane == FIELDS {
                self.panes.set_focus(FIELDS);
                self.select_row(row);
            }
        }
    }

    fn context_menu(&self, at: &MenuTarget) -> Option<Menu> {
        if let MenuTarget::Pointer(p) = at {
            p.target.as_ref().and_then(HitTarget::pane)?;
        }
        if self.focus() != FIELDS {
            return None;
        }
        if self.section == SectionId::Keymap {
            return Some(self.keys_menu());
        }
        Some(self.context_menu_for())
    }

    fn on_layout(&mut self, hits: &HitMap, index: TabId) -> bool {
        let before = (self.view_rows, self.sec_rows);
        let mut area = None;
        for (slot, note) in hits.notes_for(index) {
            if let LayoutNote::Area(rect) = note {
                if slot == FIELDS {
                    self.view_rows = rect.height;
                    self.view_area = rect;
                } else if slot == SECTIONS {
                    self.sec_rows = rect.height;
                } else if slot == render::TREE_AREA {
                    area = Some(rect);
                }
            }
        }
        // ST5: the rows and buttons this frame drew are the tree's.
        let rows: Vec<usize> = hits
            .lowered()
            .filter_map(|(_, t)| match t {
                HitTarget::Row { tool, pane, row } if *tool == index && *pane == FIELDS => {
                    usize::try_from(*row).ok()
                }
                _ => None,
            })
            .collect();
        let shown = match (rows.iter().min(), rows.iter().max()) {
            (Some(a), Some(b)) => (*a, b + 1),
            _ => (0, 0),
        };
        // A button on a row's line is that row's (its node's child).
        let row_lines: Vec<(u16, usize)> = hits
            .lowered()
            .filter_map(|(r, t)| match t {
                HitTarget::Row { tool, pane, row } if *tool == index && *pane == FIELDS => {
                    Some((r.y, usize::try_from(*row).ok()?))
                }
                _ => None,
            })
            .collect();
        let controls = if area.is_some() {
            tree::controls_in(hits)
                .into_iter()
                .map(|(y, act)| {
                    let row = row_lines.iter().find(|(ry, _)| *ry == y).map(|(_, i)| *i);
                    (row, act)
                })
                .collect()
        } else {
            Vec::new()
        };
        let tree_changed = shown != self.shown_rows || controls != self.controls;
        self.shown_rows = shown;
        self.controls = controls;
        (before != (self.view_rows, self.sec_rows) && before.0 == 0) || tree_changed
    }

    fn handle(&mut self, action: &Action, cx: &mut ToolCx) -> Handled {
        self.with_api(cx, |t, api, cx| t.handle_with(action, api, cx))
    }

    #[cfg(test)]
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn receive(&mut self, request: &crate::tools::AppRequest, cx: &mut ToolCx) -> bool {
        match request {
            crate::tools::AppRequest::RuleTest(sample) => {
                self.rules.sample = sample.as_deref().cloned();
                let _ = self.handle(&Action::Rules(rules_actions::RulesCmd::Test), cx);
                true
            }
            _ => false,
        }
    }

    fn render(
        &self,
        index: TabId,
        area: Rect,
        frame: &mut ratatui::Frame,
        hits: &mut HitMap,
        cx: &RenderCx,
    ) {
        render::render(self, index, area, frame, hits, cx);
    }
}

impl crate::tools::TutorialFacts for Settings {
    fn tutorial_facts(&self) -> crate::tutorial::check::ToolFacts {
        let selection = self
            .selected_setting()
            .map(|s| crate::tutorial::check::Selected {
                id: None,
                label: format!("{}.{}", s.path.join("."), s.key),
            });
        crate::tutorial::check::ToolFacts {
            selection,
            // QA-2301: the search is typed (`editing`) until `Enter`
            // applies it.
            list: Some(crate::tutorial::check::ListFacts {
                editing: self.find.is_some(),
                query: self
                    .find
                    .as_ref()
                    .map_or_else(|| self.found.clone(), |f| f.text().to_owned()),
                ..Default::default()
            }),
            ..crate::tutorial::check::ToolFacts::default()
        }
    }

    fn tutorial_preview(&mut self, on: bool) {
        // QA-1931: a field opened on one side of the preview must not be
        // committed on the other (begun as a preview, written for real).
        if self.preview != on {
            self.input = None;
            self.api_key.input = None;
            self.upstream.input = None;
            self.keys.capture = None;
        }
        self.preview = on;
    }

    fn tutorial_rows(&mut self, rows: crate::tutorial::SettingsRows) {
        self.tutorial_rows = rows;
        self.clamp_row();
    }

    fn rule_row_selected(&self) -> bool {
        self.rules.form.is_none() && self.selected_rule().is_some()
    }
}

impl crate::tools::Modal for Settings {
    fn modal_open(&self) -> bool {
        // MR: the rule form prints its own keys.
        self.rule_form_open_now()
    }

    fn captures_keys(&self) -> bool {
        self.section == SectionId::Keymap && self.focus() == FIELDS && self.keys.waiting()
    }

    fn on_dialog(&mut self, id: DialogId, confirmed: bool, cx: &mut ToolCx) {
        self.with_api(cx, |t, api, cx| t.answer(id, confirmed, api, cx));
    }
}

impl crate::tools::Lifecycle for Settings {
    fn deadline(&self) -> Option<Instant> {
        [
            self.step.as_ref().map(|s| s.due),
            self.plugins.step.as_ref().map(|s| s.due),
            self.reveal.as_ref().map(|(_, t)| *t),
            self.live_due,
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn on_tick(&mut self, now: Instant, cx: &mut ToolCx) {
        self.with_api(cx, |t, api, cx| t.tick_with(now, api, cx));
    }

    fn on_show(&mut self, cx: &mut ToolCx) {
        // A secret shown before a tool switch is hidden again (§4.8).
        self.reveal = None;
        self.with_api(cx, |t, api, _| {
            t.ask_stats(api);
            t.refresh_api_key(api);
            t.refresh_upstream(api);
            t.refresh_rules(api);
        });
    }

    fn config_applied(&mut self, config: &Arc<Config>, cx: &mut ToolCx) {
        self.with_api(cx, |t, api, _| t.set_config(config, api));
    }

    fn config_failed(&mut self, error: &ConfigError, cx: &mut ToolCx) {
        self.with_api(cx, |t, api, _| t.set_failure(error, api));
    }

    fn project_shown(&mut self, name: &str, dir: Option<&Path>) {
        self.project = (name.to_owned(), dir.map(Path::to_path_buf));
    }
}

impl crate::tools::LensData for Settings {
    /// The lens shell's context line: the chip and the setting search
    /// (Q8: `/ filter…`, the field while typing).
    fn context_line<'a>(&'a self, cx: &RenderCx) -> crate::shell::context_line::ContextLine<'a> {
        use crate::shell::context_line::{ContextLine, Field, FilterSlot};
        let mut line = ContextLine::chip("Settings");
        let key = cx
            .labels
            .compact_preferring(&Action::Search, &self.pane_chain(FIELDS), None)
            .unwrap_or_else(|| "/".to_owned());
        line.filter = Some(match &self.find {
            Some(f) => FilterSlot::Editing {
                prefix: format!("{key} "),
                input: Field::Line(f),
                placeholder: "find a setting…",
                focused: cx.show_focus,
            },
            None => FilterSlot::Idle { key },
        });
        line
    }
}
