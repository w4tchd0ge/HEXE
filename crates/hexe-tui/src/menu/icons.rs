//! Menu icons (playtest K6: "Context menus get small icons"; `[ui]
//! menu_icons`).
//!
//! A small, fixed set: one glyph per **verb**, never per action, so the same
//! mark means the same thing in every menu. Each is one cell wide, from the
//! arrow, geometric and mathematical blocks HEXE's other glyphs come from
//! (never an emoji, never double width), with a one-cell ASCII form for
//! `[ui] glyphs = "plain"`. They are drawn in one column left of the labels
//! (`ui::menu`), so labels stay aligned whether a row has an icon or not.
//!
//! An [`Item`](super::Item) gets its icon from its action
//! ([`for_action`]): the verb is read from the action's id, so a new action
//! named like its neighbours is marked like them with no table to keep. A
//! menu that wants another mark, or none, says so
//! ([`Item::icon`](super::Item::icon)).

use crate::action::Action;
use crate::shell::glyphs::{Glyph, Glyphs};

/// The verbs that have an icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MenuIcon {
    /// Copy to the clipboard.
    Copy,
    /// Paste from the clipboard.
    Paste,
    /// Send to another tool (Recast, Ritual, Scry, Transmuter, Findings).
    Send,
    /// Save, export or download.
    Save,
    /// Delete, remove, clear, drop or close.
    Delete,
    /// Filter or search.
    Filter,
    /// Open, show or go to.
    Open,
    /// Add to scope.
    ScopeInclude,
    /// Exclude from scope.
    ScopeExclude,
    /// Run, scan, cast or launch.
    Run,
}

impl MenuIcon {
    /// Every icon, in the order the docs list them.
    #[cfg(test)]
    pub const ALL: &'static [MenuIcon] = &[
        MenuIcon::Copy,
        MenuIcon::Paste,
        MenuIcon::Send,
        MenuIcon::Save,
        MenuIcon::Delete,
        MenuIcon::Filter,
        MenuIcon::Open,
        MenuIcon::ScopeInclude,
        MenuIcon::ScopeExclude,
        MenuIcon::Run,
    ];

    /// The glyph table entry that draws it.
    pub fn glyph(self) -> Glyph {
        match self {
            MenuIcon::Copy => Glyph::IconCopy,
            MenuIcon::Paste => Glyph::IconPaste,
            MenuIcon::Send => Glyph::IconSend,
            MenuIcon::Save => Glyph::IconSave,
            MenuIcon::Delete => Glyph::IconDelete,
            MenuIcon::Filter => Glyph::IconFilter,
            MenuIcon::Open => Glyph::IconOpen,
            MenuIcon::ScopeInclude => Glyph::ScopeIn,
            MenuIcon::ScopeExclude => Glyph::ScopeExcluded,
            MenuIcon::Run => Glyph::Running,
        }
    }

    /// The icon in `glyphs`: always one cell.
    pub fn symbol(self, glyphs: Glyphs) -> &'static str {
        glyphs.glyph(self.glyph())
    }
}

/// Cells the icon column takes: the glyph and a space.
pub const COLUMN: u16 = 2;

/// The icon of the verb `action` names, if it names one of the set.
///
/// Read from the action's id: the verb is the **first word of the id's
/// last segment** (`editor.copy`, `message.copy_url`, `recast.send_to`,
/// `target.scope.include_host`). Nothing else in the id counts, so a filter
/// chip (`history.filter.2xx`), a view switch (`target.show_scope`) or a
/// dialog (`app.project_open`) gets none: most rows have no icon. Carrier
/// actions whose id says nothing about the row (`mouse.*`, a plugin's
/// `plugin_view.run`, the insertion dropdown's rows) get none either.
pub fn for_action(action: &Action) -> Option<MenuIcon> {
    for_id(action.id())
}

/// [`for_action`] on an action id (or a submenu's label as an id).
pub fn for_id(id: &str) -> Option<MenuIcon> {
    if ["mouse.", "plugin_view.", "insertion."]
        .iter()
        .any(|ns| id.starts_with(ns))
    {
        return None;
    }
    let last = id.rsplit('.').next().unwrap_or(id);
    let mut words = last.split('_').filter(|w| !w.is_empty());
    let verb = words.next()?;
    let next = words.next();
    Some(match verb {
        "include" => MenuIcon::ScopeInclude,
        "exclude" => MenuIcon::ScopeExclude,
        "add" if next == Some("include") => MenuIcon::ScopeInclude,
        "add" if next == Some("exclude") => MenuIcon::ScopeExclude,
        "copy" | "yank" => MenuIcon::Copy,
        "paste" => MenuIcon::Paste,
        "send" => MenuIcon::Send,
        "save" | "export" | "download" => MenuIcon::Save,
        "delete" | "remove" | "clear" | "drop" | "cut" => MenuIcon::Delete,
        "filter" | "search" | "find" => MenuIcon::Filter,
        "scan" | "run" | "rerun" | "cast" | "launch" | "start" => MenuIcon::Run,
        "open" | "goto" | "reveal" => MenuIcon::Open,
        // `Show in Traffic` opens another place; `show_scope` is a view.
        "show" if next == Some("in") => MenuIcon::Open,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use unicode_width::UnicodeWidthStr;

    #[test]
    fn every_icon_is_one_cell_in_both_glyph_sets_and_ascii_when_plain() {
        let mut seen = std::collections::HashSet::new();
        for &i in MenuIcon::ALL {
            let u = i.symbol(Glyphs::Unicode);
            let p = i.symbol(Glyphs::Plain);
            assert_eq!(UnicodeWidthStr::width(u), 1, "{i:?} {u:?}");
            assert_eq!(u.chars().count(), 1, "{i:?} {u:?}");
            assert_eq!(p.len(), 1, "{i:?} {p:?}");
            assert!(p.is_ascii() && !p.trim().is_empty(), "{i:?} {p:?}");
            // No emoji: nothing above the BMP, no variation selector.
            assert!(u.chars().all(|c| (c as u32) < 0x1_0000 && c != '\u{fe0f}'));
            assert!(seen.insert(u), "{i:?} shares its glyph {u:?}");
        }
    }

    #[test]
    fn the_common_verbs_get_their_icon_from_the_action_id() {
        for (id, icon) in [
            ("editor.copy", Some(MenuIcon::Copy)),
            ("history.copy_url", Some(MenuIcon::Copy)),
            ("editor.paste", Some(MenuIcon::Paste)),
            ("editor.cut", Some(MenuIcon::Delete)),
            ("recast.send_to", Some(MenuIcon::Send)),
            ("history.send_to_recast", Some(MenuIcon::Send)),
            ("send_to", Some(MenuIcon::Send)),
            ("findings.export", Some(MenuIcon::Save)),
            ("history.delete", Some(MenuIcon::Delete)),
            ("history.filter.clear", Some(MenuIcon::Delete)),
            ("history.filter", Some(MenuIcon::Filter)),
            ("nav.search", Some(MenuIcon::Filter)),
            ("target.scope.include", Some(MenuIcon::ScopeInclude)),
            ("target.scope.exclude_host", Some(MenuIcon::ScopeExclude)),
            ("target.rule.add_exclude", Some(MenuIcon::ScopeExclude)),
            ("scanner.scan", Some(MenuIcon::Run)),
            ("recast.cast", Some(MenuIcon::Run)),
            ("target.urls.open", Some(MenuIcon::Open)),
            ("map.show_in_traffic", Some(MenuIcon::Open)),
            // Not verbs of the row: chips, view switches, dialogs, carriers.
            ("history.filter.2xx", None),
            ("target.show_scope", None),
            ("app.project_open", None),
            ("plugin_view.run", None),
            ("mouse.scan_params", None),
            ("insertion.open", None),
            ("editor.undo", None),
            ("view.raw", None),
            // Whole words only: `discard` is no `cast`, `reopen` no `open`.
            ("recast.discard", None),
            ("project.reopen", None),
        ] {
            assert_eq!(for_id(id), icon, "{id}");
        }
    }

    /// The real actions behind the verbs the playtest names.
    #[test]
    fn real_actions_are_marked() {
        assert_eq!(for_action(&Action::Copy), Some(MenuIcon::Copy));
        assert_eq!(
            for_action(&Action::Paste(String::new())),
            Some(MenuIcon::Paste)
        );
        assert_eq!(for_action(&Action::SendToRecast), Some(MenuIcon::Send));
        assert_eq!(for_action(&Action::SendToRitual), Some(MenuIcon::Send));
        assert_eq!(for_action(&Action::Undo), None);
    }
}
