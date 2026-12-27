//! What each loaded plugin may do (PC6, `docs/arch/plugin-contributions.md`
//! §6.8, `docs/ux/plugin-views.md` §13.6, §13.9): its requested and granted
//! capabilities, and what it tried without them.
//!
//! The front end tells the registry a directory plugin's manifest and the
//! user's grants **before** the plugin registers
//! ([`PluginRegistry::set_access`]). A plugin nobody described is either a
//! bare script (`script.*`, Rhai: it can hold nothing) or a native plugin
//! (it requests what [`Plugin::capabilities`](super::Plugin::capabilities)
//! says; of those it is granted `secrets` without a dialog, being part of
//! the hexe binary, and nothing else).
//!
//! [`PluginRegistry::gate`] is the one check: `Ok` with the grant, else a
//! refusal with the exact reason (`needs <capability> · not granted`,
//! `needs a plugin.toml`, `not declared in plugin.toml`), recorded and
//! counted for this load, never a fault. A revoke takes effect at the next
//! check ([`PluginRegistry::revoke`]).
//!
//! **Secrets.** Reading a secret setting is gated for every plugin
//! (design D9, user decision 2026-12-12; this corrects PC2's unreleased
//! behaviour). A directory plugin needs the `secrets` grant. A bare
//! script can hold none: `setting_secret` answers `()` and a
//! `secret: true` field of its `settings()` is left out of its section,
//! both recorded as `needs a plugin.toml`. A native plugin that declares
//! `secrets` holds it; one that does not is refused `needs secrets · not
//! granted`.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use super::capability::Capability;
use super::registry::{Inner, PluginRegistry};

/// Most refusal reasons kept per plugin (each with its own count).
const MAX_REFUSALS: usize = 16;

/// What kind of plugin it is, for the grant rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessKind {
    /// A directory plugin with a `plugin.toml`.
    Manifest,
    /// A bare `<stem>.rhai` (`script.*`): can hold no capability.
    Script,
    /// Native Rust compiled into hexe.
    Native,
}

/// One settings field a manifest declares, as far as the subset rule
/// compares it: a plugin's code may register a field only with the key,
/// the kind and the `secret` mark its `plugin.toml` showed the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclaredField {
    /// The field's key.
    pub key: String,
    /// Which kind it is (text, bool, choice, …; not the kind's limits).
    pub kind: std::mem::Discriminant<crate::field::FieldKind>,
    /// It is a secret.
    pub secret: bool,
}

impl DeclaredField {
    /// What `field` declares.
    pub fn of(field: &crate::field::FieldSpec) -> Self {
        Self {
            key: field.key.clone(),
            kind: std::mem::discriminant(&field.kind),
            secret: field.secret,
        }
    }

    /// Every field `section` declares.
    pub fn all(section: &super::settings::SettingsSection) -> Vec<Self> {
        section.fields.iter().map(Self::of).collect()
    }

    /// True when the code's `field` is the one declared.
    pub fn matches(&self, field: &crate::field::FieldSpec) -> bool {
        *self == Self::of(field)
    }
}

/// A plugin's access: what it asked for and what it holds.
#[derive(Debug, Clone, PartialEq)]
pub struct PluginAccess {
    /// Manifest, script or native.
    pub kind: AccessKind,
    /// What it requested (manifest or code), in order.
    pub requested: Vec<Capability>,
    /// What the user granted (a subset of `requested`).
    pub granted: Vec<Capability>,
    /// The settings fields the manifest declares (`None`: no
    /// `[settings]`). Only for [`AccessKind::Manifest`].
    pub declared_settings: Option<Vec<DeclaredField>>,
    /// The Oracle provider names the manifest declares.
    pub declared_oracle: Vec<String>,
}

impl PluginAccess {
    /// A directory plugin's access.
    pub fn manifest(
        requested: Vec<Capability>,
        granted: Vec<Capability>,
        declared_settings: Option<Vec<DeclaredField>>,
        declared_oracle: Vec<String>,
    ) -> Self {
        let granted = granted
            .into_iter()
            .filter(|c| requested.contains(c) && c.available())
            .collect();
        Self {
            kind: AccessKind::Manifest,
            requested,
            granted,
            declared_settings,
            declared_oracle,
        }
    }

    /// The access of a plugin nobody described: a bare script (nothing),
    /// or a native plugin requesting `code` (granted `secrets` when it
    /// asks for it, see [`native_grants`]).
    fn undescribed(script: bool, code: Vec<Capability>) -> Self {
        Self {
            kind: if script {
                AccessKind::Script
            } else {
                AccessKind::Native
            },
            granted: if script {
                Vec::new()
            } else {
                native_grants(&code)
            },
            requested: if script { Vec::new() } else { code },
            declared_settings: None,
            declared_oracle: Vec::new(),
        }
    }
}

/// What a native plugin holds of the capabilities its code declares:
/// `secrets`, without a dialog (it is compiled into the hexe binary, so
/// the user's trust in hexe covers it). Nothing else is granted to a
/// native yet.
fn native_grants(code: &[Capability]) -> Vec<Capability> {
    code.iter()
        .filter(|c| **c == Capability::Secrets)
        .cloned()
        .collect()
}

/// One kind of refused use, counted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessRefusal {
    /// The exact reason (`needs secrets · not granted`).
    pub reason: String,
    /// The capability it needed, when one.
    pub capability: Option<Capability>,
    /// How many times this load.
    pub count: u32,
}

/// The registry's access store.
#[derive(Debug, Default)]
pub(super) struct AccessState {
    plugins: Vec<(String, PluginAccess)>,
    refusals: Vec<(String, Vec<AccessRefusal>)>,
    /// Bumped on every recorded refusal; shared with the registry so it
    /// can be read without the lock ([`PluginRegistry::refusal_epoch`]).
    pub(super) epoch: Arc<AtomicU64>,
}

impl AccessState {
    fn get(&self, id: &str) -> Option<&PluginAccess> {
        self.plugins.iter().find(|(p, _)| p == id).map(|(_, a)| a)
    }

    fn get_mut(&mut self, id: &str) -> Option<&mut PluginAccess> {
        self.plugins
            .iter_mut()
            .find(|(p, _)| p == id)
            .map(|(_, a)| a)
    }

    fn record(&mut self, id: &str, reason: String, capability: Option<Capability>) {
        self.epoch.fetch_add(1, Ordering::Relaxed);
        let list = match self.refusals.iter_mut().position(|(p, _)| p == id) {
            Some(i) => &mut self.refusals[i].1,
            None => {
                self.refusals.push((id.to_owned(), Vec::new()));
                let last = self.refusals.len() - 1;
                &mut self.refusals[last].1
            }
        };
        if let Some(r) = list.iter_mut().find(|r| r.reason == reason) {
            r.count = r.count.saturating_add(1);
        } else if list.len() < MAX_REFUSALS {
            list.push(AccessRefusal {
                reason,
                capability,
                count: 1,
            });
        }
    }

    /// The check of [`PluginRegistry::gate`], under the lock.
    pub(super) fn gate(&mut self, id: &str, cap: &Capability) -> Result<(), String> {
        let verdict = match self.get(id) {
            None => Err("needs a plugin.toml".to_owned()),
            Some(a) => match a.kind {
                AccessKind::Script => Err("needs a plugin.toml".to_owned()),
                AccessKind::Manifest if !a.requested.contains(cap) => {
                    Err("not declared in plugin.toml".to_owned())
                }
                _ if a.granted.contains(cap) => Ok(()),
                _ => Err(format!("needs {cap} · not granted")),
            },
        };
        if let Err(reason) = &verdict {
            self.record(id, reason.clone(), Some(cap.clone()));
        }
        verdict
    }

    /// True when plugin `id` holds `cap` now; records nothing.
    pub(super) fn holds(&self, id: &str, cap: &Capability) -> bool {
        self.get(id).is_some_and(|a| a.granted.contains(cap))
    }

    /// True when plugin `id` is described (loaded or about to be).
    pub(super) fn known(&self, id: &str) -> bool {
        self.get(id).is_some()
    }

    /// The kind of plugin `id`, when it is described.
    pub(super) fn kind(&self, id: &str) -> Option<AccessKind> {
        self.get(id).map(|a| a.kind)
    }
}

impl PluginRegistry {
    /// Describes plugin `id` before it registers: its manifest's requests
    /// and declarations and the user's grants for its current files.
    /// Replaces what was set; the refusals of the last load are cleared
    /// when it registers.
    pub fn set_access(&self, id: &str, access: PluginAccess) {
        let mut inner = self.lock();
        let state = &mut inner.access;
        state.plugins.retain(|(p, _)| p != id);
        state.plugins.push((id.to_owned(), access));
    }

    /// Forgets plugin `id`'s access (it was unloaded).
    pub fn forget_access(&self, id: &str) {
        let mut inner = self.lock();
        inner.access.plugins.retain(|(p, _)| p != id);
        inner.access.refusals.retain(|(p, _)| p != id);
    }

    /// Called as plugin `id` starts to register: this load's refusals start
    /// from none; a plugin nobody described gets its default access; a
    /// capability the code declares that the manifest did not request is
    /// refused (`not declared in plugin.toml`).
    pub(super) fn begin_access(&self, id: &str, script: bool, code: Vec<Capability>) {
        let mut inner = self.lock();
        let state = &mut inner.access;
        state.refusals.retain(|(p, _)| p != id);
        let undeclared: Vec<Capability> = match state.get(id) {
            None => {
                state
                    .plugins
                    .push((id.to_owned(), PluginAccess::undescribed(script, code)));
                Vec::new()
            }
            Some(a) if a.kind == AccessKind::Manifest => code
                .into_iter()
                .filter(|c| !a.requested.contains(c))
                .collect(),
            Some(a) if a.kind == AccessKind::Native => {
                // The code may declare again on a reload.
                if let Some(a) = state.get_mut(id) {
                    a.granted = native_grants(&code);
                    a.requested = code;
                }
                Vec::new()
            }
            Some(_) => code,
        };
        for cap in undeclared {
            let reason = if state.get(id).is_some_and(|a| a.kind == AccessKind::Script) {
                "needs a plugin.toml".to_owned()
            } else {
                "not declared in plugin.toml".to_owned()
            };
            state.record(id, reason, Some(cap));
        }
    }

    /// Checks that plugin `id` holds `cap`: `Ok`, or the refusal's exact
    /// reason, recorded and counted (never a fault).
    pub fn gate(&self, id: &str, cap: &Capability) -> Result<(), String> {
        self.lock().access.gate(id, cap)
    }

    /// A number that changes whenever a refusal is recorded (QA-2732): a
    /// poller compares it to say new counts without being told. Read
    /// without the registry's lock.
    pub fn refusal_epoch(&self) -> u64 {
        self.refusal_epoch.load(Ordering::Relaxed)
    }

    /// Records a refusal of plugin `id` that needs no capability (a
    /// registration beyond what its manifest declares).
    pub fn refuse_undeclared(&self, id: &str) {
        self.lock()
            .access
            .record(id, "not declared in plugin.toml".to_owned(), None);
    }

    /// Withdraws `cap` from plugin `id` at once: its next use is refused.
    /// The plugin is neither unloaded nor faulted. False when it did not
    /// hold it.
    pub fn revoke(&self, id: &str, cap: &Capability) -> bool {
        let mut inner = self.lock();
        let Some(a) = inner.access.get_mut(id) else {
            return false;
        };
        let before = a.granted.len();
        a.granted.retain(|c| c != cap);
        a.granted.len() != before
    }

    /// Grants plugin `id` more of what it requested (the ones it did not
    /// request, or this build cannot grant, are ignored).
    pub fn grant(&self, id: &str, caps: &[Capability]) {
        let mut inner = self.lock();
        if let Some(a) = inner.access.get_mut(id) {
            for c in caps {
                if a.requested.contains(c) && c.available() && !a.granted.contains(c) {
                    a.granted.push(c.clone());
                }
            }
        }
    }

    /// Plugin `id`'s access and this load's refusals.
    pub fn access(&self, id: &str) -> Option<(PluginAccess, Vec<AccessRefusal>)> {
        let inner = self.lock();
        let a = inner.access.get(id)?.clone();
        let r = inner
            .access
            .refusals
            .iter()
            .find(|(p, _)| p == id)
            .map(|(_, r)| r.clone())
            .unwrap_or_default();
        Some((a, r))
    }

    /// True when plugin `id` is a bare script (it can hold no capability).
    pub(super) fn is_bare_script(&self, id: &str) -> bool {
        self.lock().access.kind(id) == Some(AccessKind::Script)
    }

    /// The settings fields plugin `id`'s manifest declares, when it has a
    /// manifest: `Some(None)` when it declares no `[settings]`; `None`
    /// when the subset rule does not apply (no manifest).
    pub(super) fn declared_settings(&self, id: &str) -> Option<Option<Vec<DeclaredField>>> {
        let inner = self.lock();
        inner
            .access
            .get(id)
            .filter(|a| a.kind == AccessKind::Manifest)
            .map(|a| a.declared_settings.clone())
    }
}

/// Checks a secret read of plugin `id` under the registry lock: `true`
/// when it holds `secrets` (recording the refusal otherwise). Every
/// plugin is checked; one nobody described is refused.
pub(super) fn may_read_secret(inner: &mut Inner, id: &str) -> bool {
    inner.access.gate(id, &Capability::Secrets).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gate_names_the_exact_reason() {
        let r = PluginRegistry::new();
        r.set_access(
            "acme.oast",
            PluginAccess::manifest(
                vec![
                    Capability::HistoryRead,
                    Capability::Secrets,
                    Capability::Send,
                ],
                vec![Capability::HistoryRead, Capability::Send, Capability::Exec],
                None,
                Vec::new(),
            ),
        );
        assert_eq!(r.gate("acme.oast", &Capability::HistoryRead), Ok(()));
        assert_eq!(
            r.gate("acme.oast", &Capability::Secrets),
            Err("needs secrets · not granted".to_owned())
        );
        // `send` is not available in this build: never granted.
        assert_eq!(
            r.gate("acme.oast", &Capability::Send),
            Err("needs send · not granted".to_owned())
        );
        assert_eq!(
            r.gate("acme.oast", &Capability::OracleProvider),
            Err("not declared in plugin.toml".to_owned())
        );
        r.begin_access("script.mine", true, Vec::new());
        assert_eq!(
            r.gate("script.mine", &Capability::Secrets),
            Err("needs a plugin.toml".to_owned())
        );
        // Counted per reason.
        let _ = r.gate("acme.oast", &Capability::Secrets);
        let (_, refused) = r.access("acme.oast").unwrap();
        let secrets = refused
            .iter()
            .find(|x| x.reason == "needs secrets · not granted")
            .unwrap();
        assert_eq!(secrets.count, 2);
    }

    /// QA-2732: every recorded refusal moves the lock-free counter a
    /// poller compares; a granted use and a clone of the registry agree.
    #[test]
    fn each_refusal_moves_the_refusal_epoch() {
        let r = PluginRegistry::new();
        let seen = r.clone();
        r.set_access(
            "acme.oast",
            PluginAccess::manifest(
                vec![Capability::HistoryRead, Capability::Secrets],
                vec![Capability::HistoryRead],
                None,
                Vec::new(),
            ),
        );
        assert_eq!(r.refusal_epoch(), 0);
        assert_eq!(r.gate("acme.oast", &Capability::HistoryRead), Ok(()));
        assert_eq!(r.refusal_epoch(), 0, "a granted use is no refusal");
        let _ = r.gate("acme.oast", &Capability::Secrets);
        let _ = r.gate("acme.oast", &Capability::Secrets);
        assert_eq!(seen.refusal_epoch(), 2);
        r.refuse_undeclared("acme.oast");
        assert_eq!(seen.refusal_epoch(), 3);
    }

    #[test]
    fn revoke_takes_effect_at_the_next_use_and_grant_brings_it_back() {
        let r = PluginRegistry::new();
        r.set_access(
            "a.b",
            PluginAccess::manifest(
                vec![Capability::Secrets],
                vec![Capability::Secrets],
                None,
                Vec::new(),
            ),
        );
        assert!(r.gate("a.b", &Capability::Secrets).is_ok());
        assert!(r.revoke("a.b", &Capability::Secrets));
        assert!(!r.revoke("a.b", &Capability::Secrets));
        assert!(r.gate("a.b", &Capability::Secrets).is_err());
        r.grant("a.b", &[Capability::Secrets, Capability::HistoryRead]);
        assert!(r.gate("a.b", &Capability::Secrets).is_ok());
        assert!(r.gate("a.b", &Capability::HistoryRead).is_err());
    }

    #[test]
    fn a_new_load_starts_its_refusals_from_none_and_checks_the_code() {
        let r = PluginRegistry::new();
        r.set_access(
            "a.b",
            PluginAccess::manifest(vec![Capability::Secrets], Vec::new(), None, Vec::new()),
        );
        let _ = r.gate("a.b", &Capability::Secrets);
        r.begin_access("a.b", false, vec![Capability::Secrets, Capability::Exec]);
        let (_, refused) = r.access("a.b").unwrap();
        assert_eq!(refused.len(), 1);
        assert_eq!(refused[0].reason, "not declared in plugin.toml");
        assert_eq!(refused[0].capability, Some(Capability::Exec));
        // A native plugin requests what its code says; only `secrets`
        // is held without a dialog.
        r.begin_access("demo.native", false, vec![Capability::HistoryRead]);
        assert_eq!(
            r.gate("demo.native", &Capability::HistoryRead),
            Err("needs history.read · not granted".to_owned())
        );
        r.forget_access("demo.native");
        assert!(r.access("demo.native").is_none());
    }

    /// QA-2723: the settings subset rule through a real Rhai load. A
    /// directory plugin's code registers only fields its manifest
    /// declares; one more (or any, with no `[settings]`) is refused with
    /// the reason and counted, and the plugin stays enabled.
    #[test]
    fn settings_beyond_the_manifest_are_refused_not_faulted() {
        use crate::plugin::rhai_bridge::load_rhai_with;
        use crate::plugin::tests::unhurried;
        use crate::plugin::{ApiVersion, PluginHost, PluginMeta, PluginState};
        const SRC: &str = r#"
fn settings() {
    #{ title: "T", fields: [
        #{ key: "server", label: "Server", kind: "text" },
        #{ key: "extra", label: "Extra", kind: "text" },
    ] }
}
fn inspect(msg) { [] }
"#;
        let text = |key: &str| DeclaredField {
            key: key.to_owned(),
            kind: std::mem::discriminant(&crate::field::FieldKind::Text {
                max: 1,
                default: String::new(),
                hint: String::new(),
            }),
            secret: false,
        };
        let run = |declared: Option<Vec<DeclaredField>>| {
            let registry = PluginRegistry::new();
            registry.set_access(
                "acme.t",
                PluginAccess::manifest(Vec::new(), Vec::new(), declared, Vec::new()),
            );
            let meta = PluginMeta {
                id: "acme.t".to_owned(),
                name: "T".to_owned(),
                version: "1".to_owned(),
                api_version: ApiVersion::new(1, 6),
                description: String::new(),
            };
            let plugin = load_rhai_with(meta, SRC, unhurried(), None).unwrap();
            let mut host = PluginHost::new(registry.clone());
            host.load(plugin).unwrap();
            assert_eq!(host.state("acme.t"), Some(PluginState::Enabled));
            (registry, host)
        };
        // One field more, the same keys with another kind, the same keys
        // with one marked secret, and no `[settings]` at all.
        let other_kind = DeclaredField {
            kind: std::mem::discriminant(&crate::field::FieldKind::Bool { default: false }),
            ..text("extra")
        };
        let now_secret = DeclaredField {
            secret: true,
            ..text("extra")
        };
        for declared in [
            Some(vec![text("server")]),
            Some(vec![text("server"), other_kind]),
            Some(vec![text("server"), now_secret]),
            None,
        ] {
            let (registry, _host) = run(declared.clone());
            assert!(registry.registered_settings().is_empty(), "{declared:?}");
            assert_eq!(
                registry.settings_refusals()[0].reason,
                "not declared in plugin.toml"
            );
            let (_, refused) = registry.access("acme.t").unwrap();
            assert!(refused
                .iter()
                .any(|r| r.reason == "not declared in plugin.toml" && r.capability.is_none()));
        }
        // Every field declared: registered.
        let (registry, _host) = run(Some(vec![text("server"), text("extra")]));
        assert_eq!(registry.registered_settings().len(), 1);
        assert!(registry.settings_refusals().is_empty());
    }

    /// QA-2724 (design D9): every plugin's secret read is checked. A
    /// bare script and a plugin nobody described hold nothing, a native
    /// holds `secrets` exactly when its code declares it, a directory
    /// plugin when the user granted it.
    #[test]
    fn secrets_are_gated_for_every_plugin() {
        let r = PluginRegistry::new();
        r.begin_access("script.t", true, Vec::new());
        r.begin_access("demo.native", false, Vec::new());
        r.begin_access(
            "demo.keys",
            false,
            vec![Capability::Secrets, Capability::HistoryRead],
        );
        r.set_access(
            "a.b",
            PluginAccess::manifest(vec![Capability::Secrets], Vec::new(), None, Vec::new()),
        );
        r.set_access(
            "a.c",
            PluginAccess::manifest(
                vec![Capability::Secrets],
                vec![Capability::Secrets],
                None,
                Vec::new(),
            ),
        );
        {
            let mut inner = r.lock();
            assert!(!may_read_secret(&mut inner, "script.t"));
            assert!(!may_read_secret(&mut inner, "demo.native"));
            assert!(may_read_secret(&mut inner, "demo.keys"));
            assert!(!may_read_secret(&mut inner, "nobody"));
            assert!(!may_read_secret(&mut inner, "a.b"));
            assert!(may_read_secret(&mut inner, "a.c"));
        }
        let reason = |id: &str| r.access(id).unwrap().1[0].reason.clone();
        assert_eq!(reason("script.t"), "needs a plugin.toml");
        assert_eq!(reason("demo.native"), "needs secrets · not granted");
        assert_eq!(reason("a.b"), "needs secrets · not granted");
        // A native is listed with what it declared; only `secrets` is
        // held without a dialog.
        let (keys, refused) = r.access("demo.keys").unwrap();
        assert_eq!(keys.kind, AccessKind::Native);
        assert_eq!(
            keys.requested,
            [Capability::Secrets, Capability::HistoryRead]
        );
        assert_eq!(keys.granted, [Capability::Secrets]);
        assert!(refused.is_empty());
        assert!(r.gate("demo.keys", &Capability::HistoryRead).is_err());
        // A reload that no longer declares it loses it.
        r.begin_access("demo.keys", false, Vec::new());
        assert!(!may_read_secret(&mut r.lock(), "demo.keys"));
    }
}
