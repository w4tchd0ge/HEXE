//! The Settings registry (PC2, `docs/arch/plugin-contributions.md` §6.2):
//! the sections Settings lists and the rows of each, built-in and plugin.
//!
//! The built-ins register first, from [`SectionId::ALL`] and
//! [`schema::SETTINGS`]: both constants stay (the built-ins' static
//! declaration, and what the `config.default.toml` schema test runs
//! over), and a pin test holds the registry's built-in view equal to
//! them row for row. Plugin sections are added and removed at runtime
//! from the engine's notice ([`SettingsRegistry::set_plugins`]); they
//! come after the built-ins, in load order.
//!
//! A plugin section's table path is built here from the registry entry
//! ([`PluginSection::path`]): `["plugins", <config key>]`, never from
//! plugin text, so a plugin can never name a key outside its own table.

use hexe_core::field::{valid_field_key, FieldSpec};

use super::schema::{self, SectionId, Setting};

/// The top-level `config.toml` table plugin settings live under.
pub const PLUGINS_TABLE: &str = "plugins";

/// Which section of Settings.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SectionKey {
    /// One of hexe's own.
    Builtin(SectionId),
    /// A plugin's, by its config key (the plugin id with `.` as `-`).
    Plugin(String),
}

/// A settings section a loaded plugin registered.
#[derive(Debug, Clone, PartialEq)]
pub struct PluginSection {
    /// The plugin's id (`acme.oast`).
    pub plugin_id: String,
    /// Its config key (`acme-oast`): the table is `[plugins.<key>]`.
    pub key: String,
    /// The plugin's display name (may be empty).
    pub name: String,
    /// The section title as declared (untrusted; cleaned where drawn).
    pub title: String,
    /// Its fields, in declaration order (clamped by the core).
    pub fields: Vec<FieldSpec>,
    /// The keys of the fields an open project may set (D11).
    pub project: Vec<String>,
    /// Which registration this is (a reload gets another number).
    pub generation: u64,
    /// PC6: shown from a manifest before its plugin runs (§13.8).
    pub pending: Option<crate::engine::plugin_settings::SectionPending>,
}

impl PluginSection {
    /// The table holding its values: `["plugins", <key>]`. `None` when
    /// the key is not one a config path may carry (never, for a section
    /// the core registered: its key is `a-z 0-9 _ -` only).
    pub fn path(&self) -> Option<[String; 2]> {
        valid_config_key(&self.key).then(|| [PLUGINS_TABLE.to_owned(), self.key.clone()])
    }

    /// `[plugins.acme-oast]` (hexe's text, never the plugin's).
    pub fn table(&self) -> String {
        format!("[{PLUGINS_TABLE}.{}]", self.key)
    }

    /// The field with key `key`, if it is one a write may name.
    pub fn field(&self, key: &str) -> Option<&FieldSpec> {
        self.fields
            .iter()
            .find(|f| f.key == key && valid_field_key(&f.key))
    }
}

/// True for a plugin config key: 1 to 128 of `a-z 0-9 _ -`, so
/// `[plugins.<key>]` is one bare table name and nothing else.
pub fn valid_config_key(key: &str) -> bool {
    (1..=128).contains(&key.len())
        && key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// The sections and rows of Settings.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingsRegistry {
    builtin: Vec<SectionId>,
    rows: &'static [Setting],
    plugins: Vec<PluginSection>,
}

impl Default for SettingsRegistry {
    fn default() -> Self {
        Self::builtin()
    }
}

impl SettingsRegistry {
    /// The built-in sections and rows, no plugin section.
    pub fn builtin() -> Self {
        Self {
            builtin: SectionId::ALL.to_vec(),
            rows: schema::SETTINGS,
            plugins: Vec::new(),
        }
    }

    /// Every section in list order: the built-ins, then the plugins'.
    pub fn sections(&self) -> impl Iterator<Item = SectionKey> + '_ {
        self.builtin.iter().map(|s| SectionKey::Builtin(*s)).chain(
            self.plugins
                .iter()
                .map(|p| SectionKey::Plugin(p.key.clone())),
        )
    }

    /// The built-in sections, in list order.
    pub fn builtin_sections(&self) -> impl Iterator<Item = SectionId> + '_ {
        self.builtin.iter().copied()
    }

    /// The rows of built-in `section`, in display order.
    pub fn rows(&self, section: SectionId) -> impl Iterator<Item = &'static Setting> {
        self.rows.iter().filter(move |s| s.section == section)
    }

    /// Every built-in row, in table order.
    pub fn all_rows(&self) -> impl Iterator<Item = &'static Setting> {
        self.rows.iter()
    }

    /// The built-in row at `path`/`key`.
    pub fn find(&self, path: &[&str], key: &str) -> Option<&'static Setting> {
        self.rows.iter().find(|s| s.is(path, key))
    }

    /// The built-in row whose dotted key is `dotted` (`mouse.scroll_lines`).
    pub fn find_dotted(&self, dotted: &str) -> Option<&'static Setting> {
        self.rows.iter().find(|s| s.dotted() == dotted)
    }

    /// The plugin sections, in load order.
    pub fn plugins(&self) -> &[PluginSection] {
        &self.plugins
    }

    /// The plugin section with config key `key`.
    pub fn plugin(&self, key: &str) -> Option<&PluginSection> {
        self.plugins.iter().find(|p| p.key == key)
    }

    /// Replaces the plugin sections (the engine's notice). A section
    /// whose key could not be a table name, or that repeats a key, is
    /// dropped: the core refuses both, this is the second lock.
    pub fn set_plugins(&mut self, sections: Vec<PluginSection>) {
        self.plugins.clear();
        for s in sections {
            if valid_config_key(&s.key) && self.plugin(&s.key).is_none() {
                self.plugins.push(s);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::schema::tests::dump_builtins;

    /// PC2 pin: the registry's built-in view equals `SectionId::ALL` and
    /// `SETTINGS` row for row, and the snapshot taken before the registry
    /// existed (`schema::tests::the_builtin_sections_and_rows_are_pinned`).
    #[test]
    fn the_registrys_builtin_view_equals_the_constants_row_for_row() {
        let reg = SettingsRegistry::builtin();
        let from_registry = dump_builtins(reg.builtin_sections(), |s| reg.rows(s).collect());
        let from_constants = dump_builtins(SectionId::ALL.into_iter(), |s| {
            schema::settings_in(s).collect()
        });
        assert_eq!(from_registry, from_constants);
        let pinned =
            include_str!("snapshots/hexe__config__schema__tests__builtin_settings_table.snap");
        let body = pinned.splitn(3, "---\n").nth(2).unwrap_or_default();
        assert_eq!(from_registry.trim_end(), body.trim_end());
        assert_eq!(reg.all_rows().count(), schema::SETTINGS.len());
        for s in schema::SETTINGS {
            assert_eq!(reg.find(s.path, s.key), Some(s));
            assert_eq!(reg.find_dotted(&s.dotted()), Some(s));
        }
    }

    fn section(key: &str) -> PluginSection {
        PluginSection {
            plugin_id: key.replace('-', "."),
            key: key.to_owned(),
            name: String::new(),
            title: "T".to_owned(),
            fields: Vec::new(),
            project: Vec::new(),
            generation: 1,
            pending: None,
        }
    }

    #[test]
    fn plugin_sections_come_after_the_builtins_and_leave_them_alone() {
        let mut reg = SettingsRegistry::builtin();
        let before: Vec<SectionKey> = reg.sections().collect();
        reg.set_plugins(vec![section("acme-oast"), section("host-notes")]);
        let after: Vec<SectionKey> = reg.sections().collect();
        assert_eq!(after[..before.len()], before[..]);
        assert_eq!(
            after[before.len()..],
            [
                SectionKey::Plugin("acme-oast".into()),
                SectionKey::Plugin("host-notes".into())
            ]
        );
        reg.set_plugins(Vec::new());
        assert_eq!(reg, SettingsRegistry::builtin());
    }

    #[test]
    fn a_key_that_is_no_table_name_never_becomes_a_path() {
        let mut reg = SettingsRegistry::builtin();
        reg.set_plugins(vec![
            section("ok-1"),
            section("a.b"),
            section("ui"),
            section("x] y"),
            section(""),
            section("ok-1"),
        ]);
        let keys: Vec<&str> = reg.plugins().iter().map(|p| p.key.as_str()).collect();
        // `ui` is a fine key: its table is `[plugins.ui]`, never `[ui]`.
        assert_eq!(keys, ["ok-1", "ui"]);
        for p in reg.plugins() {
            let path = p.path().unwrap();
            assert_eq!(path[0], PLUGINS_TABLE);
            assert_eq!(path[1], p.key);
        }
        let mut odd = section("ok");
        odd.fields.push(FieldSpec {
            key: "a.b".to_owned(),
            label: String::new(),
            help: String::new(),
            secret: false,
            required: false,
            kind: hexe_core::field::FieldKind::Bool { default: false },
        });
        // A field key with a dot can never be written.
        assert!(odd.field("a.b").is_none());
    }
}
