//! Preserving the raw bytes of a non-UTF-8 bracketed paste (QA-64).
//!
//! A bracketed paste reaches the app as a `crossterm` [`Event::Paste`], whose
//! payload is a `String` — so [`crate::terminal::decode`] must lossily decode
//! the pasted bytes, turning every invalid-UTF-8 byte into U+FFFD. Most of
//! hexe works on text and does not care, but the message editor (and the
//! Transmuter built on it) is byte-exact: it shows non-UTF-8 bytes as `\xNN`,
//! and raw bytes are authoritative (CLAUDE.md rule 2). Pasting binary into the
//! Transmuter Input should keep the bytes, not replace them with `�`.
//!
//! Rather than widen `Action::Paste` (and every one of its consumers) to carry
//! bytes, the decoder stashes the *raw* bytes here, keyed by the exact lossy
//! `String` it hands to `Event::Paste`, whenever that paste was not valid
//! UTF-8. The editor's paste handler looks the bytes back up by that same
//! string and uses them; a text field that receives the lossy string instead
//! is unaffected (binary into a one-line text field is nonsensical anyway).
//!
//! The store is a tiny bounded FIFO: a paste is recovered by the focused
//! handler almost immediately, so at most a couple of entries are ever live;
//! the bound keeps a paste that is never recovered (it went somewhere that
//! does not look binary up) from lingering. Only non-UTF-8 pastes are stored,
//! so the common case allocates nothing here.

use std::collections::VecDeque;
use std::sync::Mutex;

/// Non-UTF-8 pastes kept at once. Pastes are recovered right away, so this is
/// only a leak guard, not a real queue depth.
const MAX_ENTRIES: usize = 8;

/// The raw bytes of recent non-UTF-8 pastes, keyed by the lossy `String` the
/// decoder emitted for each.
static RAW_PASTES: Mutex<VecDeque<(String, Vec<u8>)>> = Mutex::new(VecDeque::new());

/// Remembers the `raw` bytes of a non-UTF-8 paste under the `lossy` string the
/// decoder will deliver, so the editor can recover them (QA-64). A no-op (and
/// pointless) for a paste that was valid UTF-8, where `lossy.as_bytes()` is
/// already the exact bytes.
pub fn remember(lossy: &str, raw: Vec<u8>) {
    if lossy.as_bytes() == raw.as_slice() {
        return;
    }
    let mut store = RAW_PASTES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // Drop any stale entry for the same lossy text (a repeat paste) first.
    store.retain(|(k, _)| k != lossy);
    store.push_back((lossy.to_owned(), raw));
    while store.len() > MAX_ENTRIES {
        store.pop_front();
    }
}

/// Returns and forgets the raw bytes a non-UTF-8 paste delivered as `text`, if
/// any (QA-64). `None` for an ordinary paste, so the caller falls back to the
/// text's own bytes.
pub fn recover(text: &str) -> Option<Vec<u8>> {
    let mut store = RAW_PASTES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let i = store.iter().position(|(k, _)| k == text)?;
    store.remove(i).map(|(_, raw)| raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_utf8_bytes_round_trip_through_the_lossy_string() {
        let raw = b"ok\xff\xfe\x9bmore".to_vec();
        let lossy = String::from_utf8_lossy(&raw).into_owned();
        assert!(lossy.contains('\u{fffd}'), "sanity: lossy has U+FFFD");
        remember(&lossy, raw.clone());
        // Recovered once, exactly, then forgotten.
        assert_eq!(recover(&lossy), Some(raw));
        assert_eq!(recover(&lossy), None);
    }

    #[test]
    fn valid_utf8_is_not_stored() {
        let text = "plain ascii and ünïcode";
        remember(text, text.as_bytes().to_vec());
        assert_eq!(recover(text), None);
    }

    #[test]
    fn the_store_is_bounded() {
        for i in 0..(MAX_ENTRIES + 4) {
            let mut raw = format!("k{i}").into_bytes();
            raw.push(0xff);
            let lossy = String::from_utf8_lossy(&raw).into_owned();
            remember(&lossy, raw);
        }
        let store = RAW_PASTES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert!(store.len() <= MAX_ENTRIES, "{}", store.len());
    }
}
