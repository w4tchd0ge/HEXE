//! Renamed keymap names, still read as aliases.
//!
//! Tools get renamed (the witch-theme renames: Decoder → Transmuter,
//! Repeater → Recast, Intruder → Ritual, Collaborator → Oracle; and the
//! compare tool, once `[comparer]`, is Scry), and a user's `keymap.toml`
//! written for an older hexe must keep working. Three tables list what was
//! renamed:
//!
//! - [`LEGACY_CONTEXTS`]: an old `[context]` table name → the context it is
//!   now (`[decoder]` → `[transmuter]`, `[repeater]` → `[recast]`,
//!   `[intruder]` → `[ritual]`, `[collaborator]` → `[oracle]`).
//! - [`LEGACY_IDS`]: an old action id → its new id, for ids whose rename is
//!   not a plain prefix swap (`repeater.send` → `recast.cast`,
//!   `logger.filter.repeater` → `logger.filter.recast`). Checked first.
//! - [`LEGACY_ID_PREFIXES`]: an old action-id prefix → the new prefix
//!   (`decoder.` → `transmuter.`, so `decoder.apply.url-decode` reads as
//!   `transmuter.apply.url-decode`). A prefix ends at a `.` and matches whole
//!   segments only.
//!
//! [`normalize`] rewrites a parsed user file to current names before it is
//! validated and layered ([`crate::config::keymap::layer`]), with one
//! deprecation warning per old name it read. When the old and the new
//! spelling bind the same action in the same context, the **new one wins**
//! (fewer legacy parts wins; on a tie the first in sorted table and id
//! order) and the
//! ignored entry gets a warning too. An old id whose new spelling (by
//! prefix) is not a known action is left as written, so the unknown-action
//! warning names what the user typed; [`LEGACY_IDS`] rows always apply
//! (they are listed one by one; its mouse ids are not bindable anyway, so
//! the rewritten id then gets the usual warning for that).
//!
//! The Scry rename (2026-12-07) is read **silently** ([`SILENT_CONTEXTS`],
//! [`SILENT_ID_PREFIXES`], [`SCRY_OVERLAY_IDS`]): no deprecation warning,
//! only the "is ignored" one when both spellings are set. The tool took the
//! `[scry]` table and the `scry.` prefix, which the Scry overlay's keys had
//! before it; those are `[scry_overlay]` and `scry_overlay.*` now. The four
//! old overlay ids no tool action shares ([`SCRY_OVERLAY_IDS`]) are still
//! read, and moved to `[scry_overlay]` when written under `[scry]`
//! ([`moved_context`]). `scry.next_diff`, `scry.prev_diff` and `scry.layout`
//! name the tool's actions now: a file that bound the overlay's under those
//! ids binds the tool's instead (the two cannot be told apart).
//!
//! The shipped defaults and [`super::Keymap::merge`] use current names only.
//! To rename another tool, add a row to each table (and keep it: users'
//! files are never rewritten for them).

use std::collections::BTreeMap;

use super::{ChordSpec, Context, KeymapFile};
use crate::action::Action;

/// Old `[context]` table names and the context each is now.
pub const LEGACY_CONTEXTS: &[(&str, Context)] = &[
    ("decoder", Context::Transmuter),
    ("repeater", Context::Recast),
    ("intruder", Context::Ritual),
    ("collaborator", Context::Oracle),
    ("comparer", Context::Scry),
];

/// Old table names read without a deprecation warning.
pub const SILENT_CONTEXTS: &[&str] = &["comparer"];

/// Old action ids renamed other than by [`LEGACY_ID_PREFIXES`] (exact
/// match, checked first).
pub const LEGACY_IDS: &[(&str, &str)] = &[
    // The Dashboard is gone; its event log is the Messages panel.
    ("tab.select.1", "messages.show"),
    ("repeater.send", "recast.cast"),
    ("logger.filter.repeater", "logger.filter.recast"),
    ("mouse.repeater_tab", "mouse.recast_tab"),
    ("mouse.repeater_tab_close", "mouse.recast_tab_close"),
    ("logger.filter.intruder", "logger.filter.ritual"),
    ("mouse.intruder_tab", "mouse.ritual_tab"),
    ("mouse.intruder_tab_close", "mouse.ritual_tab_close"),
    ("mouse.intruder_interactions", "mouse.ritual_interactions"),
    (
        "menu.intruder_interactions_set",
        "menu.ritual_interactions_set",
    ),
    ("scry.mode", "scry_overlay.mode"),
    ("scry.decoded", "scry_overlay.decoded"),
    ("scry.part", "scry_overlay.part"),
    ("scry.to_comparer", "scry_overlay.to_tab"),
];

/// The Scry overlay's old ids ([`LEGACY_IDS`] rows) that no action of the
/// Scry tool shares: read without a warning, and as `[scry_overlay]`
/// entries when written in the overlay's old `[scry]` table.
pub const SCRY_OVERLAY_IDS: &[&str] =
    &["scry.mode", "scry.decoded", "scry.part", "scry.to_comparer"];

/// Old ids read without a deprecation warning: the user did nothing wrong,
/// and a key on the Dashboard opens its successor.
pub const SILENT_IDS: &[&str] = &["tab.select.1"];

/// Old action-id prefixes and their replacements (both end in `.`).
pub const LEGACY_ID_PREFIXES: &[(&str, &str)] = &[
    ("decoder.", "transmuter."),
    ("repeater.", "recast."),
    ("intruder.", "ritual."),
    ("comparer.", "scry."),
];

/// Old action-id prefixes read without a deprecation warning.
pub const SILENT_ID_PREFIXES: &[&str] = &["comparer."];

/// The context a legacy table name stands for (`None` for current names and
/// unknown ones).
pub fn legacy_context(name: &str) -> Option<Context> {
    LEGACY_CONTEXTS
        .iter()
        .find(|(old, _)| *old == name)
        .map(|(_, ctx)| *ctx)
}

/// The current spelling of a legacy action id: its [`LEGACY_IDS`] row, or,
/// if `id` starts with a legacy prefix, the rewritten id when that is a
/// known action.
pub fn legacy_id(id: &str) -> Option<String> {
    if let Some((_, new)) = LEGACY_IDS.iter().find(|(old, _)| *old == id) {
        return Some((*new).to_owned());
    }
    LEGACY_ID_PREFIXES.iter().find_map(|(old, new)| {
        let rest = id.strip_prefix(old)?;
        let renamed = format!("{new}{rest}");
        Action::from_id(&renamed).is_some().then_some(renamed)
    })
}

/// The context an entry `id` written in table `table` belongs to when that
/// is not the table's own: an old Scry overlay id ([`SCRY_OVERLAY_IDS`])
/// under `[scry]`, the overlay's table before the Scry tool took the name.
pub fn moved_context(table: &str, id: &str) -> Option<Context> {
    (table == Context::Scry.name() && SCRY_OVERLAY_IDS.contains(&id))
        .then_some(Context::ScryOverlay)
}

/// Whether the old action id `id` is read without a deprecation warning.
fn silent_id(id: &str) -> bool {
    SCRY_OVERLAY_IDS.contains(&id)
        || SILENT_IDS.contains(&id)
        || SILENT_ID_PREFIXES.iter().any(|p| id.starts_with(p))
}

/// `file` with legacy context names and action ids rewritten to current
/// ones, plus one deprecation warning per legacy name read (the silent rows
/// excepted) and per entry dropped because the current spelling is also
/// set.
pub fn normalize(file: &KeymapFile) -> (KeymapFile, Vec<String>) {
    let mut warnings = Vec::new();
    // context → id → (legacy parts, original spelling, chords)
    type Entry = (u8, (String, String), ChordSpec);
    let mut staged: BTreeMap<String, BTreeMap<String, Entry>> = BTreeMap::new();
    for (ctx_name, entries) in &file.0 {
        let ctx_alias = legacy_context(ctx_name);
        if let Some(ctx) = ctx_alias.filter(|_| !SILENT_CONTEXTS.contains(&ctx_name.as_str())) {
            warnings.push(format!(
                "keymap context `[{ctx_name}]` was renamed `[{ctx}]`; read as `[{ctx}]` (rename the table)"
            ));
        }
        let ctx_table = ctx_alias.map_or_else(|| ctx_name.clone(), |c| c.name().to_owned());
        // An empty table stays in the file.
        staged.entry(ctx_table.clone()).or_default();
        for (id, spec) in entries {
            let id_alias = legacy_id(id);
            if let Some(new) = id_alias.as_ref().filter(|_| !silent_id(id)) {
                warnings.push(format!(
                    "action `{id}` in [{ctx_name}] was renamed `{new}`; read as `{new}` (rename it)"
                ));
            }
            let rank = u8::from(ctx_alias.is_some()) + u8::from(id_alias.is_some());
            // An old overlay key under `[scry]` goes to `[scry_overlay]`.
            let ctx_new = moved_context(ctx_name, id)
                .map_or_else(|| ctx_table.clone(), |c| c.name().to_owned());
            let table = staged.entry(ctx_new.clone()).or_default();
            let id_new = id_alias.unwrap_or_else(|| id.clone());
            let original = (ctx_name.clone(), id.clone());
            match table.get(&id_new) {
                Some((kept_rank, kept, _)) if *kept_rank <= rank => {
                    warnings.push(format!(
                        "`{}` in [{}] is ignored: `{id_new}` in [{ctx_new}] is also set (as `{}` in [{}]) and wins",
                        original.1, original.0, kept.1, kept.0
                    ));
                }
                Some((_, dropped, _)) => {
                    warnings.push(format!(
                        "`{}` in [{}] is ignored: `{id_new}` in [{ctx_new}] is also set (as `{id}` in [{ctx_name}]) and wins",
                        dropped.1, dropped.0
                    ));
                    table.insert(id_new, (rank, original, spec.clone()));
                }
                None => {
                    table.insert(id_new, (rank, original, spec.clone()));
                }
            }
        }
    }
    let out = staged
        .into_iter()
        .map(|(ctx, table)| {
            let table = table
                .into_iter()
                .map(|(id, (_, _, spec))| (id, spec))
                .collect();
            (ctx, table)
        })
        .collect();
    (KeymapFile(out), warnings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::RitualCmd;

    fn file(toml: &str) -> KeymapFile {
        match KeymapFile::parse(toml) {
            Ok(f) => f,
            Err(e) => panic!("{e}"),
        }
    }

    fn spec(f: &KeymapFile, ctx: &str, id: &str) -> Option<ChordSpec> {
        f.0.get(ctx).and_then(|t| t.get(id)).cloned()
    }

    #[test]
    fn every_legacy_row_points_at_current_names() {
        for (old, ctx) in LEGACY_CONTEXTS {
            assert_eq!(Context::from_name(old), None, "{old} is still current");
            assert_eq!(Context::from_name(ctx.name()), Some(*ctx));
        }
        let mouse = [
            Action::RecastSelectTab(0).id(),
            Action::RecastCloseTabAt(0).id(),
            Action::Ritual(RitualCmd::SelectTab(0)).id(),
            Action::Ritual(RitualCmd::CloseTabAt(0)).id(),
            Action::Ritual(RitualCmd::ShowInteractionsAt(0)).id(),
            Action::Ritual(RitualCmd::ShowInteractionsOf(0)).id(),
        ];
        for (old, new) in LEGACY_IDS {
            assert_eq!(Action::from_id(old), None, "{old} is still current");
            assert!(!mouse.contains(old), "{old} is still current");
            assert!(
                Action::from_id(new).is_some() || mouse.contains(new),
                "{new} names no action"
            );
        }
        for (old, new) in LEGACY_ID_PREFIXES {
            assert!(old.ends_with('.') && new.ends_with('.'), "{old} → {new}");
            assert!(
                Action::all().iter().all(|a| !a.id().starts_with(old)),
                "{old} is still a current prefix"
            );
            assert!(
                Action::all().iter().any(|a| a.id().starts_with(new)),
                "{new} names no action"
            );
        }
    }

    #[test]
    fn legacy_context_and_ids_are_rewritten_with_warnings() {
        let (out, warnings) = normalize(&file(
            "[decoder]\n\"decoder.clear\" = \"alt+c\"\n\"decoder.apply.url-decode\" = \"alt+u\"\n\
             [global]\n\"decoder.send_to\" = \"f9\"\n",
        ));
        assert_eq!(
            spec(&out, "transmuter", "transmuter.clear"),
            Some(ChordSpec::One("alt+c".into()))
        );
        assert_eq!(
            spec(&out, "transmuter", "transmuter.apply.url-decode"),
            Some(ChordSpec::One("alt+u".into()))
        );
        assert_eq!(
            spec(&out, "global", "transmuter.send_to"),
            Some(ChordSpec::One("f9".into()))
        );
        assert!(!out.0.contains_key("decoder"));
        // One for the table, one per id.
        assert_eq!(warnings.len(), 4, "{warnings:?}");
        assert!(warnings[0].contains("`[decoder]` was renamed `[transmuter]`"));
        assert!(warnings
            .iter()
            .any(|w| w.contains("`decoder.apply.url-decode`")
                && w.contains("`transmuter.apply.url-decode`")));
    }

    /// Repeater → Recast: the table, the prefix, and the ids renamed beyond
    /// the prefix (`repeater.send` is `recast.cast`, not `recast.send`).
    #[test]
    fn repeater_names_read_as_recast() {
        let (out, warnings) = normalize(&file(
            "[repeater]\n\"repeater.send\" = \"f5\"\n\"repeater.tab_next\" = \"alt+.\"\n\
             [global]\n\"repeater.send_to\" = \"ctrl+r\"\n\"repeater.switch_to\" = \"f8\"\n\
             [logger]\n\"logger.filter.repeater\" = \"alt+2\"\n",
        ));
        assert_eq!(
            spec(&out, "recast", "recast.cast"),
            Some(ChordSpec::One("f5".into()))
        );
        assert_eq!(spec(&out, "recast", "recast.send"), None);
        assert_eq!(
            spec(&out, "recast", "recast.tab_next"),
            Some(ChordSpec::One("alt+.".into()))
        );
        assert_eq!(
            spec(&out, "global", "recast.send_to"),
            Some(ChordSpec::One("ctrl+r".into()))
        );
        assert_eq!(
            spec(&out, "global", "recast.switch_to"),
            Some(ChordSpec::One("f8".into()))
        );
        assert_eq!(
            spec(&out, "logger", "logger.filter.recast"),
            Some(ChordSpec::One("alt+2".into()))
        );
        assert!(!out.0.contains_key("repeater"));
        // One for the table, one per id.
        assert_eq!(warnings.len(), 6, "{warnings:?}");
        assert!(warnings
            .iter()
            .any(|w| w.contains("`repeater.send`") && w.contains("`recast.cast`")));
        assert!(warnings
            .iter()
            .any(|w| w.contains("`[repeater]` was renamed `[recast]`")));
        for (old, new) in [
            ("mouse.repeater_tab", "mouse.recast_tab"),
            ("mouse.repeater_tab_close", "mouse.recast_tab_close"),
            ("repeater.send", "recast.cast"),
            ("repeater.history_next", "recast.history_next"),
        ] {
            assert_eq!(legacy_id(old).as_deref(), Some(new), "{old}");
        }
    }

    /// Intruder → Ritual: the table, the prefix, the Logger chip and the
    /// mouse/menu ids (not bindable, but listed so they are not stray).
    #[test]
    fn intruder_names_read_as_ritual() {
        let (out, warnings) = normalize(&file(
            "[intruder]\n\"intruder.start\" = \"f5\"\n\"intruder.cancel\" = \"alt+q\"\n\
             [global]\n\"intruder.send_to\" = \"ctrl+i\"\n\
             [results]\n\"intruder.sort.status\" = \"t\"\n\
             [logger]\n\"logger.filter.intruder\" = \"alt+3\"\n",
        ));
        assert_eq!(
            spec(&out, "ritual", "ritual.start"),
            Some(ChordSpec::One("f5".into()))
        );
        assert_eq!(
            spec(&out, "ritual", "ritual.cancel"),
            Some(ChordSpec::One("alt+q".into()))
        );
        assert_eq!(
            spec(&out, "global", "ritual.send_to"),
            Some(ChordSpec::One("ctrl+i".into()))
        );
        assert_eq!(
            spec(&out, "results", "ritual.sort.status"),
            Some(ChordSpec::One("t".into()))
        );
        assert_eq!(
            spec(&out, "logger", "logger.filter.ritual"),
            Some(ChordSpec::One("alt+3".into()))
        );
        assert!(!out.0.contains_key("intruder"));
        // One for the table, one per id.
        assert_eq!(warnings.len(), 6, "{warnings:?}");
        assert!(warnings
            .iter()
            .any(|w| w.contains("`[intruder]` was renamed `[ritual]`")));
        assert!(warnings
            .iter()
            .any(|w| w.contains("`intruder.send_to`") && w.contains("`ritual.send_to`")));
        for (old, new) in [
            ("mouse.intruder_tab", "mouse.ritual_tab"),
            ("mouse.intruder_tab_close", "mouse.ritual_tab_close"),
            ("mouse.intruder_interactions", "mouse.ritual_interactions"),
            (
                "menu.intruder_interactions_set",
                "menu.ritual_interactions_set",
            ),
            ("intruder.filter.hits", "ritual.filter.hits"),
            ("intruder.show_interactions", "ritual.show_interactions"),
        ] {
            assert_eq!(legacy_id(old).as_deref(), Some(new), "{old}");
        }
    }

    /// Collaborator → Oracle: only the table was named after the tool (its
    /// actions were `oast.*` from the start and stay so), so there is no
    /// id row; `oast.*` ids pass through under `[collaborator]`.
    #[test]
    fn collaborator_table_reads_as_oracle() {
        let (out, warnings) = normalize(&file(
            "[collaborator]\n\"oast.poll_now\" = \"f6\"\n\"oast.view_next\" = \"alt+n\"\n",
        ));
        assert_eq!(
            spec(&out, "oracle", "oast.poll_now"),
            Some(ChordSpec::One("f6".into()))
        );
        assert_eq!(
            spec(&out, "oracle", "oast.view_next"),
            Some(ChordSpec::One("alt+n".into()))
        );
        assert!(!out.0.contains_key("collaborator"));
        // One for the table; the ids are current.
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("`[collaborator]` was renamed `[oracle]`"));
        assert_eq!(legacy_id("oast.poll_now"), None);
        assert_eq!(legacy_context("collaborator"), Some(Context::Oracle));
    }

    #[test]
    fn new_oracle_spelling_wins_over_old() {
        let (out, warnings) = normalize(&file(
            "[collaborator]\n\"oast.poll_now\" = \"f6\"\n\"oast.view_prev\" = \"alt+p\"\n\
             [oracle]\n\"oast.poll_now\" = \"f7\"\n",
        ));
        assert_eq!(
            spec(&out, "oracle", "oast.poll_now"),
            Some(ChordSpec::One("f7".into()))
        );
        // A key only the old table sets is still read.
        assert_eq!(
            spec(&out, "oracle", "oast.view_prev"),
            Some(ChordSpec::One("alt+p".into()))
        );
        assert_eq!(
            warnings.iter().filter(|w| w.contains("is ignored")).count(),
            1,
            "{warnings:?}"
        );
    }

    #[test]
    fn new_ritual_spelling_wins_over_old() {
        let (out, warnings) = normalize(&file(
            "[ritual]\n\"ritual.start\" = \"f6\"\n[intruder]\n\"intruder.start\" = \"f5\"\n",
        ));
        assert_eq!(
            spec(&out, "ritual", "ritual.start"),
            Some(ChordSpec::One("f6".into()))
        );
        assert_eq!(
            warnings.iter().filter(|w| w.contains("is ignored")).count(),
            1,
            "{warnings:?}"
        );
    }

    #[test]
    fn new_recast_spelling_wins_over_old() {
        let (out, warnings) = normalize(&file(
            "[repeater]\n\"repeater.send\" = \"f5\"\n[recast]\n\"recast.cast\" = \"f6\"\n",
        ));
        assert_eq!(
            spec(&out, "recast", "recast.cast"),
            Some(ChordSpec::One("f6".into()))
        );
        assert_eq!(
            warnings.iter().filter(|w| w.contains("is ignored")).count(),
            1,
            "{warnings:?}"
        );
    }

    #[test]
    fn current_names_pass_through_silently() {
        let f = file("[transmuter]\n\"transmuter.clear\" = \"alt+c\"\n");
        let (out, warnings) = normalize(&f);
        assert_eq!(out, f);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn new_spelling_wins_over_old_in_any_order() {
        let (out, warnings) = normalize(&file(
            "[decoder]\n\"decoder.clear\" = \"alt+c\"\n\"transmuter.hash\" = \"alt+1\"\n\
             [transmuter]\n\"transmuter.clear\" = \"alt+x\"\n\"decoder.hash\" = \"alt+2\"\n",
        ));
        assert_eq!(
            spec(&out, "transmuter", "transmuter.clear"),
            Some(ChordSpec::One("alt+x".into()))
        );
        // `[decoder] transmuter.hash` and `[transmuter] decoder.hash` are
        // both one legacy part: the first in sorted order wins.
        assert_eq!(
            spec(&out, "transmuter", "transmuter.hash"),
            Some(ChordSpec::One("alt+1".into()))
        );
        assert_eq!(
            warnings.iter().filter(|w| w.contains("is ignored")).count(),
            2,
            "{warnings:?}"
        );
    }

    /// The compare tool's old names (`[comparer]`, `comparer.*`) read as
    /// Scry's, without a deprecation warning.
    #[test]
    fn comparer_names_read_as_scry_silently() {
        let (out, warnings) = normalize(&file(
            "[comparer]\n\"comparer.words\" = \"f5\"\n\"comparer.next_diff\" = \"f6\"\n\
             [global]\n\"comparer.send_to\" = \"f9\"\n\"comparer.send_response_to\" = \"f10\"\n",
        ));
        assert_eq!(
            spec(&out, "scry", "scry.words"),
            Some(ChordSpec::One("f5".into()))
        );
        assert_eq!(
            spec(&out, "scry", "scry.next_diff"),
            Some(ChordSpec::One("f6".into()))
        );
        assert_eq!(
            spec(&out, "global", "scry.send_to"),
            Some(ChordSpec::One("f9".into()))
        );
        assert_eq!(
            spec(&out, "global", "scry.send_response_to"),
            Some(ChordSpec::One("f10".into()))
        );
        assert!(!out.0.contains_key("comparer"));
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(legacy_context("comparer"), Some(Context::Scry));
        for cmd in crate::action::ScryCmd::all() {
            let new = Action::Scry(cmd).id();
            let old = new.replacen("scry.", "comparer.", 1);
            assert_eq!(legacy_id(&old).as_deref(), Some(new), "{old}");
        }
    }

    /// The new spelling wins over `[comparer]`; that one conflict is said.
    #[test]
    fn new_scry_spelling_wins_over_comparer() {
        let (out, warnings) = normalize(&file(
            "[comparer]\n\"comparer.words\" = \"f5\"\n\"comparer.bytes\" = \"f7\"\n\
             [scry]\n\"scry.words\" = \"f6\"\n",
        ));
        assert_eq!(
            spec(&out, "scry", "scry.words"),
            Some(ChordSpec::One("f6".into()))
        );
        assert_eq!(
            spec(&out, "scry", "scry.bytes"),
            Some(ChordSpec::One("f7".into()))
        );
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("is ignored"), "{warnings:?}");
    }

    /// The Scry overlay's keys were `[scry]` / `scry.*` before the tool
    /// took those names: the ids only the overlay had still bind it, from
    /// its old table, silently. The three ids the tool has too are the
    /// tool's.
    #[test]
    fn old_overlay_ids_under_scry_move_to_the_overlay() {
        let (out, warnings) = normalize(&file(
            "[scry]\n\"scry.mode\" = \"m\"\n\"scry.decoded\" = \"r\"\n\
             \"scry.part\" = \"p\"\n\"scry.to_comparer\" = \"t\"\n\"scry.next_diff\" = \"j\"\n",
        ));
        for (id, chord) in [
            ("scry_overlay.mode", "m"),
            ("scry_overlay.decoded", "r"),
            ("scry_overlay.part", "p"),
            ("scry_overlay.to_tab", "t"),
        ] {
            assert_eq!(
                spec(&out, "scry_overlay", id),
                Some(ChordSpec::One(chord.into())),
                "{id}"
            );
            assert_eq!(spec(&out, "scry", id), None, "{id}");
        }
        assert_eq!(
            spec(&out, "scry", "scry.next_diff"),
            Some(ChordSpec::One("j".into()))
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(
            moved_context("scry", "scry.part"),
            Some(Context::ScryOverlay)
        );
        assert_eq!(moved_context("global", "scry.part"), None);
        assert_eq!(moved_context("scry", "scry.words"), None);
        // The current spelling wins over the old one.
        let (out, warnings) = normalize(&file(
            "[scry]\n\"scry.part\" = \"p\"\n[scry_overlay]\n\"scry_overlay.part\" = \"q\"\n",
        ));
        assert_eq!(
            spec(&out, "scry_overlay", "scry_overlay.part"),
            Some(ChordSpec::One("q".into()))
        );
        assert_eq!(warnings.len(), 1, "{warnings:?}");
    }

    #[test]
    fn unknown_legacy_ids_keep_their_spelling() {
        let (out, warnings) = normalize(&file("[global]\n\"decoder.nope\" = \"f9\"\n"));
        assert!(spec(&out, "global", "decoder.nope").is_some());
        assert!(warnings.is_empty(), "{warnings:?}");
    }
}
