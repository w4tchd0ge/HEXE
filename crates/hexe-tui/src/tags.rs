//! Tags in the UI (TAGS, `docs/ux/proxy-history.md` §20): the actions, what
//! a tool says it would tag, how a row's tags read in a few cells, and the
//! suggestions of a tag field.
//!
//! There is one way to set a tag, whatever carries it: the tags dialog
//! ([`crate::entity_edit`]) opens on Traffic's rows, on a Recast attempt
//! and on a Map entity alike, and its field is the same [`Suggest`] over
//! the project's one list of names.

use std::sync::Arc;

use hexe_core::history::HistoryId;
use hexe_core::tag::MAX_SUGGESTIONS;

use crate::action::Category;

/// The tag actions. No default chord: `docs/ux/keybindings.md` §3.11.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TagCmd {
    /// Tag what is selected: Traffic's row or marked rows, the open
    /// exchange, a Recast attempt, a Map entity.
    Edit,
    /// Every tag of the project: show its requests, rename, delete.
    List,
    /// Rename a tag everywhere (`None`: the one the filter names, else the
    /// list opens).
    Rename(Option<Arc<str>>),
    /// Take a tag off everything, after a question (`None`: as above).
    Delete(Option<Arc<str>>),
    /// Show every request that carries this tag, in Traffic › all.
    Show(Arc<str>),
    /// The left bar's row: only this tag's requests; again, all of them.
    Pick(Arc<str>),
}

impl TagCmd {
    /// The bindable ones, in palette order.
    pub const ALL: [Self; 4] = [
        Self::Edit,
        Self::List,
        Self::Rename(None),
        Self::Delete(None),
    ];

    /// Keymap id, title and category.
    pub fn meta(&self) -> (&'static str, &'static str, Category) {
        let (id, title) = match self {
            Self::Edit => ("tag.edit", "Tag…"),
            Self::List => ("tag.list", "Tags of this project…"),
            Self::Rename(_) => ("tag.rename", "Rename a tag…"),
            Self::Delete(_) => ("tag.delete", "Delete a tag…"),
            Self::Show(_) => ("tag.show", "Show what carries this tag"),
            Self::Pick(_) => ("tag.pick", "Only what carries this tag"),
        };
        (id, title, Category::Navigation)
    }
}

/// What a tool would tag now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagTarget {
    /// The history rows.
    pub ids: Vec<HistoryId>,
    /// What they are, for the dialog's title (raw).
    pub title: String,
}

impl TagTarget {
    /// One row.
    pub fn row(r: &hexe_core::history::HistorySummary) -> Self {
        let path = r.url.split('?').next().unwrap_or_default();
        Self {
            ids: vec![r.id],
            title: format!("{} {} {path}", r.id, r.method),
        }
    }

    /// Several rows.
    pub fn rows(ids: Vec<HistoryId>) -> Self {
        let title = match ids.len() {
            1 => "1 request".to_owned(),
            n => format!("{n} requests"),
        };
        Self { ids, title }
    }
}

/// `#pdf generator +1`: a row's tags in at most `cells` cells; empty
/// without tags or without room for a few letters of one.
pub fn brief(tags: &[String], cells: u16) -> String {
    let Some(first) = tags.first() else {
        return String::new();
    };
    let more = match tags.len() - 1 {
        0 => String::new(),
        n => format!(" +{n}"),
    };
    let room = cells
        .saturating_sub(crate::ui::width(&more))
        .saturating_sub(1);
    if room < 3 {
        return String::new();
    }
    let name = crate::ui::escape::escaped_text(first);
    format!("#{}{more}", crate::ui::ellipsize(&name, room).trim_end())
}

/// The suggestions of a tag field: names used before, the most recent
/// first, narrowed by what is typed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Suggest {
    /// The project's names, most recent first.
    pub names: Vec<String>,
    /// The highlighted suggestion.
    pub pick: Option<usize>,
}

impl Suggest {
    /// What to offer for `typed` where `have` is set already.
    pub fn list(&self, typed: &str, have: &[String]) -> Vec<&str> {
        hexe_core::tag::suggest(&self.names, last_part(typed), have)
    }

    /// Rows to keep for the list, so the box stands still while typing.
    pub fn rows(&self, have: &[String]) -> usize {
        let new = self.names.iter().filter(|n| !have.contains(n));
        new.take(MAX_SUGGESTIONS).count()
    }

    /// `↓` / `↑` in the field: false when the key is not the list's (no
    /// suggestion that way).
    pub fn step(&mut self, down: bool, typed: &str, have: &[String]) -> bool {
        let n = self.list(typed, have).len();
        let to = match (self.pick, down) {
            _ if n == 0 => return false,
            (None, true) => Some(0),
            (None, false) => return false,
            (Some(i), true) => Some((i + 1).min(n - 1)),
            (Some(i), false) => i.checked_sub(1),
        };
        self.pick = to;
        true
    }

    /// The highlighted name.
    pub fn picked(&self, typed: &str, have: &[String]) -> Option<String> {
        let i = self.pick?;
        self.list(typed, have).get(i).map(|n| (*n).to_owned())
    }

    /// `Tab` on something typed: the field's text with the highlighted (else
    /// the first) suggestion in place of what was typed of it.
    pub fn complete(&self, typed: &str, have: &[String]) -> Option<String> {
        let part = last_part(typed);
        if part.trim().is_empty() {
            return None;
        }
        let name = (*self.list(typed, have).get(self.pick.unwrap_or(0))?).to_owned();
        let head = typed.strip_suffix(part).unwrap_or_default();
        let gap = if head.is_empty() { "" } else { " " };
        Some(format!("{head}{gap}{name}"))
    }
}

/// The tag being typed: what follows the last comma.
fn last_part(typed: &str) -> &str {
    typed.rsplit(',').next().unwrap_or(typed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn tags_read_in_the_cells_there_are() {
        let two = names(&["idor", "pdf generator"]);
        assert_eq!(brief(&two, 40), "#idor +1");
        assert_eq!(brief(&two[1..], 40), "#pdf generator");
        assert_eq!(brief(&two[1..], 8), "#pdf ge…");
        assert_eq!(brief(&two[1..], 3), "");
        assert_eq!(brief(&[], 40), "");
        // A tag stored by something else cannot reorder the line.
        assert_eq!(brief(&names(&["a\u{202e}b"]), 40), "#a\\u{202e}b");
    }

    #[test]
    fn arrows_walk_the_suggestions_and_tab_completes() {
        let mut s = Suggest {
            names: names(&["pdf generator", "login", "pdf upload"]),
            pick: None,
        };
        assert_eq!(s.list("pd", &[]), ["pdf generator", "pdf upload"]);
        assert!(
            !s.step(false, "pd", &[]),
            "up from the field is not its key"
        );
        assert!(s.step(true, "pd", &[]) && s.step(true, "pd", &[]) && s.step(true, "pd", &[]));
        assert_eq!(s.picked("pd", &[]).as_deref(), Some("pdf upload"));
        assert!(s.step(false, "pd", &[]) && s.step(false, "pd", &[]));
        assert_eq!(s.picked("pd", &[]), None);
        assert_eq!(s.complete("pd", &[]).as_deref(), Some("pdf generator"));
        assert_eq!(
            s.complete("idor, pd", &[]).as_deref(),
            Some("idor, pdf generator")
        );
        assert_eq!(s.complete("  ", &[]), None);
        assert_eq!(s.complete("zz", &[]), None);
        assert_eq!(s.rows(&names(&["login"])), 2);
    }
}
