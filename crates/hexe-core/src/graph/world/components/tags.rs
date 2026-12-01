//! User tags. Saved with the project (design 9).

use std::collections::BTreeSet;

use crate::graph::world::component::Component;
use crate::graph::world::persist::Persistent;
use crate::graph::world::systems::Registry;

/// Most tags a [`Tags`] keeps.
pub const MAX_TAGS: usize = 256;
/// Longest tag a stored [`Tags`] row may carry, in bytes.
pub const MAX_TAG_LEN: usize = 256;

/// User tags. Persisted (design 9).
///
/// A `set` replaces the set (an edit names the whole set it wants, so a tag
/// can be taken off); an entity merge ([`Component::absorb`]) is a union, so
/// neither entity's tags are lost.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Tags {
    /// The tags, sorted.
    pub tags: BTreeSet<String>,
}

impl Persistent for Tags {
    const VERSION: u32 = 1;

    fn check(&self) -> Result<(), &'static str> {
        if self.tags.len() > MAX_TAGS {
            return Err("too many tags");
        }
        if self.tags.iter().any(|tag| tag.len() > MAX_TAG_LEN) {
            return Err("a tag is too long");
        }
        Ok(())
    }

    fn normalise(&mut self) {
        // Spec P5, question 6 = `fold`: tags are stored lower case, so a
        // typed `Prod` and `prod` are one tag.
        let folded: BTreeSet<String> = std::mem::take(&mut self.tags)
            .into_iter()
            .map(|tag| tag.to_lowercase())
            .filter(|tag| tag.len() <= MAX_TAG_LEN)
            .collect();
        self.tags = folded;
        while self.tags.len() > MAX_TAGS {
            self.tags.pop_last();
        }
    }
}

/// Longest tag a user or plugin may set (spec P5b: 1 to 32 characters).
pub const MAX_NEW_TAG_LEN: usize = 32;

/// Why a tag cannot be set. The text is the dialog's hint line (spec P5b).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TagError {
    /// Empty, or longer than [`MAX_NEW_TAG_LEN`].
    #[error("A tag is 1 to 32 characters")]
    Length,
    /// The first character is not a letter.
    #[error("A tag starts with a letter")]
    Start,
    /// A character outside `a-z 0-9 - _ . :`.
    #[error("A tag holds only a-z 0-9 - _ . :")]
    Charset,
    /// The entity already carries it (compared after folding).
    #[error("Tag already set")]
    Duplicate,
    /// The entity carries [`MAX_TAGS`] tags.
    #[error("256 tags is the limit")]
    Full,
}

impl Tags {
    /// A tag as it is stored: folded to lower case, then checked against
    /// the tag grammar (a letter, then `a-z 0-9 - _ . :`, 1 to 32 chars).
    pub fn normalise_tag(raw: &str) -> Result<String, TagError> {
        let tag = raw.trim().to_lowercase();
        if tag.is_empty() || tag.chars().count() > MAX_NEW_TAG_LEN {
            return Err(TagError::Length);
        }
        match tag.chars().next() {
            Some(c) if c.is_ascii_lowercase() => {}
            // QA-EG5b-6: `émoji` starts with a letter; what it breaks is
            // the charset (only a-z), so that is the reason given.
            Some(c) if c.is_alphabetic() => return Err(TagError::Charset),
            _ => return Err(TagError::Start),
        }
        if !tag
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_.:".contains(c))
        {
            return Err(TagError::Charset);
        }
        Ok(tag)
    }

    /// True when `tag` (as stored) follows the tag grammar; a tag that does
    /// not (a plugin's) is shown escaped and can only be removed.
    pub fn is_valid(tag: &str) -> bool {
        Self::normalise_tag(tag).is_ok_and(|t| t == tag)
    }

    /// The set with `raw` added (the set path an edit uses: folded and
    /// checked; nothing changes on an error).
    pub fn with(&self, raw: &str) -> Result<Self, TagError> {
        let tag = Self::normalise_tag(raw)?;
        if self.tags.contains(&tag) {
            return Err(TagError::Duplicate);
        }
        if self.tags.len() >= MAX_TAGS {
            return Err(TagError::Full);
        }
        let mut out = self.clone();
        out.tags.insert(tag);
        Ok(out)
    }

    /// The set without `tag` (compared as stored, so a plugin's tag that
    /// breaks the grammar can be taken off too); `None` when it is not set.
    pub fn without(&self, tag: &str) -> Option<Self> {
        if !self.tags.contains(tag) {
            return None;
        }
        let mut out = self.clone();
        out.tags.remove(tag);
        Some(out)
    }

    /// A set from typed tags: each folded and checked; a bad one is
    /// dropped, and at most [`MAX_TAGS`] are kept.
    pub fn from_typed<'a>(raw: impl IntoIterator<Item = &'a str>) -> Self {
        let mut out = Self::default();
        for tag in raw {
            if let Ok(next) = out.with(tag) {
                out = next;
            }
        }
        out
    }
}

impl Component for Tags {
    const NAME: &'static str = "tags";

    fn absorb(&mut self, other: Self) {
        for tag in other.tags {
            if self.tags.len() >= MAX_TAGS {
                break;
            }
            self.tags.insert(tag);
        }
    }
}

/// Registers [`Tags`] as persistent.
pub(super) fn register(r: &mut Registry) {
    r.persistent::<Tags>().titled("Tags");
}

#[cfg(test)]
mod fold_tests {
    use super::*;

    #[test]
    fn tags_fold_to_lower_case_and_follow_the_grammar() {
        assert_eq!(Tags::normalise_tag("Prod").as_deref(), Ok("prod"));
        assert_eq!(Tags::normalise_tag("login-flow.v2:x_y").as_deref(), Ok("login-flow.v2:x_y"));
        assert_eq!(Tags::normalise_tag(""), Err(TagError::Length));
        assert_eq!(Tags::normalise_tag(&"a".repeat(33)), Err(TagError::Length));
        assert_eq!(Tags::normalise_tag("23"), Err(TagError::Start));
        assert_eq!(Tags::normalise_tag("has space"), Err(TagError::Charset));
        assert_eq!(Tags::normalise_tag("ünï"), Err(TagError::Charset));
        assert_eq!(Tags::normalise_tag("émoji"), Err(TagError::Charset));
        assert_eq!(Tags::normalise_tag("-x"), Err(TagError::Start));
        let set = Tags::from_typed(["Prod", "prod", "bad tag", "ok"]);
        assert_eq!(set.tags.iter().map(String::as_str).collect::<Vec<_>>(), ["ok", "prod"]);
        assert_eq!(set.with("PROD"), Err(TagError::Duplicate));
        let mut full = Tags::default();
        for i in 0..MAX_TAGS {
            full = full.with(&format!("t{i}")).unwrap();
        }
        assert_eq!(full.with("one-more"), Err(TagError::Full));
        assert!(Tags::is_valid("prod") && !Tags::is_valid("Prod"));
    }

    #[test]
    fn saving_folds_and_keeps_the_caps() {
        let mut t = Tags {
            tags: ["Prod", "prod", "Login"].iter().map(|s| (*s).to_owned()).collect(),
        };
        t.normalise();
        assert_eq!(t.tags.iter().map(String::as_str).collect::<Vec<_>>(), ["login", "prod"]);
    }
}

