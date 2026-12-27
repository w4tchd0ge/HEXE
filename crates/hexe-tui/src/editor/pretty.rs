//! The pretty view (P-DE-8, `docs/ux/message-views.md` §1.6): a JSON or
//! XML body drawn one member per line, indented.
//!
//! It is layout, not text. The editor's bytes, caret, selection, overlays
//! and find hits stay offsets into the message; the [`Layout`] only breaks
//! the body's rows where [`hexe_core::ops::pretty_lines`] says and starts
//! them further right. So a selection made here is the same bytes in the
//! raw view, and there is nothing to map back. The indentation is empty
//! cells, never characters: it cannot be selected or copied. Whitespace
//! the document itself has between two lines is hidden like a line end
//! (and is part of a selection across it).
//!
//! The lines are worked out with the highlight (`job`), so off the UI
//! thread for a large body. A body that has no pretty view is drawn raw
//! and the status says why.
//!
//! [`Layout`]: super::layout::Layout

use hexe_core::http::{BodyKind, HttpMessage, Line, LineEnding, Span};
use hexe_core::ops::{pretty_lines, PrettyError, PrettyKind, PrettyLine};

/// How near its end a cut body's break counts as the cut's (an escape or a
/// character cut in two).
const LAST_TOKEN: usize = 16;

/// Cells one level of nesting is indented by.
const INDENT: usize = 2;

/// The body's lines in the pretty view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PrettyMap {
    /// Where the body starts in the message.
    base: usize,
    lines: Vec<PrettyLine>,
}

impl PrettyMap {
    /// Where the body starts in the message.
    pub fn base(&self) -> usize {
        self.base
    }

    /// Lines of the body.
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// Body line `i` as message offsets.
    pub fn line(&self, i: usize) -> Option<Line> {
        let l = self.lines.get(i)?;
        let ending = Span::new(self.base + l.end, self.base + l.next);
        Some(Line {
            content: Span::new(self.base + l.start, self.base + l.end),
            ending,
            line_ending: if ending.is_empty() {
                LineEnding::Missing
            } else {
                LineEnding::Lf
            },
        })
    }

    /// The body line holding the message offset `offset`.
    pub fn line_of(&self, offset: usize) -> usize {
        let at = offset.saturating_sub(self.base);
        self.lines
            .partition_point(|l| l.start <= at)
            .saturating_sub(1)
    }

    /// Cells body line `i` starts at, at most half of `width`.
    pub fn indent(&self, i: usize, width: Option<usize>) -> usize {
        let want = self.lines.get(i).map_or(0, |l| l.depth * INDENT);
        width.map_or(want, |w| want.min(w / 2))
    }

    /// The hidden whitespace `offset` lies in or in front of: from the end
    /// of the shown text to the next line. `None` where nothing is hidden.
    pub fn gap_at(&self, offset: usize) -> Option<Span> {
        if offset < self.base {
            return None;
        }
        let gap = self.line(self.line_of(offset))?.ending;
        (!gap.is_empty() && offset >= gap.start).then_some(gap)
    }
}

/// Why the body is drawn raw although the pretty view is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrettyMiss {
    /// Neither JSON nor XML (or no body): nothing to indent.
    OtherKind,
    /// Compressed or chunked: its bytes are not the document's.
    Coded,
    /// Malformed at this offset of the message.
    Broken(usize),
    /// It ends before it is complete.
    CutOff,
    /// The viewer holds only this many first bytes of the message.
    Part(usize),
    /// Nested deeper than the reformatters accept.
    TooDeep,
    /// Over the view's size or line cap.
    TooLarge,
}

impl PrettyMiss {
    /// The short note: why the bytes are shown as they are.
    pub fn text(self) -> String {
        match self {
            Self::OtherKind => "Not pretty · neither JSON nor XML".into(),
            Self::Coded => "Not pretty · the body is compressed or chunked".into(),
            Self::Broken(at) => format!("Not pretty · malformed at offset {at}"),
            Self::CutOff => "Not pretty · the body is cut off".into(),
            Self::Part(n) => format!(
                "Not pretty · only the first {} KiB are shown here",
                n / 1024
            ),
            Self::TooDeep => "Not pretty · nested too deep".into(),
            Self::TooLarge => "Not pretty · the body is too large".into(),
        }
    }
}

/// The pretty view's state in one editor.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) enum Pretty {
    /// Switched off, or still being worked out.
    #[default]
    Off,
    /// Drawn from these lines.
    Shown(PrettyMap),
    /// Drawn raw.
    Missed(PrettyMiss),
}

impl Pretty {
    /// The lines while the view is drawn.
    pub fn map(&self) -> Option<&PrettyMap> {
        match self {
            Self::Shown(m) => Some(m),
            _ => None,
        }
    }
}

/// Works out the pretty view of `msg`'s body.
pub(super) fn compute(msg: &HttpMessage) -> Pretty {
    let span = msg.body_span();
    let body = msg.span_bytes(span);
    let det = msg.body_detection();
    if body.is_empty() {
        return Pretty::Missed(PrettyMiss::OtherKind);
    }
    if det.is_encoded() || det.chunked {
        return Pretty::Missed(PrettyMiss::Coded);
    }
    // Text sent under another type is tried when it starts like JSON; that
    // it is not is then no news.
    let (kind, sure) = match det.kind {
        BodyKind::Json => (PrettyKind::Json, true),
        BodyKind::Xml => (PrettyKind::Xml, true),
        BodyKind::PlainText if matches!(body.trim_ascii_start().first(), Some(b'{' | b'[')) => {
            (PrettyKind::Json, false)
        }
        _ => return Pretty::Missed(PrettyMiss::OtherKind),
    };
    match pretty_lines(kind, body) {
        Ok(lines) => Pretty::Shown(PrettyMap {
            base: span.start,
            lines,
        }),
        Err(_) if !sure => Pretty::Missed(PrettyMiss::OtherKind),
        // The viewer's end is not the document's: a cut there can also read
        // as a broken last token.
        Err(PrettyError::CutOff) if msg.is_cut() => Pretty::Missed(PrettyMiss::Part(msg.len())),
        Err(PrettyError::Broken(at)) if msg.is_cut() && at + LAST_TOKEN >= body.len() => {
            Pretty::Missed(PrettyMiss::Part(msg.len()))
        }
        Err(e) => Pretty::Missed(match e {
            PrettyError::Broken(at) => PrettyMiss::Broken(span.start + at),
            PrettyError::CutOff => PrettyMiss::CutOff,
            PrettyError::TooDeep => PrettyMiss::TooDeep,
            PrettyError::TooLarge => PrettyMiss::TooLarge,
        }),
    }
}
