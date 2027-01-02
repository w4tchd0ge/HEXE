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

pub use crate::tag::TagError;

impl Tags {
    /// A tag as it is stored ([`crate::tag::normalise`]: the one grammar of
    /// the Map's and the exchanges' tags).
    pub fn normalise_tag(raw: &str) -> Result<String, TagError> {
        crate::tag::normalise(raw)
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
        let set = Tags::from_typed(["Prod", "prod", "bad,tag", "ok"]);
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

