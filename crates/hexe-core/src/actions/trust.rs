//! "Don't ask again for this action in this project": the actions whose
//! first-run confirmation the user switched off **on this machine**.
//!
//! The set is kept outside the project folder, in the machine-local
//! [`TrustStore`](super::trust_store::TrustStore), per project id and
//! canonical path (playtest PT-L3.0). It used to live in the project
//! manifest:
//!
//! ```toml
//! [settings.actions.trusted]
//! "http.ffuf.common" = "3f1c…"   # PreparedAction::trust_key
//! ```
//!
//! where a project received from someone else could carry entries that
//! skip the confirmation. That table is no longer read: [`legacy_entries`]
//! only counts it (to say once that confirmations are asked again) and
//! [`strip_legacy`] removes it when the manifest is next saved. Its
//! entries are never taken over.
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

/// Key under the manifest's `[settings]` (the edited commands live there).
pub const SETTINGS_KEY: &str = "actions";
/// Key of the old table inside it.
const TRUSTED_KEY: &str = "trusted";
/// Most entries kept per project (a hostile file cannot make this
/// unbounded).
pub const MAX_TRUSTED: usize = 1024;

/// How many "don't ask again" entries a manifest's `[settings]` still
/// carries from before PT-L3.0 (at most [`MAX_TRUSTED`] are counted). They
/// are not honoured.
pub fn legacy_entries(settings: &toml::Table) -> usize {
    settings
        .get(SETTINGS_KEY)
        .and_then(toml::Value::as_table)
        .and_then(|t| t.get(TRUSTED_KEY))
        .map_or(0, |v| match v {
            toml::Value::Table(t) => t.len().min(MAX_TRUSTED),
            // Another shape is still the old key: said and removed.
            _ => 1,
        })
}

/// Takes the old `[settings.actions.trusted]` out of a manifest's
/// `[settings]` (and `[settings.actions]` with it when nothing else is in
/// it); true when there was one.
pub fn strip_legacy(settings: &mut toml::Table) -> bool {
    let Some(toml::Value::Table(actions)) = settings.get_mut(SETTINGS_KEY) else {
        return false;
    };
    let had = actions.remove(TRUSTED_KEY).is_some();
    if had && actions.is_empty() {
        settings.remove(SETTINGS_KEY);
    }
    had
}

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

    /// The set holding `entries` (action id, trust key), at most
    /// [`MAX_TRUSTED`] of them. For the machine-local store: what a
    /// project file says is never passed here.
    pub fn from_entries(entries: impl IntoIterator<Item = (String, String)>) -> Self {
        Self {
            map: entries.into_iter().take(MAX_TRUSTED).collect(),
        }
    }

    /// Every entry: (action id, trust key).
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.map.iter().map(|(k, v)| (k.as_str(), v.as_str()))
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
    fn the_set_is_bounded_and_never_holds_an_intrusive_action() {
        let mut t = TrustedActions::new();
        assert!(t.trust("a.b", "f1", ActionClass::Active));
        assert!(!t.trust("x", "f2", ActionClass::Intrusive));
        assert!(t.is_trusted("a.b", "f1"));
        assert!(!t.is_trusted("a.b", "f-other"));
        assert!(!t.is_trusted("x", "f2"));
        let many = (0..MAX_TRUSTED + 10).map(|i| (format!("id{i}"), "k".to_owned()));
        let mut full = TrustedActions::from_entries(many);
        assert_eq!(full.len(), MAX_TRUSTED);
        assert!(!full.trust("one.more", "k", ActionClass::Passive));
        assert!(full.trust("id0", "k2", ActionClass::Passive), "a known id");
        assert_eq!(full.iter().count(), MAX_TRUSTED);
        full.forget("id0");
        assert!(full.trust("one.more", "k", ActionClass::Passive));
    }

    /// PT-L3.0: the manifest's old table is counted and removed, never
    /// read as trust; the edited commands beside it stay.
    #[test]
    fn the_old_manifest_table_is_counted_and_stripped() {
        let mut s: toml::Table = toml::from_str(
            "other = 1\n[actions.trusted]\n\"a.b\" = \"f1\"\nc = \"f2\"\n\
             [actions.edited.x]\nbase = \"b\"\nargs = []\n",
        )
        .unwrap_or_default();
        assert_eq!(legacy_entries(&s), 2);
        assert!(strip_legacy(&mut s));
        assert_eq!(legacy_entries(&s), 0);
        assert!(!strip_legacy(&mut s));
        let actions = s.get("actions").and_then(toml::Value::as_table);
        assert!(actions.is_some_and(|a| a.contains_key("edited") && !a.contains_key("trusted")));
        assert_eq!(s.get("other").and_then(toml::Value::as_integer), Some(1));

        // Alone in its table: the table goes too. Odd shapes are the old
        // key all the same; other shapes of `actions` are left alone.
        for (text, n) in [
            ("[actions.trusted]\nx = \"k\"", 1),
            ("[actions.trusted]", 0),
            ("[actions]\ntrusted = []", 1),
            ("[actions.trusted]\nx = 1", 1),
        ] {
            let mut s: toml::Table = toml::from_str(text).unwrap_or_default();
            assert_eq!(legacy_entries(&s), n, "{text}");
            assert!(strip_legacy(&mut s), "{text}");
            assert!(s.is_empty(), "{text}");
        }
        let mut s: toml::Table = toml::from_str("actions = 3").unwrap_or_default();
        assert_eq!(legacy_entries(&s), 0);
        assert!(!strip_legacy(&mut s));
        assert_eq!(s.len(), 1);
    }
}
