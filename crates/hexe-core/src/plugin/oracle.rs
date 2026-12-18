//! Oracle providers (PC7, `docs/arch/plugin-contributions.md` §6.9): a
//! plugin can be chosen as the Oracle backend.
//!
//! - A plugin registers an [`OracleProvider`] through
//!   [`Registrar::oracle_provider`]. It needs the `oracle.provider` grant,
//!   and a directory plugin may register only the names its `plugin.toml`
//!   declares under `[[oracle]]`; anything else is refused with the reason,
//!   recorded, never a fault.
//! - The engine asks [`PluginRegistry::oracle_backend`] for the backend the
//!   user picked (`[oracle] backend = "plugin:<id>/<name>"`). Every way it
//!   cannot be had is an `Err` with the reason the Oracle tab shows; there
//!   is **never a fallback** to another backend.
//! - The backend checks at every poll that the provider is still there and
//!   still granted ([`LiveCheck`]), so an unload, a fault or a revoke stops
//!   Oracle with the reason instead of leaving a hook behind (rule 8).

use std::sync::{Arc, PoisonError, Weak};

use super::capability::Capability;
use super::fetch::{FetchObserver, FetchPolicy, Fetcher};
use super::registry::{Inner, PluginRegistry, Registrar, Surface};
use super::settings::SettingsHandle;
use super::PluginError;
use crate::oast::{LiveCheck, OastBackend, OastError, ProviderNotice};

/// Most providers one plugin may register.
pub const MAX_PROVIDERS_PER_PLUGIN: usize = 8;
/// Longest provider title shown.
const MAX_TITLE: usize = 48;

/// What a provider is called.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OracleProviderMeta {
    /// `[a-z0-9_]{1,32}`, unique within the plugin.
    pub name: String,
    /// What Settings shows after `◇`.
    pub title: String,
}

/// What a provider gets to build its backend.
#[derive(Clone)]
pub struct OracleCx {
    /// The plugin's settings, when it registered a section.
    pub settings: Option<SettingsHandle>,
    /// HEXE's fetch for this plugin: granted hosts only (§6.10 (b)).
    pub fetcher: Fetcher,
    /// Whether the provider may still run; the backend checks it at every
    /// poll.
    pub live: LiveCheck,
    /// Tells the user about the running provider (a cut answer).
    pub notice: Option<ProviderNotice>,
}

impl std::fmt::Debug for OracleCx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OracleCx")
            .field("fetcher", &self.fetcher)
            .finish_non_exhaustive()
    }
}

/// A plugin's Oracle backend.
pub trait OracleProvider: Send + Sync {
    /// Its name and title.
    fn meta(&self) -> OracleProviderMeta;
    /// Builds the backend (no network I/O here).
    fn backend(&self, cx: &OracleCx) -> Result<Arc<dyn OastBackend>, OastError>;
}

/// A registered provider, as Settings lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OracleProviderInfo {
    /// The plugin that registered it.
    pub plugin_id: String,
    /// Its name.
    pub name: String,
    /// Its title (cleaned).
    pub title: String,
}

impl OracleProviderInfo {
    /// The `[oracle] backend` value that picks it.
    pub fn backend_value(&self) -> String {
        format!("plugin:{}/{}", self.plugin_id, self.name)
    }
}

struct ProviderSlot {
    slot_id: u64,
    info: OracleProviderInfo,
    provider: Arc<dyn OracleProvider>,
}

/// The registry's providers and refusals.
#[derive(Default)]
pub(super) struct OracleState {
    slots: Vec<ProviderSlot>,
    /// `(plugin, name, reason)` of refused registrations, newest last.
    refused: Vec<(String, String, String)>,
}

impl OracleState {
    pub(super) fn remove(&mut self, slot_id: u64) {
        self.slots.retain(|s| s.slot_id != slot_id);
    }

    fn refuse(&mut self, plugin: &str, name: &str, reason: String) {
        self.refused.retain(|(p, n, _)| !(p == plugin && n == name));
        if self.refused.len() >= 64 {
            self.refused.remove(0);
        }
        self.refused
            .push((plugin.to_owned(), name.to_owned(), reason));
    }
}

/// True when plugin `id` holds `cap` now; records nothing (polled often).
fn holds(inner: &Inner, id: &str, cap: &Capability) -> bool {
    inner.access.holds(id, cap)
}

impl Registrar<'_> {
    /// Registers an Oracle provider (API 1.7). Refused, with the reason
    /// recorded, when the plugin lacks `oracle.provider`, its manifest does
    /// not declare the name, the name is malformed or taken, or it has
    /// [`MAX_PROVIDERS_PER_PLUGIN`] already. Fails only when the
    /// provider's `meta` panicked.
    pub fn oracle_provider(&self, provider: Arc<dyn OracleProvider>) -> Result<(), PluginError> {
        let meta = crate::contain::contained(|| provider.meta())
            .map_err(|m| PluginError::Registration(format!("oracle provider panicked: {m}")))?;
        let plugin_id = self.plugin_id().to_owned();
        let registry = self.registry();
        let refusal = if !super::manifest::valid_oracle_name(&meta.name) {
            Some("the name is a-z, 0-9 and _, at most 32".to_owned())
        } else if let Err(reason) = registry.gate(&plugin_id, &Capability::OracleProvider) {
            Some(reason)
        } else if registry.access(&plugin_id).is_some_and(|(a, _)| {
            a.kind == super::AccessKind::Manifest && !a.declared_oracle.contains(&meta.name)
        }) {
            registry.refuse_undeclared(&plugin_id);
            Some("not declared in plugin.toml".to_owned())
        } else {
            None
        };
        let mut inner = registry.lock();
        let refusal = refusal.or_else(|| {
            let own = inner
                .oracle
                .slots
                .iter()
                .filter(|s| s.info.plugin_id == plugin_id);
            let mut n = 0;
            for s in own {
                if s.info.name == meta.name {
                    return Some("a provider of this name is registered".to_owned());
                }
                n += 1;
            }
            (n >= MAX_PROVIDERS_PER_PLUGIN)
                .then(|| format!("at most {MAX_PROVIDERS_PER_PLUGIN} providers"))
        });
        if let Some(reason) = refusal {
            tracing::warn!(plugin = %plugin_id, name = %meta.name, %reason, "oracle provider refused");
            inner.oracle.refuse(&plugin_id, &meta.name, reason);
            return Ok(());
        }
        inner
            .oracle
            .refused
            .retain(|(p, n, _)| !(p == &plugin_id && n == &meta.name));
        let title = super::command::clean_text(&meta.title, MAX_TITLE);
        let title = if title.trim().is_empty() {
            meta.name.clone()
        } else {
            title
        };
        let slot_id = PluginRegistry::next_id(&mut inner);
        inner.oracle.slots.push(ProviderSlot {
            slot_id,
            info: OracleProviderInfo {
                plugin_id,
                name: meta.name,
                title,
            },
            provider,
        });
        drop(inner);
        self.keep(registry.handle(Surface::Oracle, slot_id), Surface::Oracle);
        Ok(())
    }
}

impl PluginRegistry {
    /// The providers the user can pick: registered, granted, their plugin
    /// not disabled; in registration order.
    pub fn oracle_providers(&self) -> Vec<OracleProviderInfo> {
        let inner = self.lock();
        inner
            .oracle
            .slots
            .iter()
            .filter(|s| {
                !inner.is_disabled(&s.info.plugin_id)
                    && holds(&inner, &s.info.plugin_id, &Capability::OracleProvider)
            })
            .map(|s| s.info.clone())
            .collect()
    }

    /// Why provider `plugin`/`name` is not available, or `None` when it
    /// is. The words the Oracle tab shows.
    pub fn oracle_unavailable(&self, plugin: &str, name: &str) -> Option<String> {
        let inner = self.lock();
        let slot = inner
            .oracle
            .slots
            .iter()
            .find(|s| s.info.plugin_id == plugin && s.info.name == name);
        if slot.is_none() {
            if let Some((_, _, reason)) = inner
                .oracle
                .refused
                .iter()
                .rev()
                .find(|(p, n, _)| p == plugin && n == name)
            {
                return Some(format!("provider refused · {reason}"));
            }
            return Some(if inner.access.known(plugin) {
                format!("◇ {plugin} has no provider \"{name}\"")
            } else {
                format!("◇ {plugin} is not loaded")
            });
        }
        if inner.is_disabled(plugin) {
            return Some(format!("◇ {plugin} faulted"));
        }
        if !holds(&inner, plugin, &Capability::OracleProvider) {
            return Some("provider not granted".to_owned());
        }
        None
    }

    /// A number naming provider `plugin`/`name`'s current registration,
    /// `None` while it is not available: a change says its backend must be
    /// built again (reloaded) or Oracle stopped (unloaded, revoked).
    pub fn oracle_slot(&self, plugin: &str, name: &str) -> Option<u64> {
        if self.oracle_unavailable(plugin, name).is_some() {
            return None;
        }
        let inner = self.lock();
        inner
            .oracle
            .slots
            .iter()
            .find(|s| s.info.plugin_id == plugin && s.info.name == name)
            .map(|s| s.slot_id)
    }

    /// The hosts plugin `id` may fetch from now.
    pub fn granted_hosts(&self, id: &str) -> Vec<String> {
        self.access(id)
            .map(|(a, _)| {
                a.granted
                    .into_iter()
                    .filter_map(|c| match c {
                        Capability::Net(h) => Some(h),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Builds the backend of provider `plugin`/`name`. `policy` says
    /// which hosts are in the project's scope and which listeners are
    /// HEXE's own (fetch refuses them); `observer` hears of every fetch;
    /// `notice` tells the user about the running provider. `Err` is the
    /// reason Oracle stays off.
    pub fn oracle_backend(
        &self,
        plugin: &str,
        name: &str,
        policy: impl Into<FetchPolicy>,
        observer: Option<FetchObserver>,
        notice: Option<ProviderNotice>,
    ) -> Result<Arc<dyn OastBackend>, String> {
        if let Some(why) = self.oracle_unavailable(plugin, name) {
            return Err(why);
        }
        let (provider, slot_id) = {
            let inner = self.lock();
            let slot = inner
                .oracle
                .slots
                .iter()
                .find(|s| s.info.plugin_id == plugin && s.info.name == name)
                .ok_or_else(|| format!("◇ {plugin} is not loaded"))?;
            (Arc::clone(&slot.provider), slot.slot_id)
        };
        let fetcher = Fetcher::new(plugin, self.clone(), policy)
            .map_err(|e| e.to_string())?
            .with_observer(observer);
        let weak: Weak<_> = self.downgrade_inner();
        let (p, n) = (plugin.to_owned(), name.to_owned());
        let live: LiveCheck = Arc::new(move || {
            let Some(inner) = weak.upgrade() else {
                return Err("the plugin host is gone".to_owned());
            };
            let inner = inner.lock().unwrap_or_else(PoisonError::into_inner);
            if !inner.oracle.slots.iter().any(|s| s.slot_id == slot_id) {
                return Err(format!("◇ {p} was unloaded"));
            }
            if inner.is_disabled(&p) {
                return Err(format!("◇ {p} faulted"));
            }
            if !holds(&inner, &p, &Capability::OracleProvider) {
                return Err("provider not granted".to_owned());
            }
            let _ = &n;
            Ok(())
        });
        let cx = OracleCx {
            settings: self.settings_handle(plugin),
            fetcher,
            live,
            notice,
        };
        match crate::contain::contained(|| provider.backend(&cx)) {
            Ok(Ok(b)) => Ok(b),
            Ok(Err(e)) => Err(format!("provider failed to start · {e}")),
            Err(m) => Err(format!("provider failed to start · {m}")),
        }
    }
}
