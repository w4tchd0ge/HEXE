//! Keys of plugin commands (PC3, `docs/ux/plugin-views.md` §12.6).
//!
//! A plugin command is bound by the **user only**, in a table
//! `[plugincmd-<key>]` of `keymap.toml` (`<key>` is the plugin's bare
//! config key: its id with every `.` written `-`, the fold of
//! `[plugin-<plugin>-<view>]` and `[plugins.<key>]`), with entries
//! `<command id> = "<chord>"` or a list of chords (`[]` unbinds). A key a
//! plugin suggests is shown, never copied into the table or the live
//! keymap: a global chord would shadow every pane.
//!
//! The bindings are `[global]` ones: they follow the focus chain like any
//! user binding in `[global]`, so a pane context that binds the same chord
//! wins inside that pane. Who gets a chord is decided **on the chord
//! alone**, when the keymap is built, whether or not the plugin is loaded:
//!
//! 1. a chord `[global]` binds (built in or the user's) wins; the command's
//!    entry loses ([`CmdLostWhy::UsedBy`]) and the loader says so as a
//!    conflict;
//! 2. two entries on one chord: the one in the table that sorts first
//!    (then the command id) wins, the other loses
//!    ([`CmdLostWhy::UsedByCommand`]).
//!
//! A winning entry is live only while its plugin has registered the
//! command ([`Keymap::set_plugin_commands`]); a table of a plugin that is
//! not loaded is kept as written, is no error, and its chords stay free.

use std::collections::BTreeMap;

use super::{Context, KeyChord, Keymap};
use crate::action::Action;

/// The prefix of a plugin command table's name.
pub const TABLE_PREFIX: &str = "plugincmd-";
/// Longest table name: the prefix and a 64-byte plugin key.
const MAX_TABLE_NAME: usize = TABLE_PREFIX.len() + 64;

/// The user's `[plugincmd-…]` tables, as written: table → id → chords.
pub(super) type CmdTables = BTreeMap<String, BTreeMap<String, Vec<KeyChord>>>;

/// True for the name of a plugin command table: `plugincmd-` followed by
/// lower-case letters, digits, `_` and `-` (a bare TOML key).
pub fn is_table_name(name: &str) -> bool {
    name.len() <= MAX_TABLE_NAME
        && name.strip_prefix(TABLE_PREFIX).is_some_and(|rest| {
            !rest.is_empty()
                && rest.bytes().all(|b| {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-')
                })
        })
}

/// The table name of plugin `plugin`'s commands, `None` for an id that is
/// not a plugin id.
pub fn table_name(plugin: &str) -> Option<String> {
    hexe_core::plugin::plugin_key(plugin).map(|key| format!("{TABLE_PREFIX}{key}"))
}

/// Why an entry of a command table is not bound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CmdLostWhy {
    /// `[global]` binds the chord to the action titled `title` (id `id`).
    UsedBy {
        /// The winner's id.
        id: &'static str,
        /// The winner's palette title.
        title: &'static str,
    },
    /// An entry of a table that sorts first has the chord.
    UsedByCommand {
        /// That entry's table.
        table: String,
        /// That entry's command id.
        id: String,
    },
}

/// One entry of the user's command tables, decided on its chords.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CmdBinding {
    /// The table it is in.
    pub table: String,
    /// The command id it names (as written).
    pub id: String,
    /// The chords it won.
    pub chords: Vec<KeyChord>,
    /// The chords it lost, with why.
    pub lost: Vec<(KeyChord, CmdLostWhy)>,
}

/// The command tables, decided: every entry with what it won and lost.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct CmdKeys {
    /// Entries in table order, then id order.
    pub(super) entries: Vec<CmdBinding>,
    /// The commands registered now: `(plugin id, command id)`.
    pub(super) live: Vec<(String, String)>,
}

impl Keymap {
    /// Tells the keymap which plugin commands are registered now
    /// (`(plugin id, command id)`; a faulted or loading plugin's are left
    /// out by the caller). Their won chords go live in `[global]`; the
    /// rest stay free. True when that changed.
    pub fn set_plugin_commands(&mut self, live: Vec<(String, String)>) -> bool {
        if self.plugin_cmds.live == live {
            return false;
        }
        self.plugin_cmds.live = live;
        self.rebuild_plugin_commands();
        true
    }

    /// Every entry of the user's command tables, decided on its chords,
    /// in table then id order (loaded plugin or not).
    pub fn plugin_command_entries(&self) -> &[CmdBinding] {
        &self.plugin_cmds.entries
    }

    /// The entry for command `id` of `plugin`, if the user wrote one.
    /// `None` too for a plugin whose table another registered plugin owns
    /// ([`Self::table_owner`]).
    pub fn plugin_command_entry(&self, plugin: &str, id: &str) -> Option<&CmdBinding> {
        let table = table_name(plugin)?;
        if self
            .table_owner(&table)
            .is_some_and(|owner| owner != plugin)
        {
            return None;
        }
        self.plugin_cmds
            .entries
            .iter()
            .find(|e| e.table == table && e.id == id)
    }

    /// The plugin that owns command table `table`: of the registered
    /// plugins whose id folds to it (`a.b` and `a-b` both fold to
    /// `plugincmd-a-b`), the one that registered first, as a settings
    /// section's config key is (design §14 item 9: two ids folding to one
    /// key never share it). The other's commands get no key from it.
    fn table_owner(&self, table: &str) -> Option<&str> {
        self.plugin_cmds
            .live
            .iter()
            .map(|(p, _)| p.as_str())
            .find(|p| table_name(p).as_deref() == Some(table))
    }

    /// The live chords of command `id` of `plugin` (empty while it is not
    /// registered).
    pub fn plugin_command_chords(&self, plugin: &str, id: &str) -> &[KeyChord] {
        let live = self
            .plugin_cmds
            .live
            .iter()
            .any(|(p, c)| p == plugin && c == id);
        match self.plugin_command_entry(plugin, id) {
            Some(e) if live => &e.chords,
            _ => &[],
        }
    }

    /// The loader's warnings about command entries that lost a chord (a
    /// `[global]` conflict, decided on the chord alone): one per lost
    /// chord, in the words of every other conflict.
    pub fn plugin_command_conflicts(&self) -> Vec<String> {
        let mut out = Vec::new();
        for e in &self.plugin_cmds.entries {
            for (chord, why) in &e.lost {
                let winner = match why {
                    CmdLostWhy::UsedBy { id, .. } => (*id).to_owned(),
                    CmdLostWhy::UsedByCommand { .. } => "plugin.command".to_owned(),
                };
                out.push(format!(
                    "[global] `{chord}` is bound to both `{winner}` and `plugin.command`; \
                     `plugin.command` never fires; ignoring your binding for `{}` in [{}] and \
                     keeping the default",
                    crate::cli::safe_text(&e.id),
                    crate::cli::safe_text(&e.table),
                ));
            }
        }
        out
    }

    /// Decides the command tables against `[global]` and puts the live
    /// commands' chords into its index (after the built-in tables were
    /// indexed).
    pub(super) fn rebuild_plugin_commands(&mut self) {
        // A second id folding to an owned table binds nothing from it.
        let owned: Vec<(String, String)> = self
            .plugin_cmds
            .live
            .iter()
            .filter(|(plugin, _)| {
                table_name(plugin).is_some_and(|t| self.table_owner(&t) == Some(plugin.as_str()))
            })
            .cloned()
            .collect();
        let global = self.index.entry(Context::Global).or_default();
        // What a previous build put in: gone, then decided again.
        global.retain(|_, a| !matches!(a, Action::PluginCommand { .. }));
        let mut owner: BTreeMap<KeyChord, (String, String)> = BTreeMap::new();
        let mut entries = Vec::new();
        for (table, ids) in &self.plugin_user_cmds {
            for (id, chords) in ids {
                let mut won = Vec::new();
                let mut lost = Vec::new();
                for chord in chords {
                    if let Some(a) = global.get(chord) {
                        lost.push((
                            *chord,
                            CmdLostWhy::UsedBy {
                                id: a.id(),
                                title: a.title(),
                            },
                        ));
                    } else if let Some((t, i)) = owner.get(chord) {
                        lost.push((
                            *chord,
                            CmdLostWhy::UsedByCommand {
                                table: t.clone(),
                                id: i.clone(),
                            },
                        ));
                    } else {
                        owner.insert(*chord, (table.clone(), id.clone()));
                        won.push(*chord);
                    }
                }
                entries.push(CmdBinding {
                    table: table.clone(),
                    id: id.clone(),
                    chords: won,
                    lost,
                });
            }
        }
        for (plugin, id) in &owned {
            let Some(table) = table_name(plugin) else {
                continue;
            };
            let Some(entry) = entries.iter().find(|e| e.table == table && e.id == *id) else {
                continue;
            };
            for chord in &entry.chords {
                global.insert(
                    *chord,
                    Action::PluginCommand {
                        plugin: plugin.clone(),
                        command: id.clone(),
                    },
                );
            }
        }
        self.plugin_cmds.entries = entries;
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::keymap::KeymapFile;

    fn chord(s: &str) -> KeyChord {
        s.parse().unwrap()
    }

    fn keymap(user: &str) -> Keymap {
        let mut km = Keymap::defaults().unwrap();
        km.merge(&KeymapFile::parse(user).unwrap()).unwrap();
        km
    }

    fn run(plugin: &str, id: &str) -> Action {
        Action::PluginCommand {
            plugin: plugin.to_owned(),
            command: id.to_owned(),
        }
    }

    #[test]
    fn table_names_are_bare_keys_under_the_prefix() {
        for ok in ["plugincmd-acme-oast", "plugincmd-a", "plugincmd-a_1-b"] {
            assert!(is_table_name(ok), "{ok}");
        }
        for bad in [
            "plugincmd-",
            "plugincmd",
            "plugin-acme-oast",
            "plugincmd-A",
            "plugincmd-a.b",
            "plugincmd-a b",
            &format!("plugincmd-{}", "a".repeat(65)),
        ] {
            assert!(!is_table_name(bad), "{bad}");
        }
        assert_eq!(
            table_name("acme.oast").as_deref(),
            Some("plugincmd-acme-oast")
        );
        assert_eq!(table_name("Bad Id"), None);
        // A command table is not a plugin view's table.
        assert!(!crate::keymap::plugin::is_table_name("plugincmd-acme-oast"));
    }

    #[test]
    fn nothing_is_bound_until_the_user_binds_and_the_plugin_registers() {
        let mut km = Keymap::defaults().unwrap();
        // A registered command with no entry: no key anywhere.
        assert!(km.set_plugin_commands(vec![("acme.oast".into(), "scan".into())]));
        assert!(!km.set_plugin_commands(vec![("acme.oast".into(), "scan".into())]));
        assert!(km.plugin_command_chords("acme.oast", "scan").is_empty());
        assert_eq!(km.lookup(&[], &chord("f5")), None);
        // The user's entry, the plugin not registered: kept, inert.
        let mut km = keymap("[plugincmd-acme-oast]\nscan = \"f5\"\n");
        assert_eq!(km.lookup(&[], &chord("f5")), None);
        assert!(km.plugin_command_chords("acme.oast", "scan").is_empty());
        assert_eq!(
            km.plugin_command_entry("acme.oast", "scan").unwrap().chords,
            [chord("f5")]
        );
        // Registered: live in `[global]`, found through every chain.
        km.set_plugin_commands(vec![("acme.oast".into(), "scan".into())]);
        assert_eq!(
            km.lookup(&[Context::List], &chord("f5")),
            Some(&run("acme.oast", "scan"))
        );
        assert_eq!(km.plugin_command_chords("acme.oast", "scan"), [chord("f5")]);
        assert_eq!(
            km.bindings_for(&run("acme.oast", "scan"), &[Context::List]),
            [chord("f5")]
        );
        // Gone again with the plugin; the entry stays.
        km.set_plugin_commands(Vec::new());
        assert_eq!(km.lookup(&[], &chord("f5")), None);
        assert!(km.plugin_command_entry("acme.oast", "scan").is_some());
        assert!(km.plugin_command_conflicts().is_empty());
    }

    #[test]
    fn a_global_chord_wins_and_the_loser_is_reported() {
        let mut km = keymap(
            "[plugincmd-acme-oast]\nscan = \"ctrl+q\"\nclean = [\"f11\", \"f7\"]\n\
             [plugincmd-zeta]\nother = \"f11\"\n",
        );
        km.set_plugin_commands(vec![
            ("acme.oast".into(), "scan".into()),
            ("acme.oast".into(), "clean".into()),
            ("zeta".into(), "other".into()),
        ]);
        assert_eq!(km.lookup(&[], &chord("ctrl+q")), Some(&Action::Quit));
        let scan = km.plugin_command_entry("acme.oast", "scan").unwrap();
        assert!(scan.chords.is_empty());
        assert_eq!(
            scan.lost,
            [(
                chord("ctrl+q"),
                CmdLostWhy::UsedBy {
                    id: Action::Quit.id(),
                    title: Action::Quit.title()
                }
            )]
        );
        // The table that sorts first keeps `f11`.
        assert_eq!(
            km.lookup(&[], &chord("f11")),
            Some(&run("acme.oast", "clean"))
        );
        let other = km.plugin_command_entry("zeta", "other").unwrap();
        assert_eq!(
            other.lost,
            [(
                chord("f11"),
                CmdLostWhy::UsedByCommand {
                    table: "plugincmd-acme-oast".into(),
                    id: "clean".into()
                }
            )]
        );
        let warnings = km.plugin_command_conflicts();
        assert_eq!(warnings.len(), 2);
        assert_eq!(
            warnings[0],
            "[global] `ctrl+q` is bound to both `app.quit` and `plugin.command`; \
             `plugin.command` never fires; ignoring your binding for `scan` in \
             [plugincmd-acme-oast] and keeping the default"
        );
        // Decided on the chord alone: the same warnings with nothing live.
        km.set_plugin_commands(Vec::new());
        assert_eq!(km.plugin_command_conflicts().len(), 2);
    }

    #[test]
    fn a_pane_binding_shadows_the_command_inside_that_pane_only() {
        let mut km = keymap("[plugincmd-acme-oast]\nscan = \"j\"\n");
        km.set_plugin_commands(vec![("acme.oast".into(), "scan".into())]);
        assert_eq!(
            km.lookup(&[Context::List], &chord("j")),
            Some(&Action::ScrollDown)
        );
        assert_eq!(km.lookup(&[], &chord("j")), Some(&run("acme.oast", "scan")));
    }

    #[test]
    fn a_reload_of_the_file_keeps_the_live_set() {
        let mut km = keymap("[plugincmd-acme-oast]\nscan = \"f5\"\n");
        km.set_plugin_commands(vec![("acme.oast".into(), "scan".into())]);
        km.merge(&KeymapFile::parse("[plugincmd-acme-oast]\nscan = \"f12\"\n").unwrap())
            .unwrap();
        assert_eq!(km.lookup(&[], &chord("f5")), None);
        assert_eq!(
            km.lookup(&[], &chord("f12")),
            Some(&run("acme.oast", "scan"))
        );
        // An empty list unbinds.
        km.merge(&KeymapFile::parse("[plugincmd-acme-oast]\nscan = []\n").unwrap())
            .unwrap();
        assert_eq!(km.lookup(&[], &chord("f12")), None);
        // A bad chord is an error like in any table.
        let bad = KeymapFile::parse("[plugincmd-acme-oast]\nscan = \"not a key\"\n").unwrap();
        assert!(km.merge(&bad).is_err());
    }

    /// PC3 review: `acme.oast` and `acme-oast` both fold to
    /// `[plugincmd-acme-oast]`; the table is the first registrant's, so a
    /// second plugin declaring the same command id cannot take the user's
    /// key for it.
    #[test]
    fn two_ids_folding_to_one_table_never_share_its_keys() {
        let mut km = keymap("[plugincmd-acme-oast]\nscan = \"f5\"\n");
        km.set_plugin_commands(vec![
            ("acme.oast".into(), "scan".into()),
            ("acme-oast".into(), "scan".into()),
        ]);
        assert_eq!(
            km.lookup(&[], &chord("f5")),
            Some(&run("acme.oast", "scan"))
        );
        assert_eq!(km.plugin_command_chords("acme.oast", "scan"), [chord("f5")]);
        assert!(km.plugin_command_chords("acme-oast", "scan").is_empty());
        assert!(km.plugin_command_entry("acme-oast", "scan").is_none());
        // Registered the other way round: the other one owns it.
        km.set_plugin_commands(vec![
            ("acme-oast".into(), "scan".into()),
            ("acme.oast".into(), "scan".into()),
        ]);
        assert_eq!(
            km.lookup(&[], &chord("f5")),
            Some(&run("acme-oast", "scan"))
        );
        assert!(km.plugin_command_chords("acme.oast", "scan").is_empty());
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(128))]

        #[test]
        fn hostile_tables_never_panic(
            table in "\\PC{0,80}",
            id in "\\PC{0,40}",
            key in "\\PC{0,20}",
        ) {
            let text = format!(
                "[\"plugincmd-{}\"]\n\"{}\" = \"{}\"\n",
                table.escape_default(),
                id.escape_default(),
                key.escape_default()
            );
            if let Ok(file) = KeymapFile::parse(&text) {
                let mut km = Keymap::defaults().unwrap();
                let _ = km.merge(&file);
                let _ = km.set_plugin_commands(vec![(table.clone(), id.clone())]);
                let _ = km.plugin_command_conflicts();
                let _ = km.plugin_command_chords(&table, &id);
            }
            let _ = is_table_name(&table);
            let _ = table_name(&table);
        }
    }
}
