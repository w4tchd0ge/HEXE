//! Terminal-control cleanup for tool output lines (L2).
//!
//! Tools written for a terminal redraw their progress in place: ffuf
//! writes `\r\x1b[2K:: Progress: [412/4614] …` with no newline, nxc
//! colours its output with SGR sequences. On a pipe those bytes are just
//! text. The runner treats `\r` as "the line starts over"
//! ([`LineBuf`]) and the jobs pipeline removes CSI sequences
//! ([`strip_csi`]) from the lines it shows. Everything else stays: the
//! output is untrusted, and whatever control bytes remain (OSC, a lone
//! `ESC`, `BEL`) are drawn through the TUI's escape model, never sent to
//! the terminal. The raw capture a parser reads is never touched.

use std::borrow::Cow;

/// The escape byte.
const ESC: u8 = 0x1b;

/// Length of the CSI sequence (`ESC [ params intermediates final`)
/// starting at `bytes[0]`, if one starts there and is complete.
fn csi_len(bytes: &[u8]) -> Option<usize> {
    if bytes.first() != Some(&ESC) || bytes.get(1) != Some(&b'[') {
        return None;
    }
    let mut i = 2;
    while bytes.get(i).is_some_and(|b| (0x30..=0x3f).contains(b)) {
        i += 1;
    }
    while bytes.get(i).is_some_and(|b| (0x20..=0x2f).contains(b)) {
        i += 1;
    }
    bytes
        .get(i)
        .is_some_and(|b| (0x40..=0x7e).contains(b))
        .then_some(i + 1)
}

/// `text` without its complete CSI sequences (colours, clear-line,
/// cursor moves). Incomplete ones and every other control byte stay, for
/// the escape model to show.
pub fn strip_csi(text: &str) -> Cow<'_, str> {
    let bytes = text.as_bytes();
    if !bytes.contains(&ESC) {
        return Cow::Borrowed(text);
    }
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        match csi_len(bytes.get(i..).unwrap_or_default()) {
            Some(n) => i += n,
            None => {
                out.push(b);
                i += 1;
            }
        }
    }
    // Only whole ASCII sequences were removed, so this stays UTF-8.
    Cow::Owned(String::from_utf8_lossy(&out).into_owned())
}

/// Whether `bytes` shows anything once its CSI sequences are gone (not
/// only spaces, tabs and control bytes).
pub fn has_visible(bytes: &[u8]) -> bool {
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        if let Some(n) = csi_len(bytes.get(i..).unwrap_or_default()) {
            i += n;
            continue;
        }
        if b > b' ' && b != 0x7f {
            return true;
        }
        i += 1;
    }
    false
}

/// The line being written, with `\r` as a carriage return: what follows
/// it overwrites the line. Only what a terminal would end up showing is
/// kept (the last segment with something visible), so a progress line
/// redrawn ten thousand times stays one segment long.
#[derive(Debug, Default)]
pub(crate) struct LineBuf {
    /// Bytes since the last `\r` or line start.
    cur: Vec<u8>,
    /// The last overwritten segment that showed something.
    prev: Vec<u8>,
    /// A `\r` overwrote something in this line.
    overwritten: bool,
}

impl LineBuf {
    /// Appends text without line breaks or carriage returns.
    pub(crate) fn extend(&mut self, piece: &[u8]) {
        self.cur.extend_from_slice(piece);
    }

    /// A carriage return: the next bytes start the line over.
    pub(crate) fn carriage_return(&mut self) {
        self.overwritten = true;
        if has_visible(&self.cur) {
            self.prev = std::mem::take(&mut self.cur);
        } else {
            self.cur.clear();
        }
    }

    /// Bytes held in the current segment.
    pub(crate) fn cur_len(&self) -> usize {
        self.cur.len()
    }

    /// The current segment.
    pub(crate) fn cur(&self) -> &[u8] {
        &self.cur
    }

    /// Splits off the current segment's head (a line over the cap): the
    /// head is returned, the rest stays.
    pub(crate) fn split_head(&mut self, at: usize) -> Vec<u8> {
        let tail = self.cur.split_off(at.min(self.cur.len()));
        self.prev.clear();
        std::mem::replace(&mut self.cur, tail)
    }

    /// Whether a `\r` overwrote part of the pending line.
    pub(crate) fn is_overwritten(&self) -> bool {
        self.overwritten
    }

    /// Whether nothing is pending.
    pub(crate) fn is_empty(&self) -> bool {
        self.cur.is_empty() && self.prev.is_empty()
    }

    /// What the line shows now.
    pub(crate) fn visible(&self) -> &[u8] {
        if has_visible(&self.cur) || self.prev.is_empty() {
            &self.cur
        } else {
            &self.prev
        }
    }

    /// Ends the line: returns what it shows and starts a new one.
    pub(crate) fn finish(&mut self) -> Vec<u8> {
        let out = self.visible().to_vec();
        *self = Self::default();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csi_sequences_go_other_escapes_stay() {
        assert_eq!(strip_csi("plain"), "plain");
        assert!(matches!(strip_csi("plain"), Cow::Borrowed(_)));
        assert_eq!(strip_csi("\x1b[2K:: Progress"), ":: Progress");
        assert_eq!(strip_csi("\x1b[1;31mred\x1b[0m ok"), "red ok");
        assert_eq!(strip_csi("a\x1b[?25lb"), "ab");
        // OSC 52, a lone ESC and an unfinished CSI are kept for the
        // escape model.
        assert_eq!(strip_csi("\x1b]52;c;eA==\x07"), "\x1b]52;c;eA==\x07");
        assert_eq!(strip_csi("end\x1b"), "end\x1b");
        assert_eq!(strip_csi("x\x1b[12"), "x\x1b[12");
        assert_eq!(strip_csi("x\x1b[1\u{e9}"), "x\x1b[1\u{e9}");
        assert_eq!(strip_csi("é\x1b[0mü"), "éü");
    }

    #[test]
    fn visible_ignores_csi_and_blanks() {
        assert!(!has_visible(b""));
        assert!(!has_visible(b"\x1b[2K"));
        assert!(!has_visible(b" \t\x1b[0m "));
        assert!(has_visible(b"\x1b[2Kx"));
        assert!(has_visible("é".as_bytes()));
    }

    #[test]
    fn carriage_returns_overwrite_the_line() {
        let mut l = LineBuf::default();
        // ffuf: `\r\x1b[2K` before each redraw.
        l.carriage_return();
        l.extend(b"\x1b[2K:: Progress: [1/9]");
        l.carriage_return();
        l.extend(b"\x1b[2K:: Progress: [2/9]");
        assert!(l.is_overwritten());
        assert_eq!(l.visible(), b"\x1b[2K:: Progress: [2/9]");
        // The QA fake: the `\r` after each redraw.
        let mut l = LineBuf::default();
        l.extend(b"\x1b[2K:: Progress: [1/9]");
        l.carriage_return();
        assert_eq!(l.visible(), b"\x1b[2K:: Progress: [1/9]");
        l.extend(b"\x1b[2K");
        assert_eq!(l.visible(), b"\x1b[2K:: Progress: [1/9]");
        l.extend(b":: Progress: [2/9]");
        assert_eq!(l.finish(), b"\x1b[2K:: Progress: [2/9]");
        assert!(l.is_empty() && !l.is_overwritten());
        // CRLF ends a line as before.
        l.extend(b"abc");
        l.carriage_return();
        assert_eq!(l.finish(), b"abc");
    }

    #[test]
    fn hostile_bytes_never_panic() {
        for s in ["\x1b", "\x1b[", "\x1b[\x1b[", "\x1b[0", "\u{9b}31m"] {
            let _ = strip_csi(s);
            let _ = has_visible(s.as_bytes());
        }
        let mut l = LineBuf::default();
        let _ = l.split_head(99);
        l.extend(b"xyz");
        assert_eq!(l.split_head(1), b"x");
        assert_eq!(l.finish(), b"yz");
    }

    proptest::proptest! {
        #[test]
        fn hostile_text_never_panics_and_never_grows(
            s in "([\\x00-\\x1f\\x1b\\[;0-9mKé]|\\PC){0,60}",
        ) {
            let out = strip_csi(&s);
            proptest::prop_assert!(out.len() <= s.len());
            if !s.contains('\u{1b}') {
                proptest::prop_assert_eq!(&*out, s.as_str());
            }
            let _ = has_visible(s.as_bytes());
        }

        #[test]
        fn a_line_never_holds_more_than_was_written(
            ops in proptest::collection::vec(
                (0u8..3, proptest::collection::vec(proptest::prelude::any::<u8>(), 0..16)),
                0..40,
            ),
        ) {
            let mut l = LineBuf::default();
            let mut written = 0;
            for (op, bytes) in ops {
                match op {
                    0 => l.carriage_return(),
                    1 => {
                        let _ = l.split_head(bytes.len());
                    }
                    _ => {
                        written += bytes.len();
                        l.extend(&bytes);
                    }
                }
                proptest::prop_assert!(l.cur_len() <= written);
                proptest::prop_assert!(l.visible().len() <= written);
            }
            let _ = l.finish();
            proptest::prop_assert!(l.is_empty());
        }
    }
}
