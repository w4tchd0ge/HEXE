//! "Don't ask again for this action in this project": the actions whose
//! first-run confirmation the user switched off, kept in the project
//! manifest's `[settings]` (V0):
//!
//! ```toml
//! [settings.actions.trusted]
//! "http.ffuf.common" = "3f1c…"   # PreparedAction::trust_key
//! ```
//!
//! An entry only counts for the exact command shape it was given for (its
//! [`trust_key`](super::PreparedAction::trust_key): the definition's
//! [`fingerprint`](super::ActionDef::fingerprint) plus the resolved
//! program and wordlist path): editing the action's tool, class, output or
//! arguments, or pointing its binary or wordlist elsewhere, asks again.
//! Intrusive actions are never recorded, and a recorded entry never skips
//! a scope override or the scope gate.

use std::collections::BTreeMap;

use super::def::ActionClass;

/// Key under the manifest's `[settings]`.
pub const SETTINGS_KEY: &str = "actions";
/// Key of the table inside it.
const TRUSTED_KEY: &str = "trusted";
/// Most entries kept (a hostile manifest cannot make this unbounded).
pub const MAX_TRUSTED: usize = 1024;

/// Actions confirmed with "don't ask again", by id, with the fingerprint
/// they were confirmed for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrustedActions {
    map: BTreeMap<String, String>,
}

impl TrustedActions {
    /// None trusted.
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads them from a manifest's `[settings]`; malformed entries are
    /// ignored (the action simply asks again).
    pub fn from_settings(settings: &toml::Table) -> Self {
        let map = settings
            .get(SETTINGS_KEY)
            .and_then(toml::Value::as_table)
            .and_then(|t| t.get(TRUSTED_KEY))
            .and_then(toml::Value::as_table)
            .map(|t| {
                t.iter()
                    .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_owned())))
                    .take(MAX_TRUSTED)
                    .collect()
            })
            .unwrap_or_default();
        Self { map }
    }

    /// Writes them into a manifest's `[settings]`, keeping its other keys.
    pub fn write_to(&self, settings: &mut toml::Table) {
        let section = settings
            .entry(SETTINGS_KEY)
            .or_insert_with(|| toml::Value::Table(toml::Table::new()));
        if !section.is_table() {
            *section = toml::Value::Table(toml::Table::new());
        }
        if let toml::Value::Table(t) = section {
            let trusted: toml::Table = self
                .map
                .iter()
                .map(|(k, v)| (k.clone(), toml::Value::String(v.clone())))
                .collect();
            t.insert(TRUSTED_KEY.to_owned(), toml::Value::Table(trusted));
        }
    }

    /// Whether `id` was trusted for exactly `fingerprint`.
    pub fn is_trusted(&self, id: &str, fingerprint: &str) -> bool {
        self.map.get(id).is_some_and(|f| f == fingerprint)
    }

    /// Trusts `id` at `fingerprint`; false (nothing recorded) for intrusive
    /// actions or when full.
    pub fn trust(&mut self, id: &str, fingerprint: &str, class: ActionClass) -> bool {
        if class == ActionClass::Intrusive {
            return false;
        }
        if self.map.len() >= MAX_TRUSTED && !self.map.contains_key(id) {
            return false;
        }
        self.map.insert(id.to_owned(), fingerprint.to_owned());
        true
    }

    /// Forgets `id`.
    pub fn forget(&mut self, id: &str) {
        self.map.remove(id);
    }

    /// Number of entries.
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// True when none.
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_settings_and_keeps_other_keys() {
        let mut t = TrustedActions::new();
        assert!(t.trust("a.b", "f1", ActionClass::Active));
        assert!(!t.trust("x", "f2", ActionClass::Intrusive));
        let mut settings: toml::Table =
            toml::from_str("other = 1\n[actions]\nkeep = true\n").unwrap_or_default();
        t.write_to(&mut settings);
        let back = TrustedActions::from_settings(&settings);
        assert!(back.is_trusted("a.b", "f1"));
        assert!(!back.is_trusted("a.b", "f-other"));
        assert!(!back.is_trusted("x", "f2"));
        assert_eq!(
            settings.get("other").and_then(toml::Value::as_integer),
            Some(1)
        );
        let actions = settings.get("actions").and_then(toml::Value::as_table);
        assert!(actions.is_some_and(|a| a.contains_key("keep")));
    }

    #[test]
    fn malformed_settings_are_ignored() {
        for text in [
            "actions = 3",
            "[actions]\ntrusted = []",
            "[actions.trusted]\nx = 1",
        ] {
            let s: toml::Table = toml::from_str(text).unwrap_or_default();
            assert!(TrustedActions::from_settings(&s).is_empty(), "{text}");
        }
        let mut s: toml::Table = toml::from_str("actions = 3").unwrap_or_default();
        let mut t = TrustedActions::new();
        t.trust("a", "f", ActionClass::Passive);
        t.write_to(&mut s);
        assert!(TrustedActions::from_settings(&s).is_trusted("a", "f"));
    }
}
