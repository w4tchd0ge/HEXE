//! A job's bounded scrollback: the newest lines, capped by count and bytes.

use std::collections::VecDeque;

use super::model::{OutputLine, OutputPage, Stream};

/// Most bytes one scrollback keeps besides the line cap.
pub const MAX_SCROLLBACK_BYTES: usize = 8 * 1024 * 1024;

/// The newest output lines of one job.
#[derive(Debug, Clone)]
pub struct Scrollback {
    lines: VecDeque<OutputLine>,
    bytes: usize,
    max_lines: usize,
    max_bytes: usize,
    next: u64,
}

impl Scrollback {
    /// Keeps at most `max_lines` lines and [`MAX_SCROLLBACK_BYTES`] bytes.
    pub fn new(max_lines: usize) -> Self {
        Self::with_bytes(max_lines, MAX_SCROLLBACK_BYTES)
    }

    /// Keeps at most `max_lines` lines and `max_bytes` bytes of text.
    pub fn with_bytes(max_lines: usize, max_bytes: usize) -> Self {
        Self {
            lines: VecDeque::new(),
            bytes: 0,
            max_lines: max_lines.max(1),
            max_bytes: max_bytes.max(1),
            next: 0,
        }
    }

    /// Appends a line, dropping the oldest past the caps; returns it with
    /// its sequence number.
    pub fn push(&mut self, stream: Stream, text: String) -> OutputLine {
        let line = OutputLine {
            seq: self.next,
            stream,
            text,
        };
        self.next += 1;
        self.bytes += line.text.len();
        self.lines.push_back(line.clone());
        while self.lines.len() > self.max_lines
            || (self.bytes > self.max_bytes && self.lines.len() > 1)
        {
            if let Some(old) = self.lines.pop_front() {
                self.bytes = self.bytes.saturating_sub(old.text.len());
            }
        }
        line
    }

    /// Lines produced so far.
    pub fn total(&self) -> u64 {
        self.next
    }

    /// The kept lines with `seq >= from`.
    pub fn page(&self, from: u64) -> OutputPage {
        OutputPage {
            lines: self
                .lines
                .iter()
                .filter(|l| l.seq >= from)
                .cloned()
                .collect(),
            total: self.next,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_newest_lines_within_both_caps() {
        let mut s = Scrollback::with_bytes(3, 1000);
        for i in 0..5 {
            s.push(Stream::Stdout, format!("line {i}"));
        }
        let page = s.page(0);
        assert_eq!(page.total, 5);
        let seqs: Vec<u64> = page.lines.iter().map(|l| l.seq).collect();
        assert_eq!(seqs, [2, 3, 4]);
        assert_eq!(s.page(4).lines.len(), 1);
        assert!(s.page(9).lines.is_empty());

        let mut s = Scrollback::with_bytes(100, 10);
        s.push(Stream::Stdout, "12345".into());
        s.push(Stream::Stdout, "67890".into());
        s.push(Stream::Stderr, "abc".into());
        let texts: Vec<String> = s.page(0).lines.into_iter().map(|l| l.text).collect();
        assert_eq!(texts, ["67890", "abc"]);
        // One line over the byte cap is still kept (the newest).
        s.push(Stream::Stdout, "x".repeat(50));
        assert_eq!(s.page(0).lines.len(), 1);
    }
}
