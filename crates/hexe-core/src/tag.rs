//! What a tag is, wherever it is set (TAGS): an exchange in history, or a
//! host, service, endpoint or param on the Map.
//!
//! There is one grammar and one list of names for both. A tag is the
//! user's free text on one line: folded to lower case (so `Prod` and `prod`
//! are one tag), runs of white space made one space, a typed `#` in front
//! dropped, 1 to [`MAX_CHARS`] characters. A comma ends a tag (`a, b` typed
//! is two), and control or invisible characters are refused, so a name on
//! screen is the name that is stored.
//!
//! Where the tags of an exchange are kept: [`crate::history::tags`]. Those
//! of a Map entity: [`crate::graph::world::components::Tags`].

/// Longest tag, in characters. At four bytes each it fits the 256 bytes
/// the Map's store has always allowed.
pub const MAX_CHARS: usize = 64;

/// Suggestions a tag field shows at most.
pub const MAX_SUGGESTIONS: usize = 5;

/// Why a tag cannot be set. The text is the field's hint line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TagError {
    /// Empty, or longer than [`MAX_CHARS`].
    #[error("A tag is 1 to 64 characters")]
    Length,
    /// A comma, a control character or an invisible one.
    #[error("A tag holds no comma, control or invisible character")]
    Charset,
    /// It is already set (compared after folding).
    #[error("Tag already set")]
    Duplicate,
    /// A Map entity carries as many as it may.
    #[error("256 tags is the limit")]
    Full,
    /// An exchange carries [`crate::history::tags::MAX_PER_ENTRY`] tags.
    #[error("32 tags is the limit for one request")]
    EntryFull,
    /// The project has [`crate::history::tags::MAX_NAMES`] tags in use.
    #[error("4096 different tags is the limit for a project")]
    TooMany,
}

/// `raw` as it is stored, or why it is no tag.
pub fn normalise(raw: &str) -> Result<String, TagError> {
    let raw = raw.trim();
    let raw = raw.strip_prefix('#').unwrap_or(raw);
    if raw.chars().any(|c| c == ',' || (hidden(c) && c != '\t')) {
        return Err(TagError::Charset);
    }
    let words: Vec<&str> = raw.split_whitespace().collect();
    let tag = words.join(" ").to_lowercase();
    if tag.is_empty() || tag.chars().count() > MAX_CHARS {
        return Err(TagError::Length);
    }
    Ok(tag)
}

/// True for a character that is not drawn as itself: a control, or one that
/// hides or reorders text (bidi marks, zero-width marks, tag characters).
fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(
            u32::from(c),
            0x00AD
                | 0x034F
                | 0x061C
                | 0x115F..=0x1160
                | 0x180B..=0x180E
                | 0x200B..=0x200F
                | 0x2028..=0x202E
                | 0x2060..=0x206F
                | 0x3164
                | 0xFE00..=0xFE0F
                | 0xFEFF
                | 0xFFA0
                | 0xFFF9..=0xFFFB
                | 0xE0000..=0xE0FFF
        )
}

/// True when `tag` is stored as [`normalise`] would write it.
pub fn is_valid(tag: &str) -> bool {
    normalise(tag).is_ok_and(|t| t == tag)
}

/// The names to offer for what is `typed`, best first: those that start
/// with it, then those with a word that does, then those that hold it, each
/// group in the order of `names` (most recently used first). Names in
/// `have` are left out, and so is the typed text itself.
pub fn suggest<'a>(names: &'a [String], typed: &str, have: &[String]) -> Vec<&'a str> {
    let want = typed.trim().trim_start_matches('#').to_lowercase();
    let want = want.split_whitespace().collect::<Vec<_>>().join(" ");
    let rank = |name: &str| {
        if name.starts_with(&want) {
            Some(0)
        } else if name
            .split([' ', '-', '_', '.', ':', '/'])
            .any(|w| w.starts_with(&want))
        {
            Some(1)
        } else {
            name.contains(&want).then_some(2)
        }
    };
    let mut hits: Vec<(u8, &str)> = names
        .iter()
        .filter(|n| **n != want && !have.contains(n))
        .filter_map(|n| rank(n).map(|r| (r, n.as_str())))
        .collect();
    // Stable: the recent one stays ahead within its group.
    hits.sort_by_key(|(r, _)| *r);
    hits.truncate(MAX_SUGGESTIONS);
    hits.into_iter().map(|(_, n)| n).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn a_tag_is_free_text_on_one_line() {
        for (typed, stored) in [
            ("pdf generator", "pdf generator"),
            ("  PDF \t Generator ", "pdf generator"),
            ("#idor", "idor"),
            ("23", "23"),
            ("ünï cödé", "ünï cödé"),
            ("a/b?c=\"d\"", "a/b?c=\"d\""),
        ] {
            assert_eq!(normalise(typed).as_deref(), Ok(stored), "{typed:?}");
        }
        for empty in ["", "  ", "#", "# "] {
            assert_eq!(normalise(empty), Err(TagError::Length), "{empty:?}");
        }
        assert_eq!(normalise(&"a".repeat(64)).map(|t| t.len()), Ok(64));
        assert_eq!(normalise(&"a".repeat(65)), Err(TagError::Length));
        for bad in [
            "a,b",
            "a\nb",
            "a\u{1b}[31m",
            "a\u{202e}b",
            "a\u{200b}b",
            "a\0",
        ] {
            assert_eq!(normalise(bad), Err(TagError::Charset), "{bad:?}");
        }
        assert!(is_valid("pdf generator") && !is_valid("PDF") && !is_valid("a  b"));
    }

    #[test]
    fn suggestions_put_the_start_of_a_name_first_and_keep_the_recent_order() {
        let names: Vec<String> = ["login pdf", "xpdf", "pdf upload", "pdf generator", "idor"]
            .map(str::to_owned)
            .to_vec();
        assert_eq!(
            suggest(&names, "PDF", &[]),
            ["pdf upload", "pdf generator", "login pdf", "xpdf"]
        );
        assert_eq!(suggest(&names, "", &[]).len(), MAX_SUGGESTIONS);
        assert_eq!(suggest(&names, "", &[]).first(), Some(&"login pdf"));
        assert_eq!(suggest(&names, "pdf g", &[]), ["pdf generator"]);
        let have = ["pdf generator".to_owned()];
        assert!(suggest(&names, "pdf g", &have).is_empty());
        assert!(suggest(&names, "idor", &[]).is_empty(), "typed in full");
    }

    proptest! {
        #[test]
        fn normalising_is_stable_and_bounded(raw in "\\PC{0,90}|.{0,90}") {
            if let Ok(tag) = normalise(&raw) {
                prop_assert!(tag.len() <= crate::graph::world::components::MAX_TAG_LEN);
                prop_assert!(tag.chars().count() <= MAX_CHARS);
                prop_assert!(!tag.chars().any(hidden));
                prop_assert_eq!(tag.trim(), tag.as_str());
            }
        }
    }
}
