//! Edited commands remembered per project (L5 "Edit command…"): the
//! argument template a user settled on for an action, kept in the project
//! manifest's `[settings]` next to the trusted actions:
//!
//! ```toml
//! [settings.actions.edited."http.ffuf.common"]
//! base = "3f1c…"                 # the definition's fingerprint
//! args = ["-u", "{origin}/FUZZ", "-w", "{wordlist}", "-ac", "-fc", "404", …]
//! ```
//!
//! An entry only applies while the definition still has the fingerprint it
//! was made for: editing the action (or a hexe upgrade changing a
//! built-in) drops it. It is a template, so it applies to every service
//! the action runs on, and every run built from it passes
//! [`super::ActionDef::with_args`] and every check of
//! [`super::prepare_with()`] again. A malformed entry is ignored.

use std::collections::BTreeMap;

use super::def::MAX_ARGS;
use super::template::MAX_ELEMENT;

/// Key of the table under the manifest's `[settings.actions]`.
const EDITED_KEY: &str = "edited";
/// Most entries kept (a hostile manifest cannot make this unbounded).
pub const MAX_EDITED: usize = 256;

/// One remembered edit.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Edit {
    base: String,
    args: Vec<String>,
}

/// Edited argument templates by action id.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EditedArgs {
    map: BTreeMap<String, Edit>,
}

/// Whether `args` can be stored and read back as given.
fn storable(args: &[String]) -> bool {
    !args.is_empty()
        && args.len() <= MAX_ARGS
        && args
            .iter()
            .all(|a| a.len() <= MAX_ELEMENT && !a.chars().any(char::is_control))
}

impl EditedArgs {
    /// None remembered.
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads them from a manifest's `[settings]`; malformed entries are
    /// skipped.
    pub fn from_settings(settings: &toml::Table) -> Self {
        let map = settings
            .get(super::trust::SETTINGS_KEY)
            .and_then(toml::Value::as_table)
            .and_then(|t| t.get(EDITED_KEY))
            .and_then(toml::Value::as_table)
            .map(|t| {
                t.iter()
                    .filter_map(|(id, v)| {
                        let v = v.as_table()?;
                        let base = v.get("base")?.as_str()?.to_owned();
                        let args: Vec<String> = v
                            .get("args")?
                            .as_array()?
                            .iter()
                            .map(|a| a.as_str().map(str::to_owned))
                            .collect::<Option<_>>()?;
                        storable(&args).then(|| (id.clone(), Edit { base, args }))
                    })
                    .take(MAX_EDITED)
                    .collect()
            })
            .unwrap_or_default();
        Self { map }
    }

    /// Writes them into a manifest's `[settings]`, keeping its other keys.
    pub fn write_to(&self, settings: &mut toml::Table) {
        let section = settings
            .entry(super::trust::SETTINGS_KEY)
            .or_insert_with(|| toml::Value::Table(toml::Table::new()));
        if !section.is_table() {
            *section = toml::Value::Table(toml::Table::new());
        }
        if let toml::Value::Table(t) = section {
            let edited: toml::Table = self
                .map
                .iter()
                .map(|(id, e)| {
                    let mut entry = toml::Table::new();
                    entry.insert("base".into(), toml::Value::String(e.base.clone()));
                    entry.insert(
                        "args".into(),
                        toml::Value::Array(
                            e.args.iter().cloned().map(toml::Value::String).collect(),
                        ),
                    );
                    (id.clone(), toml::Value::Table(entry))
                })
                .collect();
            if edited.is_empty() {
                t.remove(EDITED_KEY);
            } else {
                t.insert(EDITED_KEY.to_owned(), toml::Value::Table(edited));
            }
        }
    }

    /// The edit of action `id`, if one was made for definition
    /// fingerprint `base`.
    pub fn get(&self, id: &str, base: &str) -> Option<&[String]> {
        self.map
            .get(id)
            .filter(|e| e.base == base)
            .map(|e| e.args.as_slice())
    }

    /// Remembers `args` for action `id` at fingerprint `base`; false
    /// (nothing recorded) when full or not storable.
    pub fn set(&mut self, id: &str, base: &str, args: Vec<String>) -> bool {
        if !storable(&args) || (self.map.len() >= MAX_EDITED && !self.map.contains_key(id)) {
            return false;
        }
        self.map.insert(
            id.to_owned(),
            Edit {
                base: base.to_owned(),
                args,
            },
        );
        true
    }

    /// Forgets the edit of `id`.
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
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn edits_round_trip_through_the_manifest_and_keep_other_keys() {
        let mut e = EditedArgs::new();
        assert!(e.set(
            "http.ffuf.common",
            "fp1",
            vec!["-u".into(), "{origin}/FUZZ".into()]
        ));
        assert!(!e.set("x", "fp", Vec::new()), "empty is not stored");
        assert!(!e.set("x", "fp", vec!["a\nb".into()]), "control characters");
        let mut settings: toml::Table =
            toml::from_str("[actions.trusted]\n\"a.b\" = \"k\"\n[other]\nx = 1\n").unwrap();
        e.write_to(&mut settings);
        let text = toml::to_string(&settings).unwrap();
        let back = EditedArgs::from_settings(&toml::from_str(&text).unwrap());
        assert_eq!(back, e);
        assert!(text.contains("[actions.trusted]"), "{text}");
        assert!(text.contains("[other]"), "{text}");
        assert_eq!(
            back.get("http.ffuf.common", "fp1"),
            Some(["-u".to_owned(), "{origin}/FUZZ".to_owned()].as_slice())
        );
        // Another definition: the edit no longer applies.
        assert_eq!(back.get("http.ffuf.common", "fp2"), None);
        let mut back = back;
        back.forget("http.ffuf.common");
        back.write_to(&mut settings);
        assert!(!toml::to_string(&settings).unwrap().contains("edited"));
    }

    #[test]
    fn malformed_entries_are_ignored() {
        let settings: toml::Table = toml::from_str(
            r#"
[actions.edited.a]
base = "f"
args = ["ok", 3]
[actions.edited.b]
args = ["no base"]
[actions.edited.c]
base = "f"
args = ["bad\u0007"]
[actions.edited.d]
base = "f"
args = ["fine"]
"#,
        )
        .unwrap();
        let e = EditedArgs::from_settings(&settings);
        assert_eq!(e.len(), 1);
        assert_eq!(e.get("d", "f"), Some(["fine".to_owned()].as_slice()));
    }
}
