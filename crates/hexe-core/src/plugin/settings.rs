//! Plugin settings (PC2, `docs/arch/plugin-contributions.md` §6.2): a
//! plugin declares **one section** of [`FieldSpec`]s, reads the values and
//! is told which changed. It has no write call.
//!
//! The plugin side is [`Registrar::settings`] and the [`SettingsHandle`] it
//! returns. The host side is on [`PluginRegistry`]: the sections registered
//! ([`PluginRegistry::registered_settings`]), the ones refused and why
//! ([`PluginRegistry::settings_refusals`]), the values a front end read from
//! its config ([`PluginRegistry::set_values`]) and the change notifications
//! that follow ([`PluginRegistry::take_settings_changes`],
//! [`PluginRegistry::settings_changed`]).
//!
//! Where the values are kept is the front end's business: the registry is
//! handed one table per **config key** ([`plugin_key`]: the plugin id with
//! `.` written `-`) and checks each value against the plugin's fields. A
//! value that does not fit reads as the field's default and is reported as
//! a [`SettingsProblem`]; a field marked `secret` is never read from that
//! table at all (design D10: secrets live in the OS keychain).
//!
//! A refusal (a second section, a taken config key, a field that cannot be
//! declared) is recorded, not a fault: the plugin's other surfaces stand.

use std::sync::{Arc, Mutex, PoisonError, Weak};

use crate::contain::contained;
use crate::creds::Secret;
use crate::field::{clamp_fields, validate_fields, FieldSpec, FieldValue};

use super::capability::Capability;
use super::registry::{Inner, PluginRegistry, Registrar, Registration, Surface};
use super::view::{fold_plugin_id, valid_plugin_id};
use super::{Plugin, PluginError};

/// Longest section title, in characters.
pub const MAX_SETTINGS_TITLE: usize = 48;
/// Most config tables kept for plugins that are not registered (the oldest
/// is forgotten first).
const MAX_TABLES: usize = 256;
/// Most refused sections remembered per plugin.
const MAX_REFUSALS: usize = 4;

/// The config key of `plugin_id`: the id with every `.` written `-` (the
/// rule a view's config key folds the plugin id with). `None` when the id
/// is not a plugin id. Two ids can fold to one key (`a.b` and `a-b`): the
/// second section is refused.
pub fn plugin_key(plugin_id: &str) -> Option<String> {
    valid_plugin_id(plugin_id).then(|| fold_plugin_id(plugin_id))
}

/// What a plugin declares: one section of fields.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct SettingsSection {
    /// The section's title (one line, at most [`MAX_SETTINGS_TITLE`]
    /// characters).
    pub title: String,
    /// Its fields, in form order (at most
    /// [`MAX_FIELDS`](crate::field::MAX_FIELDS)).
    pub fields: Vec<FieldSpec>,
    /// The keys of the fields an open project may set (design D11): each
    /// names a declared field that is not a secret. Empty: none.
    pub project: Vec<String>,
}

impl SettingsSection {
    /// A section.
    pub fn new(title: impl Into<String>, fields: Vec<FieldSpec>) -> Self {
        Self {
            title: title.into(),
            fields,
            project: Vec::new(),
        }
    }

    /// The same section, with `keys` as the fields an open project may
    /// set (`project.toml [settings.plugins.<key>]`; the project's value
    /// wins over the user's).
    #[must_use]
    pub fn with_project(mut self, keys: Vec<String>) -> Self {
        self.project = keys;
        self
    }
}

/// A settings section a plugin registered, as the engine lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct RegisteredSettings {
    /// The plugin that owns it.
    pub plugin_id: String,
    /// Its config key ([`plugin_key`]).
    pub key: String,
    /// What the plugin declared, clamped.
    pub section: SettingsSection,
    /// Which registration this is: a number no other registration in this
    /// registry has (a reloaded plugin's section comes back with another).
    pub generation: u64,
}

/// A settings section that was refused at registration (reported, never
/// dropped silently).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedSettings {
    /// The plugin that offered it.
    pub plugin_id: String,
    /// Why it was refused.
    pub reason: String,
}

/// A value in a plugin's config table that does not fit its field: the
/// field reads as its default. The reason never carries the value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsProblem {
    /// The field's key.
    pub field: String,
    /// What was expected.
    pub reason: String,
    /// The value is the open project's (`project.toml`), not the user's.
    pub project: bool,
}

/// One registered section with its current values.
pub(super) struct SettingsSlot {
    slot_id: u64,
    plugin_id: String,
    key: String,
    /// Who is told what changed.
    plugin: Arc<dyn Plugin>,
    section: SettingsSection,
    /// Every field that is not a secret, with its validated value or its
    /// default.
    values: Vec<(String, FieldValue)>,
    problems: Vec<SettingsProblem>,
}

/// The registry's settings store.
#[derive(Default)]
pub(super) struct SettingsState {
    slots: Vec<SettingsSlot>,
    refused: Vec<RefusedSettings>,
    /// The table last handed over per config key, registered or not.
    tables: Vec<(String, toml::Table)>,
    /// Changed keys per plugin, not yet taken.
    changes: Vec<(String, Vec<String>)>,
    /// The open project's table per config key (D11), registered or not.
    project: Vec<(String, toml::Table)>,
    /// The secrets the host read from its keychain, per config key (D10):
    /// field key and text. Held only while the section is registered.
    secrets: Vec<(String, Vec<(String, Secret)>)>,
}

impl SettingsState {
    /// Removes the section registered as `slot_id` (its handle dropped).
    pub(super) fn remove(&mut self, slot_id: u64) {
        if let Some(slot) = self.slots.iter().find(|s| s.slot_id == slot_id) {
            let key = slot.key.clone();
            // Nobody is left to read them (the texts are wiped on drop).
            self.secrets.retain(|(k, _)| *k != key);
        }
        self.slots.retain(|s| s.slot_id != slot_id);
    }

    /// Queues `changed` as changed keys of `plugin_id`.
    fn queue_changes(&mut self, plugin_id: String, changed: Vec<String>) {
        if changed.is_empty() {
            return;
        }
        match self.changes.iter_mut().find(|(p, _)| *p == plugin_id) {
            Some((_, keys)) => {
                for k in changed {
                    if !keys.contains(&k) {
                        keys.push(k);
                    }
                }
            }
            None => self.changes.push((plugin_id, changed)),
        }
    }

    /// Reads the slot of config key `key` again from its tables; the keys
    /// whose value changed are queued.
    fn resolve_again(&mut self, key: &str) -> Vec<SettingsProblem> {
        let table = self.tables.iter().find(|(k, _)| k == key).map(|(_, t)| t);
        let project = self.project.iter().find(|(k, _)| k == key).map(|(_, t)| t);
        let Some(slot) = self.slots.iter_mut().find(|s| s.key == key) else {
            return Vec::new();
        };
        let (values, problems) = resolve(&slot.section, table, project);
        let changed: Vec<String> = values
            .iter()
            .filter(|(k, v)| !slot.values.iter().any(|(ok, ov)| ok == k && ov == v))
            .map(|(k, _)| k.clone())
            .collect();
        slot.values = values;
        slot.problems.clone_from(&problems);
        let plugin_id = slot.plugin_id.clone();
        self.queue_changes(plugin_id, changed);
        problems
    }
}

/// The values of `section` read from `table`, and what did not fit.
fn resolve(
    section: &SettingsSection,
    table: Option<&toml::Table>,
    project: Option<&toml::Table>,
) -> (Vec<(String, FieldValue)>, Vec<SettingsProblem>) {
    let mut values = Vec::with_capacity(section.fields.len());
    let mut problems = Vec::new();
    for field in &section.fields {
        let raw = table.and_then(|t| t.get(&field.key));
        if field.secret {
            // Never read from a config table, never echoed.
            if raw.is_some() {
                problems.push(SettingsProblem {
                    field: field.key.clone(),
                    reason: "a secret is kept in the keychain, not in the config file".to_owned(),
                    project: false,
                });
            }
            continue;
        }
        let value = match raw.map(|v| field.parse(v)) {
            None => field.default_value(),
            Some(Ok(value)) => value,
            Some(Err(e)) => {
                problems.push(SettingsProblem {
                    field: field.key.clone(),
                    reason: e.reason(),
                    project: false,
                });
                field.default_value()
            }
        };
        // D11: the open project's value wins for a field declared
        // `project`; one that does not fit leaves the user's value.
        let theirs = project
            .filter(|_| section.project.contains(&field.key))
            .and_then(|t| t.get(&field.key));
        let value = match theirs.map(|v| field.parse(v)) {
            None => value,
            Some(Ok(v)) => v,
            Some(Err(e)) => {
                problems.push(SettingsProblem {
                    field: field.key.clone(),
                    reason: format!("project value: {}", e.reason()),
                    project: true,
                });
                value
            }
        };
        values.push((field.key.clone(), value));
    }
    (values, problems)
}

/// True for a section title: one line of 1 to [`MAX_SETTINGS_TITLE`]
/// characters.
fn title_ok(title: &str) -> bool {
    let n = title.chars().count();
    (1..=MAX_SETTINGS_TITLE).contains(&n) && !title.chars().any(char::is_control)
}

impl PluginRegistry {
    /// Registers `plugin_id`'s settings section; the handle deregisters on
    /// drop. The fields are checked and cut to the caps
    /// ([`clamp_fields`]). Refused, with the reason kept
    /// ([`PluginRegistry::settings_refusals`]): a plugin id that is not
    /// one, a second section, a config key another plugin holds, a title
    /// that is not one line, more than 32 fields, a field that cannot be
    /// declared ([`FieldSpec::validate`]). `plugin` is who
    /// [`PluginRegistry::settings_changed`] tells.
    pub fn register_settings(
        &self,
        plugin_id: &str,
        plugin: Arc<dyn Plugin>,
        mut section: SettingsSection,
    ) -> Result<(Registration, SettingsHandle), PluginError> {
        let Some(key) = plugin_key(plugin_id) else {
            return Err(self.refuse_settings(plugin_id, "the plugin id is not valid".to_owned()));
        };
        if !title_ok(&section.title) {
            return Err(self.refuse_settings(
                plugin_id,
                format!("the title is 1 to {MAX_SETTINGS_TITLE} characters on one line"),
            ));
        }
        if let Err(e) = validate_fields(&section.fields) {
            return Err(self.refuse_settings(plugin_id, e.to_string()));
        }
        clamp_fields(&mut section.fields);
        // Every repeat goes, adjacent or not; the first keeps its place.
        let mut seen = std::collections::BTreeSet::new();
        section.project.retain(|k| seen.insert(k.clone()));
        for key in &section.project {
            match section.fields.iter().find(|f| f.key == *key) {
                None => {
                    return Err(self.refuse_settings(
                        plugin_id,
                        "a project field names a field the section does not declare".to_owned(),
                    ));
                }
                Some(f) if f.secret => {
                    return Err(self.refuse_settings(
                        plugin_id,
                        "a secret cannot be set by a project".to_owned(),
                    ));
                }
                Some(_) => {}
            }
        }
        let outcome = {
            let mut inner = self.lock();
            let taken = inner
                .settings
                .slots
                .iter()
                .find(|s| s.plugin_id == plugin_id || s.key == key)
                .map(|s| s.plugin_id.clone());
            match taken {
                Some(other) if other == plugin_id => {
                    Err("one settings section per plugin".to_owned())
                }
                Some(other) => Err(format!("config key taken by {other}")),
                None => {
                    let (values, problems) = {
                        let state = &inner.settings;
                        let table = state.tables.iter().find(|(k, _)| *k == key);
                        let project = state.project.iter().find(|(k, _)| *k == key);
                        resolve(&section, table.map(|(_, t)| t), project.map(|(_, t)| t))
                    };
                    let slot_id = Self::next_id(&mut inner);
                    inner.settings.slots.push(SettingsSlot {
                        slot_id,
                        plugin_id: plugin_id.to_owned(),
                        key,
                        plugin,
                        section,
                        values,
                        problems,
                    });
                    Ok(slot_id)
                }
            }
        };
        match outcome {
            Ok(slot_id) => Ok((
                self.handle(Surface::Settings, slot_id),
                SettingsHandle {
                    plugin_id: plugin_id.to_owned(),
                    inner: self.downgrade_inner(),
                },
            )),
            Err(reason) => Err(self.refuse_settings(plugin_id, reason)),
        }
    }

    /// Records a refused section and returns the error the plugin gets.
    pub(super) fn refuse_settings(&self, plugin_id: &str, reason: String) -> PluginError {
        tracing::warn!(plugin = plugin_id, %reason, "plugin settings refused");
        let mut inner = self.lock();
        let own = inner
            .settings
            .refused
            .iter()
            .filter(|r| r.plugin_id == plugin_id)
            .count();
        if own < MAX_REFUSALS {
            inner.settings.refused.push(RefusedSettings {
                plugin_id: plugin_id.to_owned(),
                reason: reason.clone(),
            });
        }
        PluginError::Registration(format!("settings refused: {reason}"))
    }

    /// Forgets `plugin_id`'s refused sections (it registers again, or was
    /// unloaded).
    pub(in crate::plugin) fn clear_settings_refusals(&self, plugin_id: &str) {
        self.lock()
            .settings
            .refused
            .retain(|r| r.plugin_id != plugin_id);
    }

    /// The settings sections registered, in registration order. A plugin
    /// that was disabled by a fault keeps its section until it is reloaded
    /// or unloaded, so its values can still be shown and edited.
    pub fn registered_settings(&self) -> Vec<RegisteredSettings> {
        self.lock()
            .settings
            .slots
            .iter()
            .map(|s| RegisteredSettings {
                plugin_id: s.plugin_id.clone(),
                key: s.key.clone(),
                section: s.section.clone(),
                generation: s.slot_id,
            })
            .collect()
    }

    /// The settings sections refused at registration, with why. A refusal
    /// is not a fault: the plugin's other surfaces stand.
    pub fn settings_refusals(&self) -> Vec<RefusedSettings> {
        self.lock().settings.refused.clone()
    }

    /// The values that did not fit their field, per registered plugin id
    /// (each such field reads as its default).
    pub fn settings_problems(&self) -> Vec<(String, SettingsProblem)> {
        self.lock()
            .settings
            .slots
            .iter()
            .flat_map(|s| {
                s.problems
                    .iter()
                    .map(|p| (s.plugin_id.clone(), p.clone()))
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// Hands over the config table of the plugin whose config key is `key`
    /// ([`plugin_key`]); an empty table says the config holds nothing for
    /// it. The table is kept, so a plugin that registers later reads it.
    /// While the plugin's section is registered, each value is checked
    /// against its field: one that does not fit reads as the default and
    /// comes back as a problem, and the keys whose value changed are
    /// queued for [`PluginRegistry::take_settings_changes`]. Keys the
    /// section does not declare are ignored. Calls no plugin code.
    pub fn set_values(&self, key: &str, table: toml::Table) -> Vec<SettingsProblem> {
        let mut inner = self.lock();
        let state = &mut inner.settings;
        state.tables.retain(|(k, _)| k != key);
        if !table.is_empty() {
            if state.tables.len() >= MAX_TABLES {
                state.tables.remove(0);
            }
            state.tables.push((key.to_owned(), table));
        }
        state.resolve_again(key)
    }

    /// Hands over what the open project sets for plugins (design D11:
    /// `project.toml [settings.plugins.<key>]`), one table per config key;
    /// an empty list says no project is open or it sets nothing. Replaces
    /// what was handed over before. Only fields a section declared
    /// `project` read it, and there the project's value wins; one that
    /// does not fit is a problem marked `project` and the user's value
    /// stands. Changed keys are queued like those of
    /// [`PluginRegistry::set_values`]. Calls no plugin code.
    pub fn set_project_values(&self, tables: Vec<(String, toml::Table)>) {
        let mut inner = self.lock();
        let state = &mut inner.settings;
        let mut keys: Vec<String> = state.project.iter().map(|(k, _)| k.clone()).collect();
        keys.extend(tables.iter().map(|(k, _)| k.clone()));
        keys.sort();
        keys.dedup();
        state.project = tables
            .into_iter()
            .filter(|(_, t)| !t.is_empty())
            .take(MAX_TABLES)
            .collect();
        for key in keys {
            state.resolve_again(&key);
        }
    }

    /// The fields of config key `key` whose value is the open project's
    /// now (declared `project`, set by the project, and fitting).
    pub fn project_overrides(&self, key: &str) -> Vec<(String, FieldValue)> {
        let inner = self.lock();
        let state = &inner.settings;
        let Some(slot) = state.slots.iter().find(|s| s.key == key) else {
            return Vec::new();
        };
        let Some((_, table)) = state.project.iter().find(|(k, _)| k == key) else {
            return Vec::new();
        };
        slot.section
            .fields
            .iter()
            .filter(|f| !f.secret && slot.section.project.contains(&f.key))
            .filter_map(|f| Some((f.key.clone(), f.parse(table.get(&f.key)?).ok()?)))
            .collect()
    }

    /// Hands over the secrets the host read from its keychain for the
    /// section registered under config key `key` (design D10): field key
    /// and text, for fields declared `secret`. Replaces what was handed
    /// over before; a field left out reads as not set. Ignored while no
    /// section is registered under `key` (nothing is kept for a plugin
    /// that is not loaded), and forgotten when the section goes. The keys
    /// whose text changed are queued like those of
    /// [`PluginRegistry::set_values`]; the text is never logged. Calls no
    /// plugin code.
    pub fn set_secrets(&self, key: &str, secrets: Vec<(String, Secret)>) {
        let mut inner = self.lock();
        let state = &mut inner.settings;
        let Some(slot) = state.slots.iter().find(|s| s.key == key) else {
            return;
        };
        let plugin_id = slot.plugin_id.clone();
        let secrets: Vec<(String, Secret)> = secrets
            .into_iter()
            .filter(|(k, _)| slot.section.fields.iter().any(|f| f.secret && f.key == *k))
            .collect();
        let before = state
            .secrets
            .iter()
            .position(|(k, _)| k == key)
            .map(|i| state.secrets.remove(i).1)
            .unwrap_or_default();
        let text = |set: &[(String, Secret)], field: &str| {
            set.iter()
                .find(|(k, _)| k == field)
                .map(|(_, s)| s.expose().to_owned())
        };
        let mut fields: Vec<&String> = before.iter().chain(&secrets).map(|(k, _)| k).collect();
        fields.sort();
        fields.dedup();
        let changed: Vec<String> = fields
            .into_iter()
            .filter(|f| text(&before, f) != text(&secrets, f))
            .cloned()
            .collect();
        if !secrets.is_empty() {
            state.secrets.push((key.to_owned(), secrets));
        }
        state.queue_changes(plugin_id, changed);
    }

    /// Takes the change notifications queued by
    /// [`PluginRegistry::set_values`]: per plugin id, the keys whose value
    /// changed. The caller hands each to
    /// [`PluginRegistry::settings_changed`] on that plugin's worker.
    pub fn take_settings_changes(&self) -> Vec<(String, Vec<String>)> {
        std::mem::take(&mut self.lock().settings.changes)
    }

    /// Tells `plugin_id` which of its settings changed
    /// ([`Plugin::on_settings_changed`]), contained: a panic disables the
    /// plugin and records a [`PluginFault`](super::PluginFault) on
    /// [`Surface::Settings`], like any hook. False when the plugin has no
    /// section registered, is disabled, or panicked. May take as long as
    /// the plugin does: call it on the plugin's worker thread, never on a
    /// thread that must not wait.
    pub fn settings_changed(&self, plugin_id: &str, keys: &[String]) -> bool {
        let plugin = {
            let inner = self.lock();
            if inner.is_disabled(plugin_id) {
                None
            } else {
                inner
                    .settings
                    .slots
                    .iter()
                    .find(|s| s.plugin_id == plugin_id)
                    .map(|s| Arc::clone(&s.plugin))
            }
        };
        let Some(plugin) = plugin else {
            return false;
        };
        match contained(|| plugin.on_settings_changed(keys)) {
            Ok(()) => true,
            Err(msg) => {
                self.record_fault(plugin_id, Surface::Settings, msg);
                false
            }
        }
    }
}

impl Registrar<'_> {
    /// Declares the plugin's settings section (one per plugin). The fields
    /// are drawn, validated and stored by hexe; the plugin reads them
    /// through the returned [`SettingsHandle`] and hears of changes in
    /// [`Plugin::on_settings_changed`]. A refused section is an `Err` the
    /// plugin may ignore: its other surfaces stand and the Extensions tab
    /// lists the reason.
    pub fn settings(&self, section: SettingsSection) -> Result<SettingsHandle, PluginError> {
        let Some(plugin) = self.plugin() else {
            return Err(self
                .registry()
                .refuse_settings(self.plugin_id(), "no plugin to notify".to_owned()));
        };
        // PC6 (D9): a bare script can hold no capability, so it cannot
        // declare a secret either. Those fields are left out, recorded
        // as `needs a plugin.toml`; the rest of the section stands.
        let mut section = section;
        if self.registry().is_bare_script(self.plugin_id()) {
            let before = section.fields.len();
            section.fields.retain(|f| !f.secret);
            for _ in section.fields.len()..before {
                let _ = self.registry().gate(self.plugin_id(), &Capability::Secrets);
            }
            if before > 0 && section.fields.is_empty() {
                return Err(self
                    .registry()
                    .refuse_settings(self.plugin_id(), "needs a plugin.toml".to_owned()));
            }
        }
        // PC6: a directory plugin registers only what its manifest
        // declares (the subset rule): each field with the key, the kind
        // and the `secret` mark the manifest showed the user.
        if let Some(declared) = self.registry().declared_settings(self.plugin_id()) {
            let fits = declared.is_some_and(|d| {
                section
                    .fields
                    .iter()
                    .all(|f| d.iter().any(|x| x.matches(f)))
            });
            if !fits {
                self.registry().refuse_undeclared(self.plugin_id());
                return Err(self
                    .registry()
                    .refuse_settings(self.plugin_id(), "not declared in plugin.toml".to_owned()));
            }
        }
        let (reg, handle) = self
            .registry()
            .register_settings(self.plugin_id(), plugin, section)?;
        self.keep(reg, Surface::Settings);
        Ok(handle)
    }

    /// The check a secret read goes through when the plugin has no
    /// section registered (a script whose `settings()` was refused, or
    /// that has none, still asks `setting_secret`).
    pub(super) fn secret_gate(&self) -> SecretGate {
        SecretGate {
            plugin_id: self.plugin_id().to_owned(),
            inner: self.registry().downgrade_inner(),
        }
    }

    /// Records a settings section the plugin could not even declare (a
    /// script whose `settings()` is malformed), with why.
    pub fn refused_settings(&self, reason: String) {
        let _ = self.registry().refuse_settings(self.plugin_id(), reason);
    }
}

/// A plugin's view of its own settings: cheap to clone, usable from any
/// thread, read-only. It answers nothing once the plugin's section is
/// deregistered (unloaded, disabled) or the registry is gone.
#[derive(Clone)]
pub struct SettingsHandle {
    plugin_id: String,
    // Weak: the plugin keeps its handle, and the registry keeps the plugin.
    inner: Weak<Mutex<Inner>>,
}

impl PluginRegistry {
    /// A handle on plugin `plugin_id`'s settings, when it registered a
    /// section (the Oracle provider reads its configuration through it).
    pub fn settings_handle(&self, plugin_id: &str) -> Option<SettingsHandle> {
        let inner = self.lock();
        inner
            .settings
            .slots
            .iter()
            .any(|s| s.plugin_id == plugin_id)
            .then(|| SettingsHandle {
                plugin_id: plugin_id.to_owned(),
                inner: self.downgrade_inner(),
            })
    }
}

impl SettingsHandle {
    fn read<T>(&self, f: impl FnOnce(&SettingsSlot) -> T) -> Option<T> {
        let inner = self.inner.upgrade()?;
        let guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard
            .settings
            .slots
            .iter()
            .find(|s| s.plugin_id == self.plugin_id)
            .map(f)
    }

    /// The value of field `key`: what the user set, when it fits the
    /// field, else the field's default. `None` for a key the section does
    /// not declare and for a secret field (see
    /// [`secret`](Self::secret)).
    pub fn get(&self, key: &str) -> Option<FieldValue> {
        self.read(|slot| {
            slot.values
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.clone())
        })
        .flatten()
    }

    /// Every field that is not a secret, with its value, in form order.
    pub fn all(&self) -> Vec<(String, FieldValue)> {
        self.read(|slot| slot.values.clone()).unwrap_or_default()
    }

    /// The text of secret field `key`, as the host read it from the OS
    /// keychain (design D10; no plain-text fallback, nothing is read from
    /// a config file). `None` when it is not set, when the host has no
    /// keychain, and for a key that is not a secret field.
    ///
    /// PC6: every plugin needs `secrets` to read one. A directory plugin
    /// holds it by the user's grant, a native plugin by declaring it in
    /// [`Plugin::capabilities`]; a bare script cannot hold it. Without
    /// it the read answers `None` and is counted as a refusal (`needs
    /// secrets · not granted`, or `needs a plugin.toml` for a bare
    /// script, whatever key it names), never a fault.
    pub fn secret(&self, key: &str) -> Option<String> {
        let inner = self.inner.upgrade()?;
        let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.access.kind(&self.plugin_id) == Some(super::access::AccessKind::Script) {
            // Its section holds no secret field: say why, not just `()`.
            let _ = super::access::may_read_secret(&mut guard, &self.plugin_id);
            return None;
        }
        let declared = guard
            .settings
            .slots
            .iter()
            .find(|s| s.plugin_id == self.plugin_id)?
            .section
            .fields
            .iter()
            .any(|f| f.secret && f.key == key);
        if declared && !super::access::may_read_secret(&mut guard, &self.plugin_id) {
            return None;
        }
        let state = &guard.settings;
        let slot = state.slots.iter().find(|s| s.plugin_id == self.plugin_id)?;
        state
            .secrets
            .iter()
            .find(|(k, _)| *k == slot.key)?
            .1
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, s)| s.expose().to_owned())
    }

    /// `text` with every secret value HEXE holds for this plugin replaced
    /// by `<key>`: for text a script wrote (what it throws) that HEXE
    /// shows or logs. Only whole values are found, not ones the script
    /// encoded or cut.
    pub(super) fn redact(&self, text: String) -> String {
        let Some(inner) = self.inner.upgrade() else {
            return text;
        };
        let guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
        let state = &guard.settings;
        let Some(slot) = state.slots.iter().find(|s| s.plugin_id == self.plugin_id) else {
            return text;
        };
        let mut held: Vec<(&str, &str)> = state
            .secrets
            .iter()
            .filter(|(k, _)| *k == slot.key)
            .flat_map(|(_, list)| list.iter())
            .map(|(k, s)| (k.as_str(), s.expose()))
            .filter(|(_, s)| !s.is_empty())
            .collect();
        // The longest first: one secret may hold another.
        held.sort_by_key(|(_, s)| std::cmp::Reverse(s.len()));
        held.into_iter().fold(text, |text, (key, secret)| {
            if text.contains(secret) {
                text.replace(secret, &format!("<{key}>"))
            } else {
                text
            }
        })
    }
}

/// The `secrets` check of one plugin, for a secret read that has no
/// section to read from: it answers nothing, and says why.
#[derive(Clone)]
pub(super) struct SecretGate {
    plugin_id: String,
    inner: Weak<Mutex<Inner>>,
}

impl SecretGate {
    /// Checks the read: true when the plugin holds `secrets`; a refusal
    /// is recorded and counted with its reason.
    pub(super) fn check(&self) -> bool {
        let Some(inner) = self.inner.upgrade() else {
            return false;
        };
        let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
        super::access::may_read_secret(&mut guard, &self.plugin_id)
    }
}

impl std::fmt::Debug for SettingsHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SettingsHandle")
            .field("plugin_id", &self.plugin_id)
            .finish_non_exhaustive()
    }
}
