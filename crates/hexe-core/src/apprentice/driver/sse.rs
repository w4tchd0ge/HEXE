//! The server-sent-events subset a `chat/completions` stream uses (design
//! note §5.1). No I/O: feed it de-chunked body bytes in pieces of any size.
//!
//! - Lines end at `\n`, `\r\n` or `\r` (a `\r` at the end of one piece and a
//!   `\n` at the start of the next are one line end). Bytes are buffered
//!   until a line end, then decoded lossily, so a UTF-8 sequence split across
//!   pieces is never a problem. A line over [`MAX_LINE`] is an error.
//! - `data:` lines are kept (one leading space stripped); lines starting with
//!   `:` and every other field (`event`, `id`, `retry`, …) are ignored. An
//!   empty line ends the event; several `data:` lines join with `\n`. An event
//!   over [`MAX_EVENT`] is an error.
//! - `data: [DONE]` ends the stream; later bytes are ignored.
//! - At end of body an unfinished event is discarded (as the SSE spec says).

/// Longest line, in bytes.
pub const MAX_LINE: usize = 64 * 1024;
/// Largest event (joined `data`), in bytes.
pub const MAX_EVENT: usize = 64 * 1024;

/// One parsed item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SseItem {
    /// An event's joined `data`.
    Data(String),
    /// `data: [DONE]`: the stream is over.
    Done,
}

/// Why the stream cannot be read further.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SseError {
    /// A line over [`MAX_LINE`].
    #[error("an event-stream line is longer than {MAX_LINE} bytes")]
    LineTooLong,
    /// An event over [`MAX_EVENT`].
    #[error("an event is larger than {MAX_EVENT} bytes")]
    EventTooLarge,
}

/// An incremental SSE parser.
#[derive(Debug, Default)]
pub struct SseParser {
    /// Bytes of the current, unfinished line.
    line: Vec<u8>,
    /// The current event's joined data.
    data: String,
    /// Whether the current event has at least one `data` line.
    has_data: bool,
    /// The last piece ended in `\r`: a leading `\n` is part of that line end.
    after_cr: bool,
    /// `[DONE]` was seen.
    done: bool,
    /// An error was returned; nothing more is parsed.
    failed: Option<SseError>,
}

impl SseParser {
    /// A fresh parser.
    pub fn new() -> Self {
        Self::default()
    }

    /// True once `[DONE]` was seen.
    pub fn is_done(&self) -> bool {
        self.done
    }

    /// Feeds the next piece of body bytes, pushing finished items to `out`.
    /// After [`SseItem::Done`] or an error, further input is ignored.
    pub fn feed(&mut self, mut bytes: &[u8], out: &mut Vec<SseItem>) -> Result<(), SseError> {
        if let Some(e) = self.failed {
            return Err(e);
        }
        while !bytes.is_empty() && !self.done {
            if self.after_cr {
                self.after_cr = false;
                if let Some(rest) = bytes.strip_prefix(b"\n") {
                    bytes = rest;
                    continue;
                }
            }
            match bytes.iter().position(|b| *b == b'\n' || *b == b'\r') {
                Some(i) => {
                    let (part, rest) = bytes.split_at(i);
                    self.extend_line(part)?;
                    // `rest` starts with the line-end byte.
                    let cr = rest.first() == Some(&b'\r');
                    bytes = rest.get(1..).unwrap_or_default();
                    if cr {
                        match bytes.first() {
                            Some(b'\n') => bytes = bytes.get(1..).unwrap_or_default(),
                            Some(_) => {}
                            None => self.after_cr = true,
                        }
                    }
                    let line = std::mem::take(&mut self.line);
                    self.line_done(&line, out)?;
                }
                None => {
                    self.extend_line(bytes)?;
                    bytes = &[];
                }
            }
        }
        Ok(())
    }

    fn extend_line(&mut self, part: &[u8]) -> Result<(), SseError> {
        if part.len() > MAX_LINE.saturating_sub(self.line.len()) {
            self.failed = Some(SseError::LineTooLong);
            return Err(SseError::LineTooLong);
        }
        self.line.extend_from_slice(part);
        Ok(())
    }

    fn line_done(&mut self, line: &[u8], out: &mut Vec<SseItem>) -> Result<(), SseError> {
        if line.is_empty() {
            if self.has_data {
                let data = std::mem::take(&mut self.data);
                self.has_data = false;
                if data.trim() == "[DONE]" {
                    self.done = true;
                    out.push(SseItem::Done);
                } else {
                    out.push(SseItem::Data(data));
                }
            }
            return Ok(());
        }
        if line.first() == Some(&b':') {
            return Ok(());
        }
        let (field, value) = match line.iter().position(|b| *b == b':') {
            Some(i) => (
                line.get(..i).unwrap_or_default(),
                line.get(i + 1..).unwrap_or_default(),
            ),
            None => (line, &[][..]),
        };
        if field != b"data" {
            return Ok(());
        }
        let value = value.strip_prefix(b" ").unwrap_or(value);
        let value = String::from_utf8_lossy(value);
        let extra = value.len() + usize::from(self.has_data);
        if extra > MAX_EVENT.saturating_sub(self.data.len()) {
            self.failed = Some(SseError::EventTooLarge);
            return Err(SseError::EventTooLarge);
        }
        if self.has_data {
            self.data.push('\n');
        }
        self.data.push_str(&value);
        self.has_data = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use proptest::prelude::*;

    fn parse_all(pieces: &[&[u8]]) -> Result<Vec<SseItem>, SseError> {
        let mut p = SseParser::new();
        let mut out = Vec::new();
        for piece in pieces {
            p.feed(piece, &mut out)?;
        }
        Ok(out)
    }

    fn data(s: &str) -> SseItem {
        SseItem::Data(s.into())
    }

    #[test]
    fn events_with_every_line_ending() {
        for sep in ["\n", "\r\n", "\r"] {
            let text = format!(
                "data: one{sep}{sep}: comment{sep}event: x{sep}id: 7{sep}retry: 1{sep}data:two{sep}data:  three{sep}{sep}data: [DONE]{sep}{sep}data: after{sep}{sep}"
            );
            assert_eq!(
                parse_all(&[text.as_bytes()]).unwrap(),
                vec![data("one"), data("two\n three"), SseItem::Done],
                "{sep:?}"
            );
        }
    }

    #[test]
    fn crlf_split_across_pieces_is_one_line_end() {
        let out = parse_all(&[b"data: a\r", b"\n\r", b"\ndata: b\r", b"\r"]).unwrap();
        assert_eq!(out, vec![data("a"), data("b")]);
    }

    #[test]
    fn split_utf8_and_invalid_bytes_decode_lossily() {
        let s = "data: \u{e9}t\u{e9}\n\n".as_bytes();
        let out = parse_all(&[&s[..7], &s[7..]]).unwrap();
        assert_eq!(out, vec![data("\u{e9}t\u{e9}")]);
        let out = parse_all(&[b"data: \xff\xfe\n\n"]).unwrap();
        assert_eq!(out, vec![data("\u{fffd}\u{fffd}")]);
    }

    #[test]
    fn field_without_colon_and_empty_data() {
        let out = parse_all(&[b"data\n\ndata:\n\nfoo\n\n"]).unwrap();
        assert_eq!(out, vec![data(""), data("")]);
    }

    #[test]
    fn unfinished_event_at_end_is_discarded() {
        let mut p = SseParser::new();
        let mut out = Vec::new();
        p.feed(b"data: partial\n", &mut out).unwrap();
        assert!(out.is_empty());
        assert!(!p.is_done());
    }

    #[test]
    fn caps() {
        let long = vec![b'a'; MAX_LINE + 1];
        assert_eq!(parse_all(&[&long]), Err(SseError::LineTooLong));
        let ok = [b"data: ".as_slice(), &vec![b'a'; MAX_LINE - 6], b"\n\n"].concat();
        assert_eq!(parse_all(&[&ok]).unwrap().len(), 1);
        // A long line in many pieces is still caught.
        let piece = vec![b'a'; 1024];
        let mut p = SseParser::new();
        let mut out = Vec::new();
        let mut err = None;
        for _ in 0..100 {
            if let Err(e) = p.feed(&piece, &mut out) {
                err = Some(e);
                break;
            }
        }
        assert_eq!(err, Some(SseError::LineTooLong));
        // Many small data lines add up to an event too large.
        let line = format!("data: {}\n", "b".repeat(1000));
        let many = line.repeat(70);
        assert_eq!(parse_all(&[many.as_bytes()]), Err(SseError::EventTooLarge));
        // Once failed, stays failed.
        assert!(p.feed(b"\n\n", &mut out).is_err());
    }

    fn valid_stream() -> impl Strategy<Value = (Vec<u8>, Vec<SseItem>)> {
        let event = (
            prop::collection::vec("[a-z{}\":, \u{e9}\u{1F600}]{0,20}", 1..4),
            prop::sample::select(vec!["\n", "\r\n", "\r"]),
            any::<bool>(),
        );
        prop::collection::vec(event, 0..12).prop_map(|events| {
            let mut bytes = Vec::new();
            let mut items = Vec::new();
            for (lines, sep, comment) in events {
                if comment {
                    bytes.extend_from_slice(format!(": keep-alive{sep}").as_bytes());
                }
                for l in &lines {
                    bytes.extend_from_slice(format!("data: {l}{sep}").as_bytes());
                }
                bytes.extend_from_slice(sep.as_bytes());
                let joined = lines.join("\n");
                if joined.trim() == "[DONE]" {
                    items.push(SseItem::Done);
                    break;
                }
                items.push(SseItem::Data(joined));
            }
            (bytes, items)
        })
    }

    proptest! {
        #[test]
        fn arbitrary_bytes_never_panic_or_exceed_caps(
            pieces in prop::collection::vec(prop::collection::vec(any::<u8>(), 0..300), 0..20)
        ) {
            let mut p = SseParser::new();
            let mut out = Vec::new();
            for piece in &pieces {
                if p.feed(piece, &mut out).is_err() {
                    break;
                }
                prop_assert!(p.line.len() <= MAX_LINE);
                prop_assert!(p.data.len() <= MAX_EVENT);
            }
            for item in &out {
                if let SseItem::Data(d) = item {
                    prop_assert!(d.len() <= MAX_EVENT);
                }
            }
        }

        #[test]
        fn any_split_of_a_valid_stream_gives_the_same_items(
            (bytes, items) in valid_stream(),
            cuts in prop::collection::vec(any::<prop::sample::Index>(), 0..10),
        ) {
            let mut cuts: Vec<usize> = cuts.iter().map(|c| c.index(bytes.len() + 1)).collect();
            cuts.sort_unstable();
            let mut pieces = Vec::new();
            let mut last = 0;
            for c in cuts {
                pieces.push(&bytes[last..c]);
                last = c;
            }
            pieces.push(&bytes[last..]);
            let whole = parse_all(&[&bytes]).unwrap();
            prop_assert_eq!(&whole, &items);
            prop_assert_eq!(parse_all(&pieces).unwrap(), items);
        }
    }
}
