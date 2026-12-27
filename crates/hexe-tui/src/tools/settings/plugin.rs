//! Plugin sections in Settings (PC2, `docs/ux/settings.md` §18): what a
//! plugin's fields hold, and every edit of one.
//!
//! A plugin declares fields; hexe draws them, checks them with the one
//! validator ([`hexe_core::field::FieldSpec::parse`], through the shared
//! field widget [`crate::ui::kit::form`]) and writes them to
//! `[plugins.<key>]` of `config.toml` through the ordinary Settings write
//! (expect check, loader dry run, undo). The table path comes from the
//! registry entry ([`PluginSection::path`]), never from plugin text. A
//! `secret` field never touches `config.toml`: it goes to the keychain
//! through the engine. A list or a map is one row and a small editor
//! ([`Editor`]); every operation in it is one write.
//!
//! While the tutorial's Settings chapter previews (nothing is written),
//! plugin rows are read-only.

use std::time::Instant;

use hexe_core::creds::Secret;
use hexe_core::field::{FieldKind, FieldSpec, FieldValue};

use super::actions::SettingsCmd;
use super::model::{self, Problem, Row};
use super::{Input, Origin, Pending, Settings, SettingsApi, Target, Write, FIELDS, SECTIONS};
use crate::action::Action;
use crate::config::edit::{ConfigFile, EditOp, EditValue};
use crate::config::registry::{PluginSection, SectionKey, SettingsRegistry, PLUGINS_TABLE};
use crate::config::schema::SectionId;
use crate::engine::plugin_settings::{ProblemRow, SecretRow, SecretState, SettingsUpdate};
use crate::engine::RequestId;
use crate::menu::{Entry, Item, Menu};
use crate::toast::ToastLevel;
use crate::tools::recast::input::{InputOutcome, LineInput};
use crate::tools::{AppRequest, Handled, ToolCx};
use crate::ui::kit::form;

/// The toast of every refused edit while the tutorial previews.
pub const PREVIEW_TOAST: &str = "Preview · plugin settings wait";
/// The toast of an edit of a secret without a keychain.
pub const NO_KEYCHAIN_TOAST: &str = "Keychain not available · nothing saved";

/// One row of the Sections list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SectionRow {
    /// A built-in section.
    Builtin(SectionId),
    /// The `── read-only ──` separator.
    ReadOnlyRule,
    /// The `── Plugins ──` heading (only while a plugin has a section).
    PluginsRule,
    /// A plugin's section, by config key.
    Plugin(String),
}

/// A run of steps on a plugin field waiting for its write.
#[derive(Debug, Clone)]
pub struct PluginStep {
    key: String,
    field: String,
    value: FieldValue,
    pub(super) due: Instant,
}

/// What a secret row shows. Never the value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretView {
    /// Nothing stored.
    Unset,
    /// Stored in the keychain.
    Set,
    /// No keychain, and why.
    Unavailable(String),
    /// The key stands in `config.toml` (ignored, never shown).
    InConfig,
}

/// What a plugin field holds.
#[derive(Debug, Clone, PartialEq)]
pub enum FieldState {
    /// A value that fits: the user's (`set`) or the default.
    Value {
        /// The value.
        value: FieldValue,
        /// `config.toml` sets it.
        set: bool,
    },
    /// The file's value does not fit the field: its raw text and hexe's
    /// reason. The plugin reads the default.
    Invalid {
        /// The raw text in the file.
        raw: String,
        /// The validator's reason.
        reason: String,
    },
    /// A secret field.
    Secret(SecretView),
}

/// What the editor's input edits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Editing {
    /// The item (or the map value) at this index.
    Item(usize),
    /// A new list item.
    NewItem,
    /// A new map entry's key.
    NewKey,
    /// A new map entry's value, for this key.
    NewValue(String),
}

/// The list and map editor (§18.4).
#[derive(Debug, Clone)]
pub struct Editor {
    /// The section's config key.
    pub key: String,
    /// The field's key.
    pub field: String,
    /// The selected row (the last one is the add row).
    pub row: usize,
    /// The open input and what it edits.
    pub input: Option<(Editing, LineInput, Option<String>)>,
}

/// Settings' plugin state.
#[derive(Debug, Default)]
pub struct PluginState {
    /// The sections and rows of Settings.
    pub registry: SettingsRegistry,
    /// The plugin section shown, by config key.
    pub selected: Option<String>,
    /// The status crumb's pane name while a plugin section is shown:
    /// `◇ <cleaned title>` cut to 16 cells (§18.2); kept in step with
    /// `selected` and the registry by [`Settings::refresh_plugin_crumb`].
    pub crumb: String,
    /// Values that do not fit (the engine's).
    pub problems: Vec<ProblemRow>,
    /// The values the open project sets: config key, field, value.
    pub overrides: Vec<(String, String, FieldValue)>,
    /// Each secret's state.
    pub secrets: Vec<SecretRow>,
    /// A step run waiting for its write.
    pub step: Option<PluginStep>,
    /// The open list or map editor.
    pub editor: Option<Editor>,
    /// The revealed secret: dotted key and text. `Debug` of [`Secret`]
    /// never shows it.
    pub shown: Option<(String, Secret)>,
    reveal_request: Option<RequestId>,
    /// Secret writes on their way: request, label, removal.
    secret_saves: Vec<(RequestId, String, bool)>,
}

/// What a field hexe cannot edit here says (`<label> · edit in
/// config.toml`): bytes and toggles, which only native plugins declare.
fn edit_in_config(f: &FieldSpec) -> String {
    format!("{} · edit in config.toml", label_of(f, 24))
}

/// The dotted key of `field` in the section with config key `key`.
fn dotted(key: &str, field: &str) -> String {
    model::plugin_dotted(key, field)
}

/// A field's label for a toast or a dialog.
fn label_of(f: &FieldSpec, max: u16) -> String {
    let l = form::chrome(&f.label, max);
    if l.is_empty() {
        f.key.clone()
    } else {
        l
    }
}

/// True for a value a `required` field counts as missing.
fn is_empty(v: &FieldValue) -> bool {
    match v {
        FieldValue::Text(s) | FieldValue::Path(s) => s.is_empty(),
        FieldValue::List(v) => v.is_empty(),
        FieldValue::Map(v) => v.is_empty(),
        _ => false,
    }
}

impl Settings {
    // ---- what is shown -------------------------------------------------------

    /// The plugin section shown, if one is.
    pub fn plugin_section(&self) -> Option<&PluginSection> {
        self.plugins
            .selected
            .as_deref()
            .and_then(|k| self.plugins.registry.plugin(k))
    }

    /// The Sections list with the plugin block (§18.1).
    pub fn section_list(&self) -> Vec<SectionRow> {
        let mut v: Vec<SectionRow> = self
            .sections()
            .into_iter()
            .map(|s| s.map_or(SectionRow::ReadOnlyRule, SectionRow::Builtin))
            .collect();
        // The plugins' sections, after the heading, in load order.
        let plugins: Vec<SectionRow> = self
            .plugins
            .registry
            .sections()
            .filter_map(|s| match s {
                SectionKey::Plugin(key) => Some(SectionRow::Plugin(key)),
                SectionKey::Builtin(_) => None,
            })
            .collect();
        if !plugins.is_empty() {
            v.push(SectionRow::PluginsRule);
            v.extend(plugins);
        }
        v
    }

    /// The row of the Sections list that is selected.
    pub fn selected_section_row(&self) -> SectionRow {
        match &self.plugins.selected {
            Some(k) => SectionRow::Plugin(k.clone()),
            None => SectionRow::Builtin(self.section),
        }
    }

    /// The rows of the shown plugin section: one per field.
    pub fn plugin_rows(&self, sec: &PluginSection) -> Vec<Row> {
        (0..sec.fields.len()).map(Row::Plugin).collect()
    }

    /// The section and field of the selected row, if it is a plugin's.
    pub fn plugin_field(&self) -> Option<(&PluginSection, &FieldSpec)> {
        let sec = self.plugin_section()?;
        sec.fields.get(self.row).map(|f| (sec, f))
    }

    /// The same, owned (for an edit that borrows `self` mutably).
    fn plugin_field_owned(&self) -> Option<(PluginSection, FieldSpec)> {
        self.plugin_field().map(|(s, f)| (s.clone(), f.clone()))
    }

    /// The raw text `config.toml` holds for `field` (a write in flight
    /// counts).
    pub fn plugin_raw(&self, key: &str, field: &str) -> Option<String> {
        if let Some(v) = self.shown.get(&dotted(key, field)) {
            return v.clone();
        }
        self.file.plugin_raw(key, field).map(|(r, _)| r.to_owned())
    }

    /// What `f` of `sec` holds.
    pub fn plugin_state(&self, sec: &PluginSection, f: &FieldSpec) -> FieldState {
        let raw = self.plugin_raw(&sec.key, &f.key);
        if f.secret {
            if raw.is_some() {
                return FieldState::Secret(SecretView::InConfig);
            }
            let state = self
                .plugins
                .secrets
                .iter()
                .find(|s| s.key == sec.key && s.field == f.key)
                .map_or(SecretState::Unset, |s| s.state.clone());
            return FieldState::Secret(match state {
                SecretState::Unset => SecretView::Unset,
                SecretState::Set => SecretView::Set,
                SecretState::Unavailable(why) => SecretView::Unavailable(why),
            });
        }
        if let Some(step) = self
            .plugins
            .step
            .as_ref()
            .filter(|s| s.key == sec.key && s.field == f.key)
        {
            return FieldState::Value {
                value: step.value.clone(),
                set: true,
            };
        }
        let Some(raw) = raw else {
            return FieldState::Value {
                value: f.default_value(),
                set: false,
            };
        };
        let parsed = format!("v = {raw}")
            .parse::<toml::Table>()
            .ok()
            .and_then(|t| t.get("v").cloned());
        match parsed.map(|v| f.parse(&v)) {
            Some(Ok(value)) => FieldState::Value { value, set: true },
            Some(Err(e)) => FieldState::Invalid {
                raw,
                reason: e.reason(),
            },
            None => FieldState::Invalid {
                raw,
                reason: "not a value".to_owned(),
            },
        }
    }

    /// The user's value of `f` (the default when unset or invalid).
    fn plugin_value(&self, sec: &PluginSection, f: &FieldSpec) -> FieldValue {
        match self.plugin_state(sec, f) {
            FieldState::Value { value, .. } => value,
            _ => f.default_value(),
        }
    }

    /// The value the open project sets for `field`, if it does (§18.9).
    pub fn plugin_override(&self, key: &str, field: &str) -> Option<&FieldValue> {
        self.plugins
            .overrides
            .iter()
            .find(|(k, f, _)| k == key && f == field)
            .map(|(_, _, v)| v)
    }

    /// True for a required field without a value (a hint, not an error).
    pub fn plugin_needs_value(&self, sec: &PluginSection, f: &FieldSpec) -> bool {
        f.required
            && match self.plugin_state(sec, f) {
                FieldState::Value { value, .. } => is_empty(&value),
                FieldState::Secret(v) => matches!(v, SecretView::Unset | SecretView::InConfig),
                FieldState::Invalid { .. } => false,
            }
    }

    /// The count slot of a plugin section's row: keys set, and how many
    /// fields need attention (required and empty, or invalid).
    pub fn plugin_counts(&self, sec: &PluginSection) -> (usize, usize) {
        let set = self.file.plugin_count(&sec.key);
        let bad = sec
            .fields
            .iter()
            .filter(|f| {
                self.plugin_needs_value(sec, f)
                    || matches!(
                        self.plugin_state(sec, f),
                        FieldState::Invalid { .. } | FieldState::Secret(SecretView::InConfig)
                    )
            })
            .count();
        (set, bad)
    }

    /// The Problems rows of plugin values (§18.6): one per value that does
    /// not fit, only for loaded plugins.
    pub fn plugin_problems(&self) -> Vec<Problem> {
        self.plugins
            .problems
            .iter()
            .filter_map(|p| {
                let sec = self
                    .plugins
                    .registry
                    .plugins()
                    .iter()
                    .find(|s| s.plugin_id == p.plugin)?;
                let place = if p.project {
                    "project.toml".to_owned()
                } else {
                    match self.file.plugin_raw(&sec.key, &p.field) {
                        Some((_, line)) => format!("{}:{line}", crate::config::CONFIG_FILE),
                        None => crate::config::CONFIG_FILE.to_owned(),
                    }
                };
                Some(Problem {
                    error: false,
                    place,
                    message: format!(
                        "{} {}: {} · {}",
                        form::PLUGIN_MARK,
                        form::chrome(&p.plugin, 16),
                        p.field,
                        // The reason may quote a plugin's choice values.
                        form::escape(&p.reason)
                    ),
                    jump: None,
                    plugin: Some((sec.key.clone(), p.field.clone())),
                })
            })
            .collect()
    }

    /// The write target of `f` in `sec`: `["plugins", <key>] <field>`,
    /// built from the registry entry. `None` for a key or a field name a
    /// config path may not carry.
    pub(super) fn plugin_target(sec: &PluginSection, f: &FieldSpec) -> Option<Target> {
        let path = sec.path()?;
        sec.field(&f.key)?;
        Some(Target {
            file: ConfigFile::Config,
            path: path.to_vec(),
            key: f.key.clone(),
            setting: None,
            label: label_of(f, 16),
        })
    }

    /// The target of the selected plugin row.
    pub(super) fn plugin_selected_target(&self) -> Option<Target> {
        let (sec, f) = self.plugin_field()?;
        Self::plugin_target(sec, f)
    }

    // ---- selection -------------------------------------------------------------

    /// Shows the plugin section with config key `key`, its first row
    /// selected.
    pub(super) fn open_plugin(&mut self, key: &str) -> bool {
        if self.plugins.registry.plugin(key).is_none() {
            return false;
        }
        if self.plugins.selected.as_deref() != Some(key) {
            self.close_plugin_edits();
            // The built-in the list returns to when the plugin goes.
            self.section = SectionId::Files;
            self.plugins.selected = Some(key.to_owned());
            self.row = 0;
            self.scroll = 0;
            self.reveal = None;
            self.row_errors.clear();
        }
        self.refresh_plugin_crumb();
        self.keep_section_visible();
        true
    }

    /// Recomputes the status crumb's pane name of the shown plugin
    /// section (`◇ <cleaned title>`, the title cut to 16 cells).
    pub(super) fn refresh_plugin_crumb(&mut self) {
        let crumb = self
            .plugins
            .selected
            .as_deref()
            .and_then(|key| self.plugins.registry.plugin(key))
            .map(|sec| {
                format!(
                    "{} {}",
                    form::PLUGIN_MARK,
                    super::plugin_render::name(sec, 16)
                )
            });
        self.plugins.crumb =
            crumb.unwrap_or_else(|| format!("{} Plugin settings", form::PLUGIN_MARK));
    }

    /// Scrolls the Sections list so the selected row is on screen.
    pub(super) fn keep_section_visible(&mut self) {
        let list = self.section_list();
        let sel = self.selected_section_row();
        let Some(n) = list.iter().position(|r| *r == sel) else {
            return;
        };
        let h = usize::from(self.sec_rows.max(1));
        if n < self.sec_scroll {
            self.sec_scroll = n;
        } else if n >= self.sec_scroll + h {
            self.sec_scroll = n + 1 - h;
        }
    }

    /// Drops what is open for a plugin field (an input, the editor, a
    /// shown secret, a step run).
    fn close_plugin_edits(&mut self) {
        if self
            .input
            .as_ref()
            .is_some_and(|i| i.target.path.first().map(String::as_str) == Some(PLUGINS_TABLE))
        {
            self.input = None;
        }
        self.plugins.editor = None;
        self.plugins.shown = None;
        self.plugins.step = None;
    }

    /// Shows plugin section `key` and selects `field` (a Problems jump,
    /// the Extensions line).
    pub(super) fn jump_plugin(&mut self, key: &str, field: Option<&str>) -> bool {
        if !self.open_plugin(key) {
            return false;
        }
        let at = field.and_then(|f| {
            self.plugin_section()
                .and_then(|s| s.fields.iter().position(|x| x.key == f))
        });
        self.select_row(at.unwrap_or(0));
        self.panes.set_focus(FIELDS);
        true
    }

    // ---- the engine's news -----------------------------------------------------

    /// Takes what the engine says is registered (§18.10).
    pub(super) fn on_plugin_settings(&mut self, update: &SettingsUpdate, cx: &mut ToolCx) {
        let selected_field = self
            .plugin_field()
            .map(|(_, f)| (f.key.clone(), f.kind.clone()));
        let was = self
            .plugin_section()
            .map(|s| (s.plugin_id.clone(), s.generation));
        let sections = update
            .sections
            .iter()
            .map(|s| PluginSection {
                plugin_id: s.plugin.clone(),
                key: s.key.clone(),
                name: s.name.clone(),
                title: s.title.clone(),
                fields: s.fields.clone(),
                project: s.project.clone(),
                generation: s.generation,
                pending: s.pending,
            })
            .collect();
        let before: Vec<String> = self
            .plugins
            .registry
            .plugins()
            .iter()
            .map(|p| p.key.clone())
            .collect();
        self.plugins.registry.set_plugins(sections);
        // A section may be renamed by a reload; a selection change below
        // goes through `open_plugin`, which refreshes it again.
        self.refresh_plugin_crumb();
        self.plugins.problems.clone_from(&update.problems);
        self.plugins.overrides.clone_from(&update.overrides);
        self.plugins.secrets.clone_from(&update.secrets);
        let Some(key) = self.plugins.selected.clone() else {
            return;
        };
        let Some((id, old_generation)) = was else {
            return;
        };
        match self.plugins.registry.plugin(&key).map(|s| s.generation) {
            // Gone: the selection moves to the row above (the previous
            // plugin, else Files) and focus returns to Sections.
            None => {
                self.close_plugin_edits();
                self.plugins.selected = None;
                let at = before.iter().position(|k| *k == key).unwrap_or(0);
                let above = before
                    .iter()
                    .take(at)
                    .rev()
                    .find(|k| self.plugins.registry.plugin(k).is_some())
                    .cloned();
                self.row = 0;
                self.scroll = 0;
                match above {
                    Some(k) => {
                        self.open_plugin(&k);
                    }
                    None => {
                        self.section = SectionId::Files;
                        self.clamp_row();
                    }
                }
                self.panes.set_focus(SECTIONS);
                let refused = update.refused.iter().any(|(p, _)| *p == id);
                let what = if refused {
                    "no settings · see Extensions"
                } else {
                    "unloaded · settings closed"
                };
                cx.toast(plugin_toast(&id, what), ToastLevel::Info);
            }
            // Registered again: the selection stays on the same field key.
            Some(g) if g != old_generation => {
                self.plugins.shown = None;
                self.reveal = None;
                let fields = self
                    .plugin_section()
                    .map(|s| s.fields.clone())
                    .unwrap_or_default();
                if let Some((field, kind)) = selected_field {
                    match fields.iter().position(|f| f.key == field) {
                        Some(at) => {
                            self.row = at;
                            let same = fields.get(at).is_some_and(|f| {
                                std::mem::discriminant(&f.kind) == std::mem::discriminant(&kind)
                            });
                            let open = self.input.is_some() || self.plugins.editor.is_some();
                            if !same && open {
                                self.close_plugin_edits();
                                cx.toast(
                                    plugin_toast(&id, "field changed · edit dropped"),
                                    ToastLevel::Info,
                                );
                            }
                        }
                        None => {
                            self.close_plugin_edits();
                            self.row = self.row.min(fields.len().saturating_sub(1));
                        }
                    }
                }
            }
            Some(_) => {}
        }
    }

    /// A secret write was answered.
    pub(super) fn on_plugin_secret_saved(
        &mut self,
        request: RequestId,
        result: &Result<(), String>,
        cx: &mut ToolCx,
    ) {
        let Some(at) = self
            .plugins
            .secret_saves
            .iter()
            .position(|(r, ..)| *r == request)
        else {
            return;
        };
        let (_, label, removed) = self.plugins.secret_saves.remove(at);
        match result {
            Ok(()) if removed => cx.toast(
                crate::ui::ellipsize(&format!("Removed {label} from the keychain"), 44),
                ToastLevel::Success,
            ),
            // Never the value, never `Ctrl+Z undoes` (§18.5).
            Ok(()) => cx.toast(
                crate::ui::ellipsize(&format!("Saved {label}"), 44),
                ToastLevel::Success,
            ),
            Err(why) => cx.toast(
                crate::ui::ellipsize(&format!("Not saved · {why}"), 44),
                ToastLevel::Error,
            ),
        }
    }

    /// The secret asked for the reveal arrived.
    pub(super) fn on_plugin_secret(
        &mut self,
        request: RequestId,
        key: &str,
        field: &str,
        value: Option<&Secret>,
        cx: &mut ToolCx,
    ) {
        if self.plugins.reveal_request != Some(request) {
            return;
        }
        self.plugins.reveal_request = None;
        // Shown on its own row only.
        let on_row = self
            .plugin_field()
            .is_some_and(|(s, f)| s.key == key && f.key == field);
        match value {
            Some(v) if on_row => {
                let d = dotted(key, field);
                self.plugins.shown = Some((d.clone(), v.clone()));
                self.reveal = Some((d, cx.now() + super::REVEAL_FOR));
            }
            Some(_) => {}
            None => cx.toast("Nothing stored to show", ToastLevel::Info),
        }
    }

    /// The text of the secret shown on `key`/`field`, while it is shown.
    pub fn plugin_secret_shown(&self, key: &str, field: &str) -> Option<&str> {
        let d = dotted(key, field);
        if !self.revealed(&d) {
            return None;
        }
        self.plugins
            .shown
            .as_ref()
            .filter(|(k, _)| *k == d)
            .map(|(_, s)| s.expose())
    }

    /// Forgets a secret that is no longer shown (the tick).
    pub(super) fn plugin_tick(&mut self) {
        if self
            .plugins
            .shown
            .as_ref()
            .is_some_and(|(k, _)| !self.revealed(k))
        {
            self.plugins.shown = None;
        }
    }

    // ---- writes ------------------------------------------------------------------

    /// Why a plugin row cannot be edited now, said in a toast: the
    /// tutorial previews, or the file cannot be written.
    fn plugin_blocked(&self, cx: &mut ToolCx) -> bool {
        if self.preview {
            cx.toast(PREVIEW_TOAST, ToastLevel::Info);
            return true;
        }
        if let Some(why) = self.read_only_reason() {
            cx.toast(
                crate::ui::ellipsize(&format!("Read-only · {why}"), 44),
                ToastLevel::Info,
            );
            return true;
        }
        false
    }

    /// Writes `value` for `f` of `sec` (`None`, or the default: the key
    /// is removed). One write, with its own undo entry.
    fn plugin_commit(
        &mut self,
        sec: &PluginSection,
        f: &FieldSpec,
        value: Option<&FieldValue>,
        origin: Origin,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) -> bool {
        if self.plugin_blocked(cx) {
            return false;
        }
        let Some(target) = Self::plugin_target(sec, f) else {
            return false;
        };
        let op = match value.filter(|v| **v != f.default_value()) {
            Some(v) => match form::toml_text(v) {
                Some(text) => EditOp::Set(EditValue::Raw(text)),
                None => {
                    // Bytes and toggles (native only) have no editor here.
                    cx.toast(edit_in_config(f), ToastLevel::Info);
                    return false;
                }
            },
            None => EditOp::Remove,
        };
        let expect = self.expect_of(&target);
        if op == EditOp::Remove && expect.is_none() {
            return true;
        }
        let say = self
            .plugin_override(&sec.key, &f.key)
            .is_some()
            .then(|| "Saved · ◆ project value still wins".to_owned());
        self.commit(
            Write {
                target,
                op,
                origin,
                expect,
                also: Vec::new(),
                say,
            },
            api,
            cx,
        )
    }

    /// Writes a due step run of a plugin field.
    pub(super) fn plugin_flush_step(&mut self, api: Option<&dyn SettingsApi>, cx: &mut ToolCx) {
        let Some(run) = self.plugins.step.take() else {
            return;
        };
        let found = self.plugins.registry.plugin(&run.key).and_then(|s| {
            let f = s.field(&run.field)?;
            Some((s.clone(), f.clone()))
        });
        if let Some((sec, f)) = found {
            let _ = self.plugin_commit(&sec, &f, Some(&run.value), Origin::OneShot, api, cx);
        }
    }

    /// `←`/`→` on the selected plugin field. A choice or a bool is one
    /// write at once; a number is written after the debounce.
    pub(super) fn plugin_step(
        &mut self,
        forward: bool,
        big: bool,
        wrap: bool,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) {
        let Some((sec, f)) = self.plugin_field_owned() else {
            return;
        };
        if f.secret || !form::steppable(&f.kind) || self.plugin_blocked(cx) {
            return;
        }
        let now = self.plugin_value(&sec, &f);
        let Some(next) = form::step(&f, &now, forward, big, wrap) else {
            return;
        };
        match f.kind {
            FieldKind::Int { .. } | FieldKind::Float { .. } => {
                self.plugins.step = Some(PluginStep {
                    key: sec.key.clone(),
                    field: f.key.clone(),
                    value: next,
                    due: cx.now() + super::STEP_DEBOUNCE,
                });
            }
            _ => {
                let _ = self.plugin_commit(&sec, &f, Some(&next), Origin::OneShot, api, cx);
            }
        }
    }

    /// Toggles the selected bool, takes the next choice (wrapping), or
    /// edits anything else.
    pub(super) fn plugin_toggle(&mut self, api: Option<&dyn SettingsApi>, cx: &mut ToolCx) {
        let Some((sec, f)) = self.plugin_field_owned() else {
            return;
        };
        match (&f.kind, f.secret) {
            (FieldKind::Bool { .. }, false) => {
                let on = self.plugin_value(&sec, &f).as_bool().unwrap_or(false);
                let _ = self.plugin_commit(
                    &sec,
                    &f,
                    Some(&FieldValue::Bool(!on)),
                    Origin::OneShot,
                    api,
                    cx,
                );
            }
            (FieldKind::Choice { .. }, false) => self.plugin_step(true, false, true, api, cx),
            _ => self.plugin_edit(api, cx),
        }
    }

    /// `Enter` on the selected plugin row.
    pub(super) fn plugin_edit(&mut self, api: Option<&dyn SettingsApi>, cx: &mut ToolCx) {
        let Some((sec, f)) = self.plugin_field_owned() else {
            return;
        };
        if f.secret {
            self.plugin_open_input(None, cx);
            return;
        }
        match &f.kind {
            FieldKind::Bool { .. } => self.plugin_toggle(api, cx),
            FieldKind::Choice { .. } => self.plugin_value_menu(&sec, &f, cx),
            FieldKind::List { .. } | FieldKind::Map { .. } => {
                if self.plugin_blocked(cx) {
                    return;
                }
                // A value that is not a list is fixed (replaced) first.
                if let FieldState::Invalid { .. } = self.plugin_state(&sec, &f) {
                    let empty = f.default_value();
                    let target = Self::plugin_target(&sec, &f);
                    if let (Some(target), Some(text)) = (target, form::toml_text(&empty)) {
                        let expect = self.expect_of(&target);
                        let _ = self.commit(
                            Write {
                                target,
                                op: EditOp::Set(EditValue::Raw(text)),
                                origin: Origin::OneShot,
                                expect,
                                also: Vec::new(),
                                say: None,
                            },
                            api,
                            cx,
                        );
                    }
                    return;
                }
                self.plugins.editor = Some(Editor {
                    key: sec.key.clone(),
                    field: f.key.clone(),
                    row: 0,
                    input: None,
                });
            }
            _ => self.plugin_open_input(None, cx),
        }
    }

    /// The value menu of a plugin choice: every choice by name.
    fn plugin_value_menu(&mut self, sec: &PluginSection, f: &FieldSpec, cx: &mut ToolCx) {
        let FieldKind::Choice { choices, .. } = &f.kind else {
            return;
        };
        if self.plugin_blocked(cx) {
            return;
        }
        let now = self.plugin_value(sec, f);
        let entries: Vec<Entry> = choices
            .iter()
            .enumerate()
            .map(|(i, c)| {
                Item::new(Action::Settings(SettingsCmd::MenuPick(i)))
                    .label(form::choice_name(&c.label, &c.value))
                    .checked(now == FieldValue::Choice(c.value.clone()))
                    .into()
            })
            .collect();
        let mut menu = Menu::new(entries);
        menu.select_first();
        if let Some(p) = self.row_cell() {
            menu = menu.at(p);
        }
        cx.request(AppRequest::OpenOverlay(Box::new(
            crate::app::Overlay::Menu(menu),
        )));
    }

    /// Takes choice `choice` of the selected plugin field.
    pub(super) fn plugin_pick(
        &mut self,
        choice: usize,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) {
        let Some((sec, f)) = self.plugin_field_owned() else {
            return;
        };
        let FieldKind::Choice { choices, .. } = &f.kind else {
            return;
        };
        let Some(c) = choices.get(choice) else { return };
        let next = FieldValue::Choice(c.value.clone());
        if self.plugin_value(&sec, &f) == next
            && matches!(self.plugin_state(&sec, &f), FieldState::Value { .. })
        {
            return;
        }
        let _ = self.plugin_commit(&sec, &f, Some(&next), Origin::OneShot, api, cx);
    }

    /// Opens the inline input on the selected plugin field (`first`: a
    /// typed digit replaces the value). A secret's input is masked and
    /// starts empty; an invalid value's starts from the default.
    pub(super) fn plugin_open_input(&mut self, first: Option<char>, cx: &mut ToolCx) {
        self.reveal = None;
        let Some((sec, f)) = self.plugin_field_owned() else {
            return;
        };
        if self.plugin_blocked(cx) {
            return;
        }
        let Some(target) = Self::plugin_target(&sec, &f) else {
            return;
        };
        let line = if f.secret {
            if let FieldState::Secret(SecretView::Unavailable(_)) = self.plugin_state(&sec, &f) {
                cx.toast(NO_KEYCHAIN_TOAST, ToastLevel::Warn);
                return;
            }
            LineInput::secret()
        } else if !form::typed(&f.kind) {
            if matches!(f.kind, FieldKind::Bytes { .. } | FieldKind::Toggle { .. }) {
                cx.toast(edit_in_config(&f), ToastLevel::Info);
            }
            return;
        } else {
            match first {
                Some(c) => LineInput::new(&c.to_string()),
                None => {
                    LineInput::selected(&form::input_text(&f.kind, &self.plugin_value(&sec, &f)))
                }
            }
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
        self.plugin_live_check();
    }

    /// The plugin field the open input edits.
    fn plugin_input_field(&self) -> Option<(PluginSection, FieldSpec)> {
        let i = self.input.as_ref()?;
        match i.target.path.as_slice() {
            [table, key] if table == PLUGINS_TABLE && i.target.setting.is_none() => {
                let sec = self.plugins.registry.plugin(key)?;
                let f = sec.field(&i.target.key)?;
                Some((sec.clone(), f.clone()))
            }
            _ => None,
        }
    }

    /// True while the open input edits a plugin field.
    pub(super) fn plugin_input_open(&self) -> bool {
        self.input
            .as_ref()
            .is_some_and(|i| i.target.path.first().map(String::as_str) == Some(PLUGINS_TABLE))
    }

    /// The live check of a plugin input: the one validator's message, at
    /// once (it parses one value, not the whole config).
    pub(super) fn plugin_live_check(&mut self) {
        let Some((_, f)) = self.plugin_input_field() else {
            return;
        };
        // A secret is not checked, and its text is never copied out.
        let error = if f.secret {
            None
        } else {
            let text = self
                .input
                .as_ref()
                .map(|i| i.line.text().to_owned())
                .unwrap_or_default();
            form::parse_input(&f, &text).err()
        };
        if let Some(i) = self.input.as_mut() {
            i.error = error;
        }
        self.live_due = None;
    }

    /// `Enter` in a plugin input (or a click elsewhere, `leaving`): one
    /// write if the value fits; a secret goes to the keychain.
    pub(super) fn plugin_commit_input(
        &mut self,
        leaving: bool,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) {
        self.reveal = None;
        let Some((sec, f)) = self.plugin_input_field() else {
            // Its plugin went meanwhile: the edit is dropped.
            self.input = None;
            return;
        };
        if f.secret {
            // Taken, never cloned: the input is zeroed when it drops here,
            // and the text lives on only inside the `Secret` (zeroed too).
            let Some(input) = self.input.take() else {
                return;
            };
            if input.line.text().is_empty() {
                return;
            }
            let secret = Secret::new(input.line.text());
            drop(input);
            match api
                .and_then(|a| a.set_plugin_secret(sec.key.clone(), f.key.clone(), Some(secret)))
            {
                Some(request) => {
                    self.plugins
                        .secret_saves
                        .push((request, label_of(&f, 24), false));
                }
                None => cx.toast(NO_KEYCHAIN_TOAST, ToastLevel::Warn),
            }
            return;
        }
        let Some(input) = self.input.clone() else {
            return;
        };
        let text = input.line.text().to_owned();
        match form::parse_input(&f, &text) {
            Ok(value) => {
                self.input = None;
                // A conflict the user chose to overwrite expects what the
                // file holds now.
                if let Some(now) = &input.conflict {
                    self.shown.insert(dotted(&sec.key, &f.key), now.clone());
                }
                let sent = self.plugin_commit(&sec, &f, Some(&value), Origin::Input(text), api, cx);
                if !sent && !leaving {
                    self.input = Some(input);
                }
            }
            Err(msg) if leaving => {
                self.input = None;
                cx.toast(
                    crate::ui::ellipsize(&format!("Not saved · {msg}"), 44),
                    ToastLevel::Warn,
                );
            }
            Err(msg) => {
                if let Some(i) = self.input.as_mut() {
                    i.error = Some(msg);
                }
            }
        }
    }

    /// Shows or hides the selected secret (asks the keychain, off the UI
    /// thread).
    pub(super) fn plugin_reveal(&mut self, api: Option<&dyn SettingsApi>, cx: &mut ToolCx) {
        let Some((sec, f)) = self.plugin_field_owned() else {
            return;
        };
        if !f.secret {
            cx.toast("Nothing to show here", ToastLevel::Info);
            return;
        }
        let d = dotted(&sec.key, &f.key);
        if self.revealed(&d) {
            self.reveal = None;
            self.plugins.shown = None;
            return;
        }
        match self.plugin_state(&sec, &f) {
            FieldState::Secret(SecretView::Set) => {
                self.plugins.reveal_request =
                    api.and_then(|a| a.reveal_plugin_secret(sec.key.clone(), f.key.clone()));
                if self.plugins.reveal_request.is_none() {
                    cx.toast(NO_KEYCHAIN_TOAST, ToastLevel::Warn);
                }
            }
            FieldState::Secret(SecretView::Unavailable(_)) => {
                cx.toast(NO_KEYCHAIN_TOAST, ToastLevel::Warn);
            }
            _ => cx.toast("Nothing stored to show", ToastLevel::Info),
        }
    }

    /// `Del` on the selected plugin row; true if it was handled here (a
    /// secret: asks first, then removes it from the keychain). Anything
    /// else is the ordinary reset of its key.
    pub(super) fn plugin_reset(
        &mut self,
        confirmed: bool,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) -> bool {
        let Some((sec, f)) = self.plugin_field_owned() else {
            return false;
        };
        if self.preview {
            cx.toast(PREVIEW_TOAST, ToastLevel::Info);
            return true;
        }
        if !f.secret {
            self.plugins.step = None;
            return false;
        }
        match self.plugin_state(&sec, &f) {
            // The key in the file is removed by the ordinary reset.
            FieldState::Secret(SecretView::InConfig) => false,
            FieldState::Secret(SecretView::Unavailable(_)) => {
                cx.toast(NO_KEYCHAIN_TOAST, ToastLevel::Warn);
                true
            }
            FieldState::Secret(SecretView::Set) if !confirmed => {
                // §18.5: Cancel the default, no letter accelerators, the
                // body wrapped, as the §5.4 guards (QA-2703).
                let mut d = crate::dialog::Dialog::confirm(
                    crate::tools::ToolId::Settings,
                    "Remove the stored secret?",
                    vec![format!(
                        "{} of {} {} is deleted from the system keychain. The plugin can \
                         no longer read it.",
                        label_of(&f, 24),
                        form::PLUGIN_MARK,
                        form::chrome(&sec.plugin_id, 16)
                    )],
                    "Tab, Enter remove · Esc cancels".to_owned(),
                    "Remove",
                    true,
                );
                d.paragraphs = true;
                d.selected = crate::dialog::Button::Cancel;
                d.accelerators = false;
                self.questions.ask(
                    &d,
                    Pending::RemovePluginSecret(sec.key.clone(), f.key.clone()),
                );
                cx.request(AppRequest::Confirm(Box::new(d)));
                true
            }
            FieldState::Secret(SecretView::Set) => {
                self.plugin_remove_secret(&sec.key, &f.key, api, cx);
                true
            }
            _ => {
                cx.toast("Nothing stored to remove", ToastLevel::Info);
                true
            }
        }
    }

    /// Removes secret `field` of section `key` from the keychain (the
    /// dialog was confirmed).
    pub(super) fn plugin_remove_secret(
        &mut self,
        key: &str,
        field: &str,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) {
        let label = self
            .plugins
            .registry
            .plugin(key)
            .and_then(|s| s.field(field))
            .map_or_else(|| field.to_owned(), |f| label_of(f, 24));
        self.reveal = None;
        self.plugins.shown = None;
        match api.and_then(|a| a.set_plugin_secret(key.to_owned(), field.to_owned(), None)) {
            Some(request) => self.plugins.secret_saves.push((request, label, true)),
            None => cx.toast(NO_KEYCHAIN_TOAST, ToastLevel::Warn),
        }
    }

    /// Copies the selected plugin value (a secret only while shown; a
    /// list one item per line).
    pub(super) fn plugin_copy(&self, cx: &mut ToolCx) {
        let Some((sec, f)) = self.plugin_field() else {
            return;
        };
        let text = match self.plugin_state(sec, f) {
            FieldState::Secret(_) => match self.plugin_secret_shown(&sec.key, &f.key) {
                Some(s) => s.to_owned(),
                None => {
                    cx.toast_keys(
                        "Secret hidden · {settings.reveal} shows it first",
                        ToastLevel::Info,
                    );
                    return;
                }
            },
            FieldState::Invalid { raw, .. } => raw,
            FieldState::Value { value, .. } => match (&f.kind, &value) {
                (FieldKind::List { item, .. }, FieldValue::List(items)) => items
                    .iter()
                    .map(|v| form::item_text(item, v))
                    .collect::<Vec<_>>()
                    .join("\n"),
                (FieldKind::Map { value: kind, .. }, FieldValue::Map(entries)) => entries
                    .iter()
                    .map(|(k, v)| format!("{k} = {}", form::item_text(kind, v)))
                    .collect::<Vec<_>>()
                    .join("\n"),
                _ => form::item_text(&f.kind, &value),
            },
        };
        cx.request(AppRequest::Copy {
            text,
            what: "value",
        });
    }

    // ---- the list and map editor (§18.4) -----------------------------------------

    /// The field the editor is open on, and its value.
    pub fn editor_field(&self) -> Option<(&PluginSection, &FieldSpec, FieldValue)> {
        let ed = self.plugins.editor.as_ref()?;
        let sec = self.plugins.registry.plugin(&ed.key)?;
        let f = sec.field(&ed.field)?;
        Some((sec, f, self.plugin_value(sec, f)))
    }

    fn editor_owned(&self) -> Option<(PluginSection, FieldSpec, FieldValue)> {
        self.editor_field()
            .map(|(s, f, v)| (s.clone(), f.clone(), v))
    }

    /// Writes the editor's collection as `next` (checked against the
    /// field's caps first).
    fn editor_write(
        &mut self,
        sec: &PluginSection,
        f: &FieldSpec,
        next: &FieldValue,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) -> bool {
        let checked = form::to_toml(next)
            .ok_or_else(|| "not a value".to_owned())
            .and_then(|v| f.parse(&v).map_err(|e| e.reason()));
        match checked {
            Ok(v) => self.plugin_commit(sec, f, Some(&v), Origin::OneShot, api, cx),
            Err(msg) => {
                cx.toast(
                    crate::ui::ellipsize(&format!("Not saved · {msg}"), 44),
                    ToastLevel::Warn,
                );
                false
            }
        }
    }

    /// Opens the editor's input for the selected row (the add row starts
    /// a new item; a full collection says so).
    fn editor_begin(&mut self, cx: &mut ToolCx) {
        let Some((_, f, value)) = self.editor_owned() else {
            return;
        };
        let (n, cap) = form::collection_len(&f, &value);
        let Some(ed) = self.plugins.editor.as_mut() else {
            return;
        };
        let is_map = matches!(f.kind, FieldKind::Map { .. });
        if ed.row >= n {
            if n >= cap {
                let text = if is_map {
                    format!("Map is full · {cap} entries")
                } else {
                    format!("List is full · {cap} items")
                };
                cx.toast(text, ToastLevel::Info);
                return;
            }
            let what = if is_map {
                Editing::NewKey
            } else {
                Editing::NewItem
            };
            ed.input = Some((what, LineInput::new(""), None));
            return;
        }
        let Some(kind) = form::inner_kind(&f.kind) else {
            return;
        };
        let text = match &value {
            FieldValue::List(items) => items.get(ed.row).map(|v| form::item_text(kind, v)),
            FieldValue::Map(entries) => entries.get(ed.row).map(|(_, v)| form::item_text(kind, v)),
            _ => None,
        };
        if let Some(text) = text {
            ed.input = Some((Editing::Item(ed.row), LineInput::selected(&text), None));
        }
    }

    /// The live message of the editor's input.
    fn editor_check(&mut self) {
        let Some((_, f, value)) = self.editor_owned() else {
            return;
        };
        let Some(kind) = form::inner_kind(&f.kind).cloned() else {
            return;
        };
        let Some((what, line, error)) = self.plugins.editor.as_mut().and_then(|e| e.input.as_mut())
        else {
            return;
        };
        let text = line.text();
        *error = match what {
            Editing::NewKey if text.is_empty() => None,
            Editing::NewKey => form::map_key_error(text, &form::map_entries(&value)),
            _ if text.is_empty() => None,
            _ => form::parse_item(&kind, text).err(),
        };
    }

    /// `Enter` in the editor's input.
    fn editor_commit(&mut self, api: Option<&dyn SettingsApi>, cx: &mut ToolCx) {
        let Some((sec, f, value)) = self.editor_owned() else {
            return;
        };
        let Some(kind) = form::inner_kind(&f.kind).cloned() else {
            return;
        };
        let Some((what, line, _)) = self.plugins.editor.as_ref().and_then(|e| e.input.clone())
        else {
            return;
        };
        let text = line.text().to_owned();
        let fail = |t: &mut Self, msg: String| {
            if let Some((_, _, e)) = t.plugins.editor.as_mut().and_then(|e| e.input.as_mut()) {
                *e = Some(msg);
            }
        };
        if let Editing::NewKey = what {
            if let Some(msg) = form::map_key_error(&text, &form::map_entries(&value)) {
                fail(self, msg);
                return;
            }
            // A bool value needs no typing: the entry starts off.
            if let FieldKind::Bool { .. } = kind {
                let mut entries = form::map_entries(&value);
                entries.push((text, FieldValue::Bool(false)));
                if self.editor_write(&sec, &f, &FieldValue::Map(entries), api, cx) {
                    self.editor_close_input(true);
                }
                return;
            }
            if let Some(ed) = self.plugins.editor.as_mut() {
                ed.input = Some((Editing::NewValue(text), LineInput::new(""), None));
            }
            return;
        }
        // A list never gets an empty item (QA-2708): Enter on an empty
        // add row closes it, and an item emptied by an edit is refused.
        if text.is_empty() && matches!(value, FieldValue::List(_)) {
            match what {
                Editing::NewItem => self.editor_close_input(false),
                _ => fail(self, "an item is never empty · Del removes it".to_owned()),
            }
            return;
        }
        let item = match form::parse_item(&kind, &text) {
            Ok(v) => v,
            Err(msg) => {
                fail(self, msg);
                return;
            }
        };
        let next = match (&what, value) {
            (Editing::Item(i), FieldValue::List(mut items)) => {
                match items.get_mut(*i) {
                    Some(slot) => *slot = item,
                    None => return,
                }
                FieldValue::List(items)
            }
            (Editing::Item(i), FieldValue::Map(mut entries)) => {
                match entries.get_mut(*i) {
                    Some(slot) => slot.1 = item,
                    None => return,
                }
                FieldValue::Map(entries)
            }
            (Editing::NewItem, FieldValue::List(mut items)) => {
                items.push(item);
                FieldValue::List(items)
            }
            (Editing::NewValue(k), FieldValue::Map(mut entries)) => {
                entries.push((k.clone(), item));
                FieldValue::Map(entries)
            }
            _ => return,
        };
        if self.editor_write(&sec, &f, &next, api, cx) {
            self.editor_close_input(!matches!(what, Editing::Item(_)));
        }
    }

    /// Closes the editor's input; after an add, the add row is selected
    /// again (the next `Enter` adds another).
    fn editor_close_input(&mut self, added: bool) {
        let n = self
            .editor_field()
            .map_or(0, |(_, f, v)| form::collection_len(f, &v).0);
        if let Some(ed) = self.plugins.editor.as_mut() {
            ed.input = None;
            if added {
                ed.row = n;
            }
        }
    }

    /// Removes row `at` of the editor's collection (one write).
    fn editor_remove(&mut self, at: usize, api: Option<&dyn SettingsApi>, cx: &mut ToolCx) {
        let Some((sec, f, value)) = self.editor_owned() else {
            return;
        };
        let next = match value {
            FieldValue::List(mut items) if at < items.len() => {
                items.remove(at);
                FieldValue::List(items)
            }
            FieldValue::Map(mut entries) if at < entries.len() => {
                entries.remove(at);
                FieldValue::Map(entries)
            }
            _ => return,
        };
        let _ = self.editor_write(&sec, &f, &next, api, cx);
    }

    /// Moves list item `at` up or down (one write); maps keep the file's
    /// order.
    fn editor_move(&mut self, at: usize, up: bool, api: Option<&dyn SettingsApi>, cx: &mut ToolCx) {
        let Some((sec, f, value)) = self.editor_owned() else {
            return;
        };
        let FieldValue::List(mut items) = value else {
            cx.toast("A map keeps its order", ToastLevel::Info);
            return;
        };
        let to = if up {
            at.checked_sub(1)
        } else {
            Some(at + 1).filter(|t| *t < items.len())
        };
        let Some(to) = to.filter(|_| at < items.len()) else {
            return;
        };
        items.swap(at, to);
        if self.editor_write(&sec, &f, &FieldValue::List(items), api, cx) {
            if let Some(ed) = self.plugins.editor.as_mut() {
                ed.row = to;
            }
        }
    }

    /// An action while the editor is open: it takes the keys and the
    /// clicks. `None` lets the action through (the palette, a resize).
    pub(super) fn editor_action(
        &mut self,
        action: &Action,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) -> Option<Handled> {
        let (n, is_bool_map) = match self.editor_field() {
            Some((_, f, v)) => (
                form::collection_len(f, &v).0,
                matches!(&f.kind, FieldKind::Map { value, .. } if matches!(**value, FieldKind::Bool { .. })),
            ),
            // Its plugin or its field went: closed.
            None => {
                self.plugins.editor = None;
                return None;
            }
        };
        let ed = self.plugins.editor.as_mut()?;
        ed.row = ed.row.min(n);
        let row = ed.row;
        // The input first: it takes every key.
        if let Some((_, line, _)) = ed.input.as_mut() {
            let mouse = matches!(
                action,
                Action::Click(_) | Action::DoubleClick(_) | Action::Settings(_)
            );
            if !mouse || matches!(action, Action::Settings(SettingsCmd::Edit)) {
                match line.handle(action) {
                    InputOutcome::Commit => self.editor_commit(api, cx),
                    InputOutcome::Cancel => ed.input = None,
                    InputOutcome::Edited => self.editor_check(),
                    InputOutcome::Ignored => {
                        if matches!(action, Action::Settings(SettingsCmd::Edit)) {
                            self.editor_commit(api, cx);
                        } else {
                            return None;
                        }
                    }
                }
                return Some(Handled::Yes);
            }
            // A click drops the half-typed item, then acts.
            ed.input = None;
        }
        match action {
            Action::ScrollUp => ed.row = row.saturating_sub(1),
            Action::ScrollDown => ed.row = (row + 1).min(n),
            Action::ScrollTop | Action::PageUp => ed.row = 0,
            Action::ScrollBottom | Action::PageDown => ed.row = n,
            Action::Cancel | Action::Settings(SettingsCmd::EditorClose) => {
                self.plugins.editor = None;
            }
            Action::Confirm | Action::Settings(SettingsCmd::Edit) => {
                if is_bool_map && row < n {
                    self.editor_toggle(row, api, cx);
                } else {
                    self.editor_begin(cx);
                }
            }
            Action::Settings(SettingsCmd::Toggle) if is_bool_map && row < n => {
                self.editor_toggle(row, api, cx);
            }
            Action::Settings(SettingsCmd::Reset) if row < n => self.editor_remove(row, api, cx),
            Action::Settings(SettingsCmd::MoveUp) if row < n => {
                self.editor_move(row, true, api, cx);
            }
            Action::Settings(SettingsCmd::MoveDown) if row < n => {
                self.editor_move(row, false, api, cx);
            }
            Action::Settings(SettingsCmd::EditorAdd) => {
                ed.row = n;
                self.editor_begin(cx);
            }
            Action::Settings(SettingsCmd::EditorRow(i)) => {
                let i = (*i).min(n);
                let again = i == row;
                ed.row = i;
                // A click on the selected row edits it (as a double click).
                if again {
                    if is_bool_map && i < n {
                        self.editor_toggle(i, api, cx);
                    } else {
                        self.editor_begin(cx);
                    }
                }
            }
            Action::Settings(SettingsCmd::EditorMove(i, up)) => {
                self.editor_move(*i, *up, api, cx);
            }
            Action::Settings(SettingsCmd::EditorRemove(i)) => self.editor_remove(*i, api, cx),
            Action::Settings(SettingsCmd::Undo) => self.undo_last(api, cx),
            // A click outside the editor closes it; nothing is lost.
            Action::Click(_) => self.plugins.editor = None,
            Action::DoubleClick(_) | Action::Settings(_) | Action::Copy | Action::Search => {}
            Action::FocusNext | Action::FocusPrev => {}
            _ => return None,
        }
        Some(Handled::Yes)
    }

    /// Flips the bool value of map entry `at` (one write).
    fn editor_toggle(&mut self, at: usize, api: Option<&dyn SettingsApi>, cx: &mut ToolCx) {
        let Some((sec, f, FieldValue::Map(mut entries))) = self.editor_owned() else {
            return;
        };
        if let Some((_, FieldValue::Bool(b))) = entries.get_mut(at) {
            *b = !*b;
            let _ = self.editor_write(&sec, &f, &FieldValue::Map(entries), api, cx);
        }
    }

    // ---- search --------------------------------------------------------------------

    /// The first plugin field whose label, key or help holds `want`
    /// (lower case): its section's config key and its row. Searched after
    /// every built-in section (§18.1).
    pub(super) fn find_plugin_field(&self, want: &str) -> Option<(String, usize)> {
        self.plugins.registry.plugins().iter().find_map(|sec| {
            sec.fields
                .iter()
                .position(|f| {
                    f.label.to_lowercase().contains(want)
                        || f.key.contains(want)
                        || f.help.to_lowercase().contains(want)
                })
                .map(|row| (sec.key.clone(), row))
        })
    }
}

/// `◇ <plugin>: <what>` for a toast, the plugin id cut so it fits 44
/// cells (down to 4).
pub fn plugin_toast(plugin: &str, what: &str) -> String {
    let room = 44u16.saturating_sub(crate::ui::width(what) + 4).max(4);
    format!(
        "{} {}: {what}",
        form::PLUGIN_MARK,
        form::middle_cut(&form::chrome(plugin, 64), room)
    )
}
