//! A user's note on an entity. Saved with the project (design 9).

use crate::graph::world::component::Component;
use crate::graph::world::persist::Persistent;
use crate::graph::world::systems::Registry;

/// Longest [`Note`] text, in bytes.
pub const MAX_NOTE_BYTES: usize = 16 * 1024;

/// A user's free-text note on an entity. Persisted (design 9). User text
/// only: nothing from the keychain is ever written here.
///
/// A `set` replaces the text (an edit). An entity merge
/// ([`Component::absorb`]: two noted entities turn out to be one, or two
/// stored rows name one entity) keeps both texts: the other text is
/// appended on its own line unless this note already contains it.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Note {
    /// The note, at most [`MAX_NOTE_BYTES`].
    pub text: String,
}

/// Why a typed note cannot be saved (spec P5b: the dialog's hint line).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NoteError {
    /// Longer than [`MAX_NOTE_BYTES`] by this many bytes.
    #[error("{over} bytes over the limit")]
    TooLong {
        /// Bytes past the cap.
        over: usize,
    },
}

impl Note {
    /// Checks a typed note against the cap. A typed note is refused, never
    /// cut, so the user's text is not lost.
    pub fn check_text(text: &str) -> Result<(), NoteError> {
        match text.len().checked_sub(MAX_NOTE_BYTES) {
            Some(over) if over > 0 => Err(NoteError::TooLong { over }),
            _ => Ok(()),
        }
    }

    /// A note, cut to [`MAX_NOTE_BYTES`] on a character boundary.
    pub fn new(text: &str) -> Self {
        let mut note = Self {
            text: text.to_owned(),
        };
        note.clamp();
        note
    }

    /// Cuts the text to the cap on a character boundary.
    fn clamp(&mut self) {
        if self.text.len() > MAX_NOTE_BYTES {
            let mut cut = MAX_NOTE_BYTES;
            while cut > 0 && !self.text.is_char_boundary(cut) {
                cut -= 1;
            }
            self.text.truncate(cut);
        }
    }
}

impl Component for Note {
    const NAME: &'static str = "note";

    fn absorb(&mut self, other: Self) {
        if other.text.is_empty() || self.text.contains(&other.text) {
            return;
        }
        if !self.text.is_empty() {
            self.text.push('\n');
        }
        self.text.push_str(&other.text);
        self.clamp();
    }
}

impl Persistent for Note {
    const VERSION: u32 = 1;

    fn check(&self) -> Result<(), &'static str> {
        if self.text.len() > MAX_NOTE_BYTES {
            return Err("the note is too long");
        }
        Ok(())
    }

    fn normalise(&mut self) {
        self.clamp();
    }
}

/// Registers [`Note`] as persistent.
pub(super) fn register(r: &mut Registry) {
    r.persistent::<Note>().titled("Note");
}
