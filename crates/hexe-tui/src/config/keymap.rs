//! Layering the user's `keymap.toml` over the built-in keymap.
//!
//! TOML syntax and shape errors reject the whole file (the caller reports
//! them with the file and position). Everything else is per entry, like
//! unknown keys in `config.toml`. An unknown context drops its table, and an
//! unknown action id or an unparsable chord drops that one entry: the action
//! keeps its defaults and a warning says why. That way a keymap written for
//! another hexe version, where ids may have been renamed, still starts and
//! keeps the user's other bindings. Ids and contexts hexe itself renamed
//! (`[decoder]` → `[transmuter]`, see [`crate::keymap::legacy`]) are read
//! as their new names with a deprecation warning instead. A user binding
//! that conflicts with another binding in the same context (both bound to
//! one chord, so one can never fire) is rejected the same way. Shadowing
//! across contexts is legitimate and is not reported.
//!
//! Key sequences (`"ctrl+g x"`, `"leader p"`) and the `[keymap]` options
//! table of an older hexe are not supported: they are dropped with one
//! warning each, and the rest of the file still loads.

use std::collections::BTreeSet;

use crate::action::Action;
use crate::keymap::{
    is_key_sequence, legacy, ChordSpec, Context, KeyChord, Keymap, KeymapError, KeymapFile,
    KeymapIssue, Severity, KNOWN_CHAINS, SEQUENCE_OPTIONS_TABLE,
};

/// The merged keymap plus warnings about rejected user bindings.
#[derive(Debug, Clone)]
pub struct LayeredKeymap {
    /// Defaults with the accepted user overrides.
    pub keymap: Keymap,
    /// One message per rejected user binding.
    pub warnings: Vec<String>,
}

/// Merges `user` over `defaults`, reading renamed contexts and ids as their
/// current names ([`legacy::normalize`], warned), dropping (with a warning)
/// entries with an unknown context, unknown action or bad chord, and entries that cause
/// conflicts. `defaults` must itself be conflict-free.
pub fn layer(defaults: &Keymap, user: &KeymapFile) -> Result<LayeredKeymap, KeymapError> {
    // Renamed contexts and ids (`[decoder]`, `decoder.*`) read as their
    // current names first, with a deprecation warning each.
    let (user, mut warnings) = legacy::normalize(user);
    let user = &valid_entries(&user, &mut warnings);
    // Every remaining id and chord is valid, so this cannot fail; `?` keeps
    // the merge atomic should that ever change.
    let mut keymap = defaults.clone();
    keymap.merge(user)?;

    let mut rejected: BTreeSet<(String, String)> = BTreeSet::new();
    // Each round rejects at least one more user entry or stops, and the
    // defaults alone are conflict-free, so this terminates.
    loop {
        let mut grew = false;
        for issue in keymap.check(KNOWN_CHAINS) {
            if issue.severity() != Severity::Error {
                continue;
            }
            let KeymapIssue::Conflict {
                context,
                winner,
                loser,
                ..
            } = &issue
            else {
                continue;
            };
            for id in [*winner, *loser] {
                if is_user_entry(user, *context, id)
                    && rejected.insert((context.name().to_owned(), id.to_owned()))
                {
                    grew = true;
                    warnings.push(format!(
                        "{issue}; ignoring your binding for `{id}` in [{context}] and keeping the default"
                    ));
                }
            }
        }
        if !grew {
            break;
        }
        let mut filtered = user.clone();
        for (ctx, id) in &rejected {
            if let Some(table) = filtered.0.get_mut(ctx) {
                table.remove(id);
            }
        }
        keymap = defaults.clone();
        keymap.merge(&filtered)?;
    }
    // BX3: `[browser]` keys Chrome can take, `[browser_menu]` letters the
    // popup can draw; anything else goes back to its default, said once.
    warnings.extend(crate::glass::lint(&mut keymap, defaults));
    // PC3: a command entry on a chord `[global]` already binds never
    // fires; said at load, on the chord alone (the plugin may not be
    // loaded yet). The entry stays in the file untouched.
    warnings.extend(keymap.plugin_command_conflicts());
    Ok(LayeredKeymap { keymap, warnings })
}

/// `user` without the entries [`Keymap::merge`] would reject; one warning
/// per dropped table or entry.
fn valid_entries(user: &KeymapFile, warnings: &mut Vec<String>) -> KeymapFile {
    let mut out = KeymapFile::default();
    for (ctx_name, entries) in &user.0 {
        if ctx_name == SEQUENCE_OPTIONS_TABLE {
            warnings.push(format!(
                "key sequences are not supported; the `[{SEQUENCE_OPTIONS_TABLE}]` table \
                 (leader, sequence_timeout_ms) is ignored"
            ));
            continue;
        }
        // A plugin view's table (TV4): kept whether or not the plugin is
        // loaded, so it is neither an unknown context nor dropped. Its ids
        // are the plugin's (checked when the view registers; one it does
        // not have is listed in Extensions); only its chords are checked.
        // PC3: a plugin command table, likewise (its ids are checked when
        // the plugin registers; one it does not declare is listed in
        // Extensions).
        if crate::keymap::plugin::is_table_name(ctx_name)
            || crate::keymap::plugin_cmd::is_table_name(ctx_name)
        {
            let table = out.0.entry(ctx_name.clone()).or_default();
            for (id, spec) in entries {
                let bad: Vec<&String> = spec
                    .strings()
                    .iter()
                    .filter(|s| s.parse::<KeyChord>().is_err())
                    .collect();
                if bad.is_empty() {
                    table.insert(id.clone(), spec.clone());
                    continue;
                }
                // As in every table: an entry with a bad chord is dropped
                // whole (never read as an unbind), one warning per chord.
                for s in bad {
                    let what = if is_key_sequence(s) {
                        "key sequences are not supported"
                    } else {
                        "not a key"
                    };
                    warnings.push(format!(
                        "{what}: `{}` for `{}` in `[{}]`; binding ignored",
                        crate::cli::safe_text(s),
                        crate::cli::safe_text(id),
                        crate::cli::safe_text(ctx_name)
                    ));
                }
            }
            continue;
        }
        let Some(context) = Context::from_name(ctx_name) else {
            warnings.push(format!(
                "{}; its {} binding(s) are ignored",
                KeymapError::UnknownContext(ctx_name.clone()),
                entries.len()
            ));
            continue;
        };
        let table = out.0.entry(ctx_name.clone()).or_default();
        for (id, spec) in entries {
            if Action::from_id(id).is_none() {
                let e = KeymapError::UnknownAction {
                    context,
                    id: id.clone(),
                };
                warnings.push(format!("{e}; binding ignored"));
                continue;
            }
            // A key sequence (removed feature) is dropped from the entry;
            // with nothing left the default stays (not an unbind).
            let (seqs, chords): (Vec<&String>, Vec<&String>) =
                spec.strings().iter().partition(|s| is_key_sequence(s));
            let spec = if seqs.is_empty() {
                spec.clone()
            } else {
                let seqs: Vec<String> = seqs.iter().map(|s| format!("`{s}`")).collect();
                let rest = if chords.is_empty() {
                    "keeping the default"
                } else {
                    "keeping its other keys"
                };
                warnings.push(format!(
                    "key sequences are not supported; {} for `{}` in `[{context}]` ignored, {rest}",
                    seqs.join(", "),
                    crate::cli::safe_text(id)
                ));
                if chords.is_empty() {
                    continue;
                }
                ChordSpec::Many(chords.into_iter().cloned().collect())
            };
            let bad = spec.strings().iter().find_map(|s| {
                s.parse::<KeyChord>()
                    .err()
                    .map(|source| KeymapError::BadChord {
                        context,
                        id: id.clone(),
                        chord: s.clone(),
                        source,
                    })
            });
            match bad {
                Some(e) => warnings.push(format!(
                    "{e}; ignoring your binding for `{}` and keeping the default",
                    crate::cli::safe_text(id)
                )),
                None => {
                    table.insert(id.clone(), spec.clone());
                }
            }
        }
    }
    out
}

fn is_user_entry(user: &KeymapFile, context: Context, id: &str) -> bool {
    user.0
        .get(context.name())
        .is_some_and(|table| table.contains_key(id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::tab::TabId;

    fn chord(s: &str) -> KeyChord {
        s.parse().unwrap()
    }

    fn defaults() -> Keymap {
        Keymap::defaults().unwrap()
    }

    #[test]
    fn plain_override_applies() {
        let user = KeymapFile::parse("[global]\n\"app.quit\" = \"ctrl+alt+q\"").unwrap();
        let l = layer(&defaults(), &user).unwrap();
        assert!(l.warnings.is_empty(), "{:?}", l.warnings);
        assert_eq!(
            l.keymap.lookup(&[], &chord("ctrl+alt+q")).map(Action::id),
            Some("app.quit")
        );
        assert_eq!(l.keymap.lookup(&[], &chord("ctrl+q")), None);
    }

    #[test]
    fn conflicting_user_binding_falls_back_to_default() {
        // ctrl+q is app.quit's default; giving it to the palette too would
        // make one of them dead.
        let d = defaults();
        let palette_default = d.bindings_for(&Action::from_id("app.palette").unwrap(), &[]);
        let user = KeymapFile::parse("[global]\n\"app.palette\" = \"ctrl+q\"").unwrap();
        let l = layer(&d, &user).unwrap();
        assert_eq!(l.warnings.len(), 1, "{:?}", l.warnings);
        assert!(l.warnings[0].contains("app.palette"), "{}", l.warnings[0]);
        assert_eq!(
            l.keymap.lookup(&[], &chord("ctrl+q")).map(Action::id),
            Some("app.quit")
        );
        assert_eq!(
            l.keymap
                .bindings_for(&Action::from_id("app.palette").unwrap(), &[]),
            palette_default
        );
        assert!(l
            .keymap
            .check(KNOWN_CHAINS)
            .iter()
            .all(|i| i.severity() != Severity::Error));
    }

    /// QA-82: a chord with a zero-width, bidi or combining character must
    /// not reach the warning raw (it would vanish or pile onto the
    /// surrounding text); the code point is shown instead.
    #[test]
    fn hostile_chord_characters_are_escaped_in_the_warning() {
        for (toml, want) in [
            ("[global]\n\"app.quit\" = \"ctrl+\u{200b}q\"", "U+200B"),
            ("[global]\n\"app.quit\" = \"\u{202e}k\"", "U+202E"),
            ("[global]\n\"app.quit\" = \"c\u{0301}\u{0301}\"", "U+0301"),
        ] {
            let user = KeymapFile::parse(toml).unwrap();
            let l = layer(&defaults(), &user).unwrap();
            assert_eq!(l.warnings.len(), 1, "{toml}: {:?}", l.warnings);
            let w = &l.warnings[0];
            assert!(w.contains(want), "{toml}: missing {want} in {w:?}");
            assert!(
                !w.contains('\u{200b}') && !w.contains('\u{202e}') && !w.contains('\u{0301}'),
                "{toml}: raw hidden char leaked: {w:?}"
            );
        }
    }

    #[test]
    fn non_conflicting_entries_survive_a_rejection() {
        let user =
            KeymapFile::parse("[global]\n\"app.palette\" = \"ctrl+q\"\n\"app.help\" = \"f12\"")
                .unwrap();
        let l = layer(&defaults(), &user).unwrap();
        assert_eq!(l.warnings.len(), 1);
        assert_eq!(
            l.keymap.lookup(&[], &chord("f12")).map(Action::id),
            Some("app.help")
        );
    }

    #[test]
    fn two_user_entries_on_one_chord_both_rejected() {
        let user = KeymapFile::parse("[global]\n\"app.palette\" = \"f12\"\n\"app.help\" = \"f12\"")
            .unwrap();
        let l = layer(&defaults(), &user).unwrap();
        assert_eq!(l.warnings.len(), 2, "{:?}", l.warnings);
        assert_eq!(l.keymap.lookup(&[], &chord("f12")), None);
    }

    #[test]
    fn bad_entries_are_dropped_one_by_one() {
        let user = KeymapFile::parse(
            "[global]\n\"app.nope\" = \"f12\"\n\"app.help\" = \"f11\"\n\
             \"app.palette\" = [\"f9\", \"ctrl+nope\"]\n\
             [nowhere]\n\"app.quit\" = \"f7\"\n",
        )
        .unwrap();
        let d = defaults();
        let l = layer(&d, &user).unwrap();
        assert_eq!(l.warnings.len(), 3, "{:?}", l.warnings);
        assert!(
            l.warnings.iter().any(|w| w.contains("app.nope")),
            "{:?}",
            l.warnings
        );
        assert!(
            l.warnings.iter().any(|w| w.contains("ctrl+nope")),
            "{:?}",
            l.warnings
        );
        assert!(
            l.warnings.iter().any(|w| w.contains("[nowhere]")),
            "{:?}",
            l.warnings
        );
        // The good entry applies.
        assert_eq!(
            l.keymap.lookup(&[], &chord("f11")).map(Action::id),
            Some("app.help")
        );
        // An entry with one bad chord is dropped whole: defaults kept, the
        // good chord in it is not applied either.
        let palette = Action::from_id("app.palette").unwrap();
        assert_eq!(
            l.keymap.bindings_for(&palette, &[]),
            d.bindings_for(&palette, &[])
        );
        // f9 was not applied to app.palette (the entry was dropped whole); it
        // keeps its default global binding (insertion.toggle, M6).
        assert_eq!(
            l.keymap.lookup(&[], &chord("f9")).map(Action::id),
            Some("insertion.toggle")
        );
        assert_eq!(l.keymap.lookup(&[], &chord("f7")), None);
    }

    /// TV4: a `[plugin-<plugin>-<view>]` table is the table of a plugin
    /// view that may not be loaded. It is no unknown context: no warning,
    /// nothing dropped, whatever ids it names (they are the plugin's);
    /// only a chord that is no chord is refused, entry by entry.
    #[test]
    fn a_plugin_views_table_is_kept_without_a_warning() {
        let user = KeymapFile::parse(
            "[plugin-acme-notes-hosts]\n\"refresh\" = \"f7\"\n\"export\" = []\n\
             \"plugin_view.actions\" = [\"a\", \"f10\"]\n\"Not An Id\" = \"f12\"\n\
             [global]\n\"app.help\" = \"f11\"\n",
        )
        .unwrap();
        let l = layer(&defaults(), &user).unwrap();
        assert!(l.warnings.is_empty(), "{:?}", l.warnings);
        let table = l.keymap.plugin_table("plugin-acme-notes-hosts").unwrap();
        assert_eq!(table.len(), 4);
        assert_eq!(table.get("refresh"), Some(&vec![chord("f7")]));
        assert_eq!(table.get("export"), Some(&Vec::new()));
        // Nothing of it is live while the view is not registered.
        assert_eq!(l.keymap.lookup(&[Context::List], &chord("f7")), None);
        assert_eq!(l.keymap.contexts().count(), Context::ALL.len());
        // The rest of the file loads as ever.
        assert_eq!(
            l.keymap.lookup(&[], &chord("f11")).map(Action::id),
            Some("app.help")
        );
        // Registered, the table is the view's top layer.
        let mut km = l.keymap;
        let ctx = km
            .register_plugin_view(
                "plugin-acme-notes-hosts",
                TabId(16),
                &[hexe_core::plugin::view::KeyHint::new("r", "refresh")],
                &[Context::List],
            )
            .unwrap();
        let chain = [Context::List, ctx];
        assert!(matches!(
            km.lookup(&chain, &chord("f7")),
            Some(Action::PluginView { action, .. }) if action == "refresh"
        ));
        assert_eq!(km.lookup(&chain, &chord("r")), None);
        assert_eq!(
            km.lookup(&chain, &chord("a")),
            Some(&Action::PluginViewActions)
        );

        // A bad chord and a key sequence: that entry only, with a warning.
        let user = KeymapFile::parse(
            "[plugin-acme-notes-hosts]\n\"refresh\" = [\"f7\", \"ctrl+nope\"]\n\
             \"export\" = \"g g\"\n\"note\" = \"f10\"\n",
        )
        .unwrap();
        let l = layer(&defaults(), &user).unwrap();
        assert_eq!(l.warnings.len(), 2, "{:?}", l.warnings);
        assert!(l.warnings.iter().any(|w| w.contains("ctrl+nope")));
        assert!(l
            .warnings
            .iter()
            .any(|w| w.contains("key sequences") && w.contains("plugin-acme-notes-hosts")));
        let table = l.keymap.plugin_table("plugin-acme-notes-hosts").unwrap();
        assert_eq!(table.keys().collect::<Vec<_>>(), ["note"]);
        // A table that only looks like one is still an unknown context.
        let user =
            KeymapFile::parse("[plugins]\n\"x\" = \"f7\"\n[plugin-]\n\"x\" = \"f7\"\n").unwrap();
        let l = layer(&defaults(), &user).unwrap();
        assert_eq!(l.warnings.len(), 2, "{:?}", l.warnings);
    }

    /// Witch-theme rename: a keymap written for Decoder (`[decoder]`,
    /// `decoder.*`, `decoder.apply.<transform>`) binds the Transmuter
    /// actions, with a deprecation warning per old name.
    #[test]
    fn legacy_decoder_names_bind_transmuter_actions() {
        let user = KeymapFile::parse(
            "[decoder]\n\"decoder.clear\" = \"f9\"\n\"decoder.apply.url-decode\" = \"f10\"\n\
             \"decoder.hash\" = \"f11\"\n\
             [global]\n\"decoder.send_to\" = \"f12\"\n",
        )
        .unwrap();
        let l = layer(&defaults(), &user).unwrap();
        let chain = [Context::Editor, Context::Transmuter];
        for (key, id) in [
            ("f9", "transmuter.clear"),
            ("f10", "transmuter.apply.url-decode"),
            ("f11", "transmuter.hash"),
            ("f12", "transmuter.send_to"),
        ] {
            assert_eq!(
                l.keymap.lookup(&chain, &chord(key)).map(Action::id),
                Some(id),
                "{key}"
            );
        }
        // The replaced default (alt+h) is gone, as with the new name.
        assert_ne!(
            l.keymap.lookup(&chain, &chord("alt+h")).map(Action::id),
            Some("transmuter.hash")
        );
        // [decoder] plus four ids.
        assert_eq!(l.warnings.len(), 5, "{:?}", l.warnings);
        assert!(l.warnings.iter().all(|w| w.contains("renamed")));
        assert!(l
            .warnings
            .iter()
            .any(|w| w.contains("`[decoder]`") && w.contains("`[transmuter]`")));
        assert!(l
            .warnings
            .iter()
            .any(|w| w.contains("`decoder.send_to`") && w.contains("`transmuter.send_to`")));
    }

    #[test]
    fn current_transmuter_names_load_without_warnings() {
        let user = KeymapFile::parse(
            "[transmuter]\n\"transmuter.clear\" = \"f9\"\n\
             \"transmuter.apply.url-decode\" = \"f10\"\n",
        )
        .unwrap();
        let l = layer(&defaults(), &user).unwrap();
        assert!(l.warnings.is_empty(), "{:?}", l.warnings);
        let chain = [Context::Editor, Context::Transmuter];
        assert_eq!(
            l.keymap.lookup(&chain, &chord("f9")).map(Action::id),
            Some("transmuter.clear")
        );
        assert_eq!(
            l.keymap.lookup(&chain, &chord("f10")).map(Action::id),
            Some("transmuter.apply.url-decode")
        );
    }

    #[test]
    fn new_name_wins_over_legacy_name() {
        let user = KeymapFile::parse(
            "[decoder]\n\"decoder.clear\" = \"f9\"\n\
             [transmuter]\n\"transmuter.clear\" = \"f10\"\n",
        )
        .unwrap();
        let l = layer(&defaults(), &user).unwrap();
        let chain = [Context::Editor, Context::Transmuter];
        assert_eq!(
            l.keymap.lookup(&chain, &chord("f10")).map(Action::id),
            Some("transmuter.clear")
        );
        // The legacy `[decoder] decoder.clear = f9` is ignored, so f9 keeps its
        // default global binding (insertion.toggle, M6), proving it never bound
        // decoder.clear here.
        assert_eq!(
            l.keymap.lookup(&chain, &chord("f9")).map(Action::id),
            Some("insertion.toggle")
        );
        assert!(
            l.warnings.iter().any(|w| w.contains("is ignored")),
            "{:?}",
            l.warnings
        );
    }

    /// Renamed contexts and ids still load with plain chords (the alias
    /// path rewrites names only, never the binding strings).
    #[test]
    fn legacy_repeater_names_carry_chords() {
        let user = KeymapFile::parse(
            "[repeater]\n\"repeater.send\" = [\"f9\", \"ctrl+shift+s\"]\n\
             \"repeater.tab_reopen\" = \"alt+shift+u\"\n",
        )
        .unwrap();
        let l = layer(&defaults(), &user).unwrap();
        assert!(
            l.warnings.iter().all(|w| w.contains("renamed")),
            "{:?}",
            l.warnings
        );
        let chain = [Context::Editor, Context::Recast];
        for key in ["f9", "ctrl+shift+s"] {
            assert_eq!(
                l.keymap.lookup(&chain, &chord(key)).map(Action::id),
                Some("recast.cast"),
                "{key}"
            );
        }
        assert_eq!(
            l.keymap
                .lookup(&chain, &chord("alt+shift+u"))
                .map(Action::id),
            Some("recast.tab_reopen")
        );
    }

    /// A `keymap.toml` from the removed key-sequence feature still loads:
    /// the `[keymap]` options table and every sequence are dropped with one
    /// warning each, and everything else applies.
    #[test]
    fn key_sequences_and_the_keymap_table_are_ignored_with_a_warning() {
        let user = KeymapFile::parse(
            "[keymap]\nleader = \"ctrl+g\"\nsequence_timeout_ms = 5000\n\
             [global]\n\"app.palette\" = [\"ctrl+shift+p\", \"ctrl+p\", \"leader p\"]\n\
             \"scry.send_to\" = \"ctrl+g x\"\n\
             \"app.help\" = [\"f12\", \"g g\", \"leader ?\"]\n\
             \"app.quit\" = \"ctrl+alt+q\"\n",
        )
        .unwrap();
        let l = layer(&defaults(), &user).unwrap();
        assert_eq!(l.warnings.len(), 4, "{:?}", l.warnings);
        assert!(
            l.warnings
                .iter()
                .all(|w| w.starts_with("key sequences are not supported")),
            "{:?}",
            l.warnings
        );
        assert!(l.warnings.iter().any(|w| w.contains("`[keymap]` table")));
        assert!(l.warnings.iter().any(|w| w
            .contains("`ctrl+g x` for `scry.send_to` in `[global]` ignored, keeping the default")));
        assert!(l
            .warnings
            .iter()
            .any(|w| w.contains("`g g`, `leader ?` for `app.help`")));
        let at = |c: &str| l.keymap.lookup(&[], &chord(c)).map(Action::id);
        // The chords of a partly-sequence entry apply.
        assert_eq!(at("ctrl+p"), Some("app.palette"));
        assert_eq!(at("f12"), Some("app.help"));
        assert_eq!(at("f1"), None);
        assert_eq!(at("ctrl+alt+q"), Some("app.quit"));
        // An all-sequence entry keeps the default (no key); the old leader
        // does nothing.
        assert!(l.keymap.bindings_for(&Action::SendToScry, &[]).is_empty());
        // (`ctrl+g` is the navigation menu since Q1: the old leader option
        // still binds nothing of its own; `ctrl+k` is unbound in `[global]` —
        // it is `editor.delete_line` in `[editor]` since 2026-12, a different
        // chain, and `at` looks up the global chain only.)
        assert_eq!(at("ctrl+k"), None);
    }

    /// Go to tool 1–9 has no default key (user decision 2026-11-08); a
    /// user binding such as `alt+3` still works.
    #[test]
    fn tab_select_has_no_default_key_but_can_be_bound() {
        let km = defaults();
        for n in 0..9 {
            let action = Action::SelectTab(TabId(n));
            assert_eq!(action.id(), format!("tab.select.{}", n + 1));
            assert!(km.bindings_for(&action, &[]).is_empty(), "{}", action.id());
            assert_eq!(km.lookup(&[], &chord(&format!("alt+{}", n + 1))), None);
        }
        let user = KeymapFile::parse("[global]\n\"tab.select.3\" = \"alt+3\"\n").unwrap();
        let l = layer(&km, &user).unwrap();
        assert!(l.warnings.is_empty(), "{:?}", l.warnings);
        for chain in [
            &[][..],
            &[Context::List, Context::History, Context::Proxy][..],
            &[Context::Editor, Context::Recast][..],
        ] {
            assert_eq!(
                l.keymap.lookup(chain, &chord("alt+3")),
                Some(&Action::SelectTab(TabId(2))),
                "{chain:?}"
            );
        }
    }

    /// The Intruder → Ritual aliases carry plain chords the same way.
    #[test]
    fn legacy_intruder_names_carry_chords() {
        // `ctrl+shift+f8` is a free kitty chord (the letter ctrl+shift chords
        // are default Ritual bindings since the No-ALT remap, 2026-11-10).
        let user = KeymapFile::parse(
            "[intruder]\n\"intruder.start\" = [\"f9\", \"ctrl+shift+f8\"]\n\
             \"intruder.attack_type\" = \"f10\"\n\
             [global]\n\"intruder.send_to\" = [\"ctrl+i\", \"f11\"]\n",
        )
        .unwrap();
        let l = layer(&defaults(), &user).unwrap();
        assert!(
            l.warnings.iter().all(|w| w.contains("renamed")),
            "{:?}",
            l.warnings
        );
        let chain = [Context::Editor, Context::Ritual];
        let at = |chain: &[Context], key: &str| l.keymap.lookup(chain, &chord(key)).map(Action::id);
        assert_eq!(at(&chain, "f9"), Some("ritual.start"));
        assert_eq!(at(&chain, "ctrl+shift+f8"), Some("ritual.start"));
        assert_eq!(at(&chain, "f10"), Some("ritual.attack_type"));
        assert_eq!(at(&[], "f11"), Some("ritual.send_to"));
        assert_eq!(at(&[], "ctrl+i"), Some("ritual.send_to"));
    }

    /// The Collaborator → Oracle table alias layers like `[oracle]`: its
    /// bindings land in the Oracle chain (and its sub-contexts inherit).
    #[test]
    fn legacy_collaborator_table_binds_in_oracle() {
        let user = KeymapFile::parse("[collaborator]\n\"oast.poll_now\" = [\"f9\", \"alt+f5\"]\n")
            .unwrap();
        let l = layer(&defaults(), &user).unwrap();
        assert_eq!(l.warnings.len(), 1, "{:?}", l.warnings);
        assert!(
            l.warnings[0].contains("renamed `[oracle]`"),
            "{:?}",
            l.warnings
        );
        for chain in [
            &[Context::Oracle][..],
            &[Context::Editor, Context::Canary, Context::Oracle][..],
        ] {
            for key in ["f9", "alt+f5"] {
                assert_eq!(
                    l.keymap.lookup(chain, &chord(key)).map(Action::id),
                    Some("oast.poll_now"),
                    "{key} in {chain:?}"
                );
            }
        }
    }

    /// The compare tool was `[comparer]` / `comparer.*` before it was named
    /// Scry: a keymap written then binds the Scry actions, with no warning.
    #[test]
    fn legacy_comparer_names_bind_scry_silently() {
        let user = KeymapFile::parse(
            "[comparer]\n\"comparer.swap\" = \"f9\"\n\"comparer.words\" = \"f10\"\n\
             [global]\n\"comparer.send_to\" = \"f7\"\n",
        )
        .unwrap();
        let l = layer(&defaults(), &user).unwrap();
        assert!(l.warnings.is_empty(), "{:?}", l.warnings);
        let chain = [Context::List, Context::Scry];
        for (key, id) in [
            ("f9", "scry.swap"),
            ("f10", "scry.words"),
            ("f7", "scry.send_to"),
        ] {
            assert_eq!(
                l.keymap.lookup(&chain, &chord(key)).map(Action::id),
                Some(id),
                "{key}"
            );
        }
        // The replaced default (ctrl+shift+w) is gone, as with the new name.
        assert_ne!(
            l.keymap
                .lookup(&chain, &chord("ctrl+shift+w"))
                .map(Action::id),
            Some("scry.words")
        );
    }

    /// The Scry overlay's table was `[scry]` before the tool took the name:
    /// the ids only the overlay had still bind it there, with no warning.
    #[test]
    fn old_scry_overlay_ids_still_bind_the_overlay() {
        let user =
            KeymapFile::parse("[scry]\n\"scry.part\" = \"f9\"\n\"scry.to_comparer\" = \"f10\"\n")
                .unwrap();
        let l = layer(&defaults(), &user).unwrap();
        assert!(l.warnings.is_empty(), "{:?}", l.warnings);
        let overlay = [Context::ScryOverlay];
        assert_eq!(
            l.keymap.lookup(&overlay, &chord("f9")).map(Action::id),
            Some("scry_overlay.part")
        );
        assert_eq!(
            l.keymap.lookup(&overlay, &chord("f10")).map(Action::id),
            Some("scry_overlay.to_tab")
        );
        // Not a binding of the tool's table (f9 keeps its global meaning).
        assert_ne!(
            l.keymap
                .lookup(&[Context::Scry], &chord("f9"))
                .map(Action::id),
            Some("scry_overlay.part")
        );
    }
}
