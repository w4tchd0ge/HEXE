//! Text in the tree and who wrote it (`docs/arch/semantic-tree.md` §12).
//!
//! Every string a node carries is a [`TreeText`] with an [`Origin`]. Labels
//! of HEXE's own chrome are [`Origin::Hexe`]; anything a target wrote
//! (bodies, headers, URLs, reflected values) is [`Origin::Target`]; plugin
//! strings are [`Origin::Plugin`]. Untrusted text goes in a node's value or
//! description, never into a HEXE label.

use serde::{Deserialize, Serialize};

/// Most bytes a node's value or description keeps (§12, O8): bodies are
/// summarised, never carried whole.
pub const MAX_TEXT_BYTES: usize = 4096;

/// Who wrote a text.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// HEXE's own chrome.
    #[default]
    Hexe,
    /// A plugin, by id.
    Plugin(String),
    /// The target (traffic, tool output, anything remote).
    Target,
}

/// A string and its origin.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct TreeText {
    /// The text, as written.
    pub text: String,
    /// Who wrote it.
    #[serde(default)]
    pub origin: Origin,
}

impl TreeText {
    /// HEXE's own text.
    pub fn hexe(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            origin: Origin::Hexe,
        }
    }

    /// Text a target wrote.
    pub fn target(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            origin: Origin::Target,
        }
    }

    /// Text plugin `plugin` wrote.
    pub fn plugin(plugin: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            origin: Origin::Plugin(plugin.into()),
        }
    }

    /// True unless HEXE wrote it.
    pub fn is_untrusted(&self) -> bool {
        self.origin != Origin::Hexe
    }

    /// Cuts the text to at most `max` bytes on a character boundary, ending
    /// in `…` when cut. Returns whether it cut.
    pub fn cap(&mut self, max: usize) -> bool {
        if self.text.len() <= max {
            return false;
        }
        const ELLIPSIS: &str = "…";
        let mut end = max.saturating_sub(ELLIPSIS.len());
        while !self.text.is_char_boundary(end) {
            end -= 1;
        }
        self.text.truncate(end);
        if max >= ELLIPSIS.len() {
            self.text.push_str(ELLIPSIS);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn origins_say_who_wrote_it() {
        assert!(!TreeText::hexe("Cast").is_untrusted());
        assert!(TreeText::target("x").is_untrusted());
        assert!(TreeText::plugin("p", "x").is_untrusted());
    }

    #[test]
    fn cap_keeps_short_text_and_cuts_on_a_boundary() {
        let mut t = TreeText::target("abc");
        assert!(!t.cap(3));
        assert_eq!(t.text, "abc");
        let mut t = TreeText::target("ééééé");
        assert!(t.cap(6));
        assert_eq!(t.text, "é…");
    }

    proptest! {
        #[test]
        fn cap_never_exceeds_and_never_panics(s in any::<String>(), max in 0usize..64) {
            let mut t = TreeText::target(s);
            t.cap(max);
            prop_assert!(t.text.len() <= max);
        }
    }
}
