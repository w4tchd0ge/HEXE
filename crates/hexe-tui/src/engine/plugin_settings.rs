//! Plugin settings and stored data, engine side (PC2,
//! `docs/arch/plugin-contributions.md` §6.2, §6.6).
//!
//! - **What is registered**: [`SettingsUpdate`] (the sections, the refused
//!   ones, the values that do not fit, the secrets' states, the stores)
//!   goes to the UI as [`EngineNotice::PluginSettings`] whenever it
//!   changes. It is built on the plugin views' coordinator thread
//!   ([`super::plugin_views`]), which calls no plugin code.
//! - **Values**: the app hands over the `[plugins.<key>]` tables of
//!   `config.toml` (and the open project's) after every load
//!   ([`PluginSettingsApi::set_tables`]); the registry checks them and
//!   queues the changed keys, which the coordinator hands to each
//!   plugin's worker ([`hexe_core::plugin::PluginRegistry::settings_changed`]
//!   runs there, contained; never on the UI thread or a runtime thread).
//! - **Secrets** (D10): a `secret` field lives in the OS keychain, service
//!   `hexe`, account `plugin/<plugin id>/<field>` (the id, not the folded
//!   config key, so `a.b` and `a-b` never share one). They are read off the UI
//!   thread when a section registers and after every change, and handed to
//!   the registry; the UI is told only whether each is set. No keychain:
//!   the reason, and nothing is stored anywhere.
//! - **Stores**: the roots are set at engine start (`<project>/plugins`,
//!   `<data dir>/plugins`); a loop writes the dirty stores at most once a
//!   second on the blocking pool, and once more at shutdown.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, PoisonError};
use std::time::Duration;

use hexe_core::creds::{CredError, Secret, SecretBackend};
use hexe_core::field::{FieldSpec, FieldValue};
use hexe_core::plugin::{PluginRegistry, StoreScope};

use super::notice::{EngineNotice, NoticeTx, RequestId};
use super::EngineHandle;

/// How often dirty stores are written.
const FLUSH_EVERY: Duration = Duration::from_secs(1);

/// The keychain account of secret `field` of plugin `plugin_id` (service
/// `hexe`). Owned by the plugin id, never the folded config key: two ids
/// that fold to one key never read each other's secret.
pub fn secret_account(plugin_id: &str, field: &str) -> String {
    format!("plugin/{plugin_id}/{field}")
}

/// A settings section a plugin registered.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingsRow {
    /// The plugin's id.
    pub plugin: String,
    /// The plugin's display name (empty when the host could not be asked).
    pub name: String,
    /// Its config key.
    pub key: String,
    /// The section title (untrusted).
    pub title: String,
    /// The fields, clamped by the core.
    pub fields: Vec<FieldSpec>,
    /// The fields an open project may set.
    pub project: Vec<String>,
    /// Which registration this is.
    pub generation: u64,
    /// PC6 (`plugin-views.md` §13.8): the section of a directory plugin
    /// that is not loaded, from its manifest; `None` once it registered.
    pub pending: Option<SectionPending>,
}

/// A section shown from a manifest before its plugin runs (PC6 §13.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SectionPending {
    /// The plugin asks before it loads.
    pub asks: bool,
    /// Its files changed since the user last answered.
    pub changed: bool,
}

/// Whether a secret field holds a value. Never the value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretState {
    /// The keychain holds nothing for it.
    Unset,
    /// The keychain holds it.
    Set,
    /// The keychain cannot be used, and why (plain words).
    Unavailable(String),
}

/// One secret field's state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretRow {
    /// The section's config key.
    pub key: String,
    /// The field's key.
    pub field: String,
    /// Whether it is set.
    pub state: SecretState,
}

/// A value that does not fit its field (the plugin reads the default).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProblemRow {
    /// The plugin's id.
    pub plugin: String,
    /// The field's key.
    pub field: String,
    /// hexe's reason (never the value).
    pub reason: String,
    /// The value is the open project's.
    pub project: bool,
}

/// One store of a plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreRow {
    /// The plugin's id.
    pub plugin: String,
    /// Its config key.
    pub key: String,
    /// Which store.
    pub scope: StoreScope,
    /// Keys it holds.
    pub keys: usize,
    /// Bytes it takes on disk.
    pub bytes: usize,
}

/// A store file hexe could not read (left alone).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreProblemRow {
    /// The plugin's id.
    pub plugin: String,
    /// Its config key.
    pub key: String,
    /// Which store.
    pub scope: StoreScope,
    /// Why.
    pub reason: String,
}

/// Everything the UI shows of plugin settings and stores.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SettingsUpdate {
    /// The registered sections, in registration order.
    pub sections: Vec<SettingsRow>,
    /// Refused sections: plugin id and the engine's reason.
    pub refused: Vec<(String, String)>,
    /// Values that do not fit.
    pub problems: Vec<ProblemRow>,
    /// The values an open project sets now: config key, field, value.
    pub overrides: Vec<(String, String, FieldValue)>,
    /// Every secret field's state.
    pub secrets: Vec<SecretRow>,
    /// The stores in memory.
    pub stores: Vec<StoreRow>,
    /// Store files that could not be read.
    pub store_problems: Vec<StoreProblemRow>,
    /// A project is open (its store has a folder).
    pub project_open: bool,
}

/// What a keychain error says to the user (never an account or a value).
fn cred_reason(e: &CredError) -> String {
    crate::ui::ellipsize(&e.to_string(), 80)
}

fn lock<T>(m: &StdMutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Called when something the notice shows may have changed.
type Refresh = Arc<dyn Fn() + Send + Sync>;

/// The engine's plugin settings service.
pub struct SettingsSvc {
    registry: PluginRegistry,
    backend: Arc<dyn SecretBackend>,
    /// The secrets' states as last read.
    secrets: StdMutex<Vec<SecretRow>>,
    /// The sections whose secrets were read: config key and generation.
    synced: StdMutex<Vec<(String, u64)>>,
    /// The number of the last applied [`PluginSettingsApi::set_tables`]
    /// call and the config keys it handed to the registry with a table.
    tables: StdMutex<(u64, Vec<String>)>,
    /// The number of the last `set_tables` call.
    tables_seq: AtomicU64,
    last: StdMutex<Option<SettingsUpdate>>,
    refresh: StdMutex<Option<Refresh>>,
    rt: tokio::runtime::Handle,
    /// The directory plugins' scan (PC6): the sections of those not
    /// loaded come from their manifests.
    packages: StdMutex<Option<super::plugin_packages::Packages>>,
}

impl std::fmt::Debug for SettingsSvc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SettingsSvc").finish_non_exhaustive()
    }
}

impl SettingsSvc {
    /// The service over `registry`, with the store roots set: `project`
    /// is the open project's folder, `data` hexe's data folder. Must be
    /// called inside the runtime.
    pub fn start(
        registry: PluginRegistry,
        backend: Arc<dyn SecretBackend>,
        project: Option<PathBuf>,
        data: Option<PathBuf>,
    ) -> Arc<Self> {
        registry.set_store_root(StoreScope::Project, project.map(|p| p.join("plugins")));
        registry.set_store_root(StoreScope::User, data.map(|p| p.join("plugins")));
        let svc = Arc::new(Self {
            registry,
            backend,
            secrets: StdMutex::default(),
            synced: StdMutex::default(),
            tables: StdMutex::default(),
            tables_seq: AtomicU64::new(0),
            last: StdMutex::default(),
            refresh: StdMutex::default(),
            rt: tokio::runtime::Handle::current(),
            packages: StdMutex::default(),
        });
        let weak = Arc::downgrade(&svc);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(FLUSH_EVERY);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                let Some(svc) = weak.upgrade() else { return };
                let written = tokio::task::spawn_blocking(move || {
                    let n = svc.flush_stores();
                    if n > 0 {
                        svc.refresh();
                    }
                })
                .await;
                if written.is_err() {
                    return;
                }
            }
        });
        svc
    }

    /// Sets what is called when the notice may have changed (the plugin
    /// views' coordinator looks again). It must return at once.
    pub(super) fn on_refresh(&self, hook: Refresh) {
        *lock(&self.refresh) = Some(hook);
    }

    /// Looks again (PC6: after a scan of the plugins folder, whose
    /// manifests give the sections of plugins that are not loaded).
    pub(super) fn poke(&self) {
        self.refresh();
    }

    fn refresh(&self) {
        let hook = lock(&self.refresh).clone();
        if let Some(hook) = hook {
            hook();
        }
    }

    /// Writes every dirty store (blocking); how many were dirty. A
    /// failed write is logged and counted as a store problem by the core.
    pub(super) fn flush_stores(&self) -> usize {
        let mut n = 0;
        for (key, scope) in self.registry.take_dirty_stores() {
            // Counted whatever the outcome: what the UI shows of the
            // store (its keys, or why it was not written) is news.
            n += 1;
            match self.registry.write_store(&key, scope) {
                Ok(_) => {}
                Err(e) => {
                    tracing::warn!(plugin_key = %key, scope = scope.label(), error = %e, "plugin store not written");
                }
            }
        }
        n
    }

    /// The final flush (shutdown), on the blocking pool.
    pub(super) async fn flush_now(self: &Arc<Self>) {
        let svc = Arc::clone(self);
        let _ = tokio::task::spawn_blocking(move || svc.flush_stores()).await;
    }

    /// What the UI should know now, when it differs from what it was last
    /// told. `names` are the plugins' display names by id. Calls no
    /// plugin code and does no I/O: the keychain is read on the blocking
    /// pool when a section is new, and this is called again when it has
    /// answered. Called only by the plugin views' coordinator.
    pub(super) fn update(self: &Arc<Self>, names: &[(String, String)]) -> Option<SettingsUpdate> {
        let sections: Vec<SettingsRow> = self
            .registry
            .registered_settings()
            .into_iter()
            .map(|r| SettingsRow {
                name: names
                    .iter()
                    .find(|(id, _)| *id == r.plugin_id)
                    .map(|(_, n)| n.clone())
                    .unwrap_or_default(),
                plugin: r.plugin_id,
                key: r.key,
                title: r.section.title,
                fields: r.section.fields,
                project: r.section.project,
                generation: r.generation,
                pending: None,
            })
            .collect();
        // PC6 §13.8: then the directory plugins that are not loaded, by
        // id, from their manifests (no plugin code runs).
        let mut sections = sections;
        let packages = lock(&self.packages).clone();
        if let Some(pk) = packages {
            // Not `registry.access(id)`: a load that failed may have
            // described the plugin without loading it.
            let pending = super::plugin_packages::unloaded_sections(&pk, |id| {
                sections.iter().any(|s| s.plugin == id)
            });
            for (plugin, name, section, asks, changed) in pending {
                let Some(key) = hexe_core::plugin::plugin_key(&plugin) else {
                    continue;
                };
                // Two plugins on one key: the loaded one keeps it.
                if sections.iter().any(|s| s.key == key) {
                    continue;
                }
                sections.push(SettingsRow {
                    plugin,
                    name,
                    key,
                    title: section.title,
                    fields: section.fields,
                    project: section.project,
                    generation: 0,
                    pending: Some(SectionPending { asks, changed }),
                });
            }
        }
        // A section that is new (or registered again) has its secrets read.
        let now: Vec<(String, u64)> = sections
            .iter()
            .filter(|s| s.fields.iter().any(|f| f.secret))
            .map(|s| (s.key.clone(), s.generation))
            .collect();
        let stale = {
            let mut synced = lock(&self.synced);
            let stale = now.iter().any(|s| !synced.contains(s));
            if stale {
                synced.clone_from(&now);
            } else {
                synced.retain(|s| now.contains(s));
            }
            stale
        };
        // A plugin went or came: what it stored is written now.
        let plugins_changed = lock(&self.last).as_ref().is_none_or(|l| {
            l.sections
                .iter()
                .map(|s| s.generation)
                .ne(sections.iter().map(|s| s.generation))
        });
        if stale || plugins_changed {
            let svc = Arc::clone(self);
            self.rt.spawn_blocking(move || {
                svc.flush_stores();
                if stale {
                    svc.read_secrets();
                    svc.refresh();
                }
            });
        }
        let secrets: Vec<SecretRow> = {
            let known = lock(&self.secrets);
            sections
                .iter()
                .flat_map(|s| {
                    s.fields
                        .iter()
                        .filter(|f| f.secret)
                        .map(|f| (s.key.clone(), f.key.clone()))
                })
                .map(|(key, field)| {
                    let state = known
                        .iter()
                        .find(|r| r.key == key && r.field == field)
                        .map_or(SecretState::Unset, |r| r.state.clone());
                    SecretRow { key, field, state }
                })
                .collect()
        };
        let update = SettingsUpdate {
            refused: self
                .registry
                .settings_refusals()
                .into_iter()
                .map(|r| (r.plugin_id, r.reason))
                .collect(),
            problems: self
                .registry
                .settings_problems()
                .into_iter()
                .map(|(plugin, p)| ProblemRow {
                    plugin,
                    field: p.field,
                    reason: p.reason,
                    project: p.project,
                })
                .collect(),
            overrides: sections
                .iter()
                .flat_map(|s| {
                    self.registry
                        .project_overrides(&s.key)
                        .into_iter()
                        .map(|(f, v)| (s.key.clone(), f, v))
                })
                .collect(),
            secrets,
            stores: self
                .registry
                .stores()
                .into_iter()
                .map(|s| StoreRow {
                    plugin: s.plugin_id,
                    key: s.key,
                    scope: s.scope,
                    keys: s.keys,
                    bytes: s.bytes,
                })
                .collect(),
            store_problems: self
                .registry
                .store_problems()
                .into_iter()
                .map(|p| StoreProblemRow {
                    plugin: p.plugin_id,
                    key: p.key,
                    scope: p.scope,
                    reason: p.reason,
                })
                .collect(),
            project_open: self.registry.store_root(StoreScope::Project).is_some(),
            sections,
        };
        let mut last = lock(&self.last);
        // Before anything was said the UI knows of nothing: an empty
        // update is no news then.
        let known = last.clone().unwrap_or_default();
        if known == update {
            *last = Some(update);
            return None;
        }
        *last = Some(update.clone());
        Some(update)
    }

    /// Reads every registered secret field from the keychain (blocking)
    /// and hands the texts to the registry; the states are kept for the
    /// next [`Self::update`]. The text is never logged.
    fn read_secrets(&self) {
        let mut states = Vec::new();
        for section in self.registry.registered_settings() {
            let mut texts = Vec::new();
            for f in section.section.fields.iter().filter(|f| f.secret) {
                let state = match self
                    .backend
                    .get(&secret_account(&section.plugin_id, &f.key))
                {
                    Ok(secret) if !secret.is_empty() => {
                        texts.push((f.key.clone(), secret));
                        SecretState::Set
                    }
                    Ok(_) | Err(CredError::Missing | CredError::NotFound) => SecretState::Unset,
                    Err(e) => SecretState::Unavailable(cred_reason(&e)),
                };
                states.push(SecretRow {
                    key: section.key.clone(),
                    field: f.key.clone(),
                    state,
                });
            }
            self.registry.set_secrets(&section.key, texts);
        }
        *lock(&self.secrets) = states;
    }

    /// Applies the plugin tables of [`PluginSettingsApi::set_tables`] call
    /// number `seq` (blocking). One apply runs at a time, and one older
    /// than the last applied is dropped: two quick writes can never leave
    /// the plugins on the first one's values. False when dropped.
    pub(super) fn apply_tables(
        &self,
        seq: u64,
        user: Vec<(String, toml::Table)>,
        project: Vec<(String, toml::Table)>,
    ) -> bool {
        let mut known = lock(&self.tables);
        if seq <= known.0 {
            return false;
        }
        known.0 = seq;
        let gone: Vec<String> = known
            .1
            .iter()
            .filter(|k| !user.iter().any(|(u, _)| u == *k))
            .cloned()
            .collect();
        known.1 = user.iter().map(|(k, _)| k.clone()).collect();
        // Held to the end, so the next apply waits for this one.
        for key in gone {
            self.registry.set_values(&key, toml::Table::new());
        }
        for (key, table) in user {
            self.registry.set_values(&key, table);
        }
        self.registry.set_project_values(project);
        true
    }

    /// The plugin whose section has config key `key` and declares secret
    /// `field`: the owner of its keychain account.
    fn secret_owner(&self, key: &str, field: &str) -> Option<String> {
        self.registry
            .registered_settings()
            .into_iter()
            .find(|s| s.key == key && s.section.fields.iter().any(|f| f.secret && f.key == field))
            .map(|s| s.plugin_id)
            // PC6: a manifest's section before its plugin runs (§13.8).
            .or_else(|| {
                lock(&self.last).as_ref().and_then(|u| {
                    u.sections
                        .iter()
                        .find(|s| {
                            s.pending.is_some()
                                && s.key == key
                                && s.fields.iter().any(|f| f.secret && f.key == field)
                        })
                        .map(|s| s.plugin.clone())
                })
            })
    }
}

/// Request-id access to plugin settings and stores
/// ([`EngineHandle::plugin_settings`]).
#[derive(Debug, Clone, Copy)]
pub struct PluginSettingsApi<'a> {
    handle: &'a EngineHandle,
}

impl<'a> PluginSettingsApi<'a> {
    pub(super) fn new(handle: &'a EngineHandle) -> Self {
        Self { handle }
    }

    fn svc(&self) -> Arc<SettingsSvc> {
        Arc::clone(&self.handle.inner.plugin_settings)
    }

    /// Hands over the plugin tables of a loaded config: `user` is
    /// `[plugins.<key>]` of `config.toml`, `project` is
    /// `[settings.plugins.<key>]` of the open project. A key that was
    /// handed over before and is absent now reads as empty. Returns at
    /// once; the registry is told on the blocking pool, the plugins on
    /// their workers.
    pub fn set_tables(
        &self,
        user: Vec<(String, toml::Table)>,
        project: Vec<(String, toml::Table)>,
    ) {
        let svc = self.svc();
        // Numbered here, in call order: the tasks may run in any order.
        let seq = svc.tables_seq.fetch_add(1, Ordering::Relaxed) + 1;
        tokio::task::spawn_blocking(move || {
            if svc.apply_tables(seq, user, project) {
                svc.refresh();
            }
        });
    }

    /// Stores (`Some`) or removes (`None`) secret `field` of the section
    /// with config key `key` in the keychain, off the UI thread; answered
    /// by [`EngineNotice::PluginSecretSaved`]. Refused for a field that is
    /// not a registered secret.
    pub fn set_secret(&self, key: String, field: String, value: Option<Secret>) -> RequestId {
        let request = self.handle.next_request();
        let svc = self.svc();
        let ui = self.handle.inner.ui.clone();
        tokio::spawn(async move {
            let (k, f) = (key.clone(), field.clone());
            let job = tokio::task::spawn_blocking(move || {
                let Some(owner) = svc.secret_owner(&k, &f) else {
                    return Err("not a secret field of a loaded plugin".to_owned());
                };
                let account = secret_account(&owner, &f);
                let done = match &value {
                    Some(v) => svc.backend.set(&account, v),
                    None => match svc.backend.delete(&account) {
                        Err(CredError::Missing | CredError::NotFound) => Ok(()),
                        other => other,
                    },
                };
                svc.read_secrets();
                svc.refresh();
                done.map_err(|e| cred_reason(&e))
            });
            let result = match tokio::time::timeout(super::creds::KEYCHAIN_TIMEOUT, job).await {
                Ok(Ok(r)) => r,
                Ok(Err(_)) => Err("the keychain call failed".to_owned()),
                Err(_) => Err(super::creds::NOT_ANSWERING.to_owned()),
            };
            ui.deliver(EngineNotice::PluginSecretSaved {
                request,
                key,
                field,
                result,
            })
            .await;
        });
        request
    }

    /// Reads secret `field` of the section with config key `key` from the
    /// keychain for the 30 s reveal; answered by
    /// [`EngineNotice::PluginSecret`].
    pub fn reveal_secret(&self, key: String, field: String) -> RequestId {
        let request = self.handle.next_request();
        let svc = self.svc();
        let ui = self.handle.inner.ui.clone();
        tokio::spawn(async move {
            let (k, f) = (key.clone(), field.clone());
            let job = tokio::task::spawn_blocking(move || {
                let owner = svc.secret_owner(&k, &f)?;
                svc.backend.get(&secret_account(&owner, &f)).ok()
            });
            let value = tokio::time::timeout(super::creds::KEYCHAIN_TIMEOUT, job)
                .await
                .ok()
                .and_then(Result::ok)
                .flatten();
            ui.deliver(EngineNotice::PluginSecret {
                request,
                key,
                field,
                value,
            })
            .await;
        });
        request
    }

    /// Deletes the stored data of plugin `plugin` (its id: stores are
    /// owned by the id, never by the folded config key) in `scope`, off
    /// the UI thread; answered by [`EngineNotice::PluginStoreDeleted`].
    /// Refused when the store belongs to another plugin.
    pub fn delete_store(&self, plugin: String, scope: StoreScope) -> RequestId {
        let request = self.handle.next_request();
        let svc = self.svc();
        let ui = self.handle.inner.ui.clone();
        tokio::spawn(async move {
            let id = plugin.clone();
            let job = tokio::task::spawn_blocking(move || {
                let done = svc.registry.delete_store(&id, scope);
                svc.refresh();
                done.map_err(|e| crate::ui::ellipsize(&e.to_string(), 80))
            });
            let result = job
                .await
                .unwrap_or_else(|_| Err("the delete did not finish".to_owned()));
            ui.deliver(EngineNotice::PluginStoreDeleted {
                request,
                plugin,
                scope,
                result,
            })
            .await;
        });
        request
    }
}

/// Starts the service for `slot`'s registry and ties it to the slot.
pub(super) fn spawn(
    slot: &super::plugins::PluginsSlot,
    backend: Arc<dyn SecretBackend>,
    project: Option<PathBuf>,
    data: Option<PathBuf>,
    _ui: &NoticeTx,
) -> Arc<SettingsSvc> {
    let svc = SettingsSvc::start(slot.registry(), backend, project, data);
    *lock(&svc.packages) = Some(slot.packages());
    slot.set_settings(Arc::clone(&svc));
    svc
}
