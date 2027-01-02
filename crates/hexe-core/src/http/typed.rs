//! Which bytes of a message the user wrote.
//!
//! Only text the user wrote is a template: a `{{name}}` in a recorded
//! request, or in a value an answer set, is plain bytes and is sent as it
//! is. So a message knows its **typed** spans, and a `{{name}}` is a
//! variable only when every byte of it is typed
//! ([`HttpMessage::variables`]). Every constructor and every edit
//! ([`HttpMessage::replace_span`], [`HttpMessage::set_header`], …) makes
//! bytes that are *not* typed: a source nobody thought of stays text. The
//! places where the user writes (the request editor, a paste) say so
//! themselves ([`HttpMessage::typed`], [`HttpMessage::replace_as`]).
//!
//! The spans say nothing about the bytes on the wire, so they take no part
//! in equality.

use super::{HttpError, HttpMessage, Span};
use crate::send::{placeholders_where, Placeholder};

/// Where the bytes of an edit come from ([`HttpMessage::replace_as`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditSource {
    /// The user typed or pasted them.
    User,
    /// The user rewrote a stretch that may still hold recorded text (an
    /// external editor, replace all): typed, except a `{{name}}` that was
    /// recorded text in the bytes replaced.
    Rewritten,
    /// Made from the bytes replaced (a decoded selection, another body
    /// format): typed only where those were.
    Derived,
    /// Built by HEXE (a request template from an API description, a form
    /// body made JSON): only a `{{name}}` that was a variable in the bytes
    /// replaced, and nowhere text there, is one.
    Built,
    /// Recorded or received bytes.
    Received,
}

/// True when one of `spans` (sorted, never touching) holds all of `at`.
fn within(spans: &[Span], at: &std::ops::Range<usize>) -> bool {
    let i = spans.partition_point(|s| s.end < at.end);
    spans
        .get(i)
        .is_some_and(|s| s.start <= at.start && at.end <= s.end)
}

/// The names of `found`, as bytes.
fn names(found: &[Placeholder<'_>]) -> Vec<Vec<u8>> {
    found.iter().map(|p| p.name.as_bytes().to_vec()).collect()
}

fn has(list: &[Vec<u8>], name: &str) -> bool {
    list.iter().any(|n| n == name.as_bytes())
}

/// `spans` sorted, without empty ones, touching ones as one.
fn tidy(mut spans: Vec<Span>) -> Vec<Span> {
    spans.retain(|s| s.start < s.end);
    spans.sort_by_key(|s| s.start);
    let mut out: Vec<Span> = Vec::with_capacity(spans.len());
    for s in spans {
        match out.last_mut() {
            Some(last) if s.start <= last.end => last.end = last.end.max(s.end),
            _ => out.push(s),
        }
    }
    out
}

/// `spans` after `edits` (sorted, not overlapping) replaced their spans:
/// what was replaced is gone, the new bytes are in none.
pub(super) fn shift(spans: &[Span], edits: &[(Span, Vec<u8>)]) -> Vec<Span> {
    let mut out = Vec::with_capacity(spans.len() + edits.len());
    // The kept stretches, each with where it starts now.
    let (mut pos, mut now) = (0usize, 0usize);
    let mut next = spans.iter().peekable();
    let mut keep = |from: usize, to: usize, now: usize| {
        while let Some(s) = next.peek() {
            let (start, end) = (s.start.max(from), s.end.min(to));
            if start < end {
                out.push(Span::new(start - from + now, end - from + now));
            }
            if s.end > to {
                break;
            }
            next.next();
        }
    };
    for (span, bytes) in edits {
        keep(pos, span.start, now);
        now += span.start - pos + bytes.len();
        pos = span.end;
    }
    keep(pos, usize::MAX, now);
    tidy(out)
}

impl HttpMessage {
    /// This message, all of it written by the user.
    #[must_use]
    pub fn typed(mut self) -> Self {
        self.typed = tidy(vec![Span::new(0, self.len())]);
        self
    }

    /// The spans the user wrote (sorted, apart).
    pub fn typed_spans(&self) -> &[Span] {
        &self.typed
    }

    /// Sets the spans the user wrote; what lies outside the message is
    /// dropped.
    pub fn set_typed_spans(&mut self, spans: Vec<Span>) {
        let len = self.len();
        self.typed = tidy(
            spans
                .into_iter()
                .map(|s| Span::new(s.start.min(len), s.end.min(len).max(s.start.min(len))))
                .collect(),
        );
    }

    /// Where the variables are, as a file keeps them.
    pub(crate) fn variable_spans(&self) -> Vec<[usize; 2]> {
        self.variables()
            .iter()
            .map(|p| [p.span.start, p.span.end])
            .collect()
    }

    /// This message with the variables a file kept
    /// ([`variable_spans`](Self::variable_spans)).
    #[must_use]
    pub(crate) fn with_variable_spans(mut self, spans: &[[usize; 2]]) -> Self {
        let spans = spans.iter().take(crate::send::MAX_PLACEHOLDERS);
        self.set_typed_spans(spans.map(|[a, b]| Span::new(*a, (*b).max(*a))).collect());
        self
    }

    /// True when the user wrote every byte of `at`.
    pub fn is_typed(&self, at: &std::ops::Range<usize>) -> bool {
        within(&self.typed, at)
    }

    /// The `{{name}}`s that are variables: the ones the user wrote.
    pub fn variables(&self) -> Vec<Placeholder<'_>> {
        if self.typed.is_empty() {
            return Vec::new();
        }
        placeholders_where(self.as_bytes(), |at| self.is_typed(at))
    }

    /// The `{{name}}`s that came with the message and are sent as text:
    /// those that look like a variable (`{{7*7}}` is payload text).
    pub fn plain_names(&self) -> Vec<Placeholder<'_>> {
        let mut out = placeholders_where(self.as_bytes(), |at| !self.is_typed(at));
        out.retain(|p| crate::vars::looks_like_a_name(p.name));
        out
    }

    /// This message, made by HEXE from `old` as a whole (another protocol
    /// version or body format): a `{{name}}` is a variable when it was one
    /// in `old` and was nowhere text in it.
    #[must_use]
    pub fn made_from(mut self, old: &HttpMessage) -> Self {
        if !old.typed.is_empty() {
            self.type_names(&names(&old.variables()), &old.recorded_names());
        }
        self
    }

    /// Every `{{name}}` that is text here, whatever it looks like.
    fn recorded_names(&self) -> Vec<Vec<u8>> {
        names(&placeholders_where(self.as_bytes(), |at| {
            !self.is_typed(at)
        }))
    }

    /// A check's payload placed in `base`: a `{{name}}` the check wrote is
    /// the engine's to fill; one `base` holds as text stays text.
    #[must_use]
    pub(crate) fn with_payload_names(mut self, payload: &[u8], base: &HttpMessage) -> Self {
        let typed = names(&placeholders_where(payload, |_| true));
        if !typed.is_empty() {
            self.type_names(&typed, &base.recorded_names());
        }
        self
    }

    /// Makes the `{{name}}`s in `typed` and not in `plain` variables.
    fn type_names(&mut self, typed: &[Vec<u8>], plain: &[Vec<u8>]) {
        if typed.is_empty() {
            return;
        }
        let mut spans = self.typed.clone();
        spans.extend(
            placeholders_where(self.as_bytes(), |_| true)
                .iter()
                .filter(|p| has(typed, p.name) && !has(plain, p.name))
                .map(|p| Span::new(p.span.start, p.span.end)),
        );
        self.typed = tidy(spans);
    }

    /// [`replace_span`](Self::replace_span) with bytes from `source`.
    pub fn replace_as(
        &mut self,
        span: Span,
        bytes: &[u8],
        source: EditSource,
    ) -> Result<(), HttpError> {
        let whole = span.start < span.end && self.is_typed(&(span.start..span.end));
        // Names in the bytes replaced, as text and as variables.
        let replaced = |typed: bool| {
            names(&placeholders_where(self.as_bytes(), |at| {
                at.start < span.end && span.start < at.end && self.is_typed(at) == typed
            }))
        };
        let all = vec![Span::new(0, bytes.len())];
        let new: Vec<Span> = match source {
            EditSource::User => all,
            EditSource::Derived if whole => all,
            EditSource::Rewritten => {
                let plain = replaced(false);
                let mut typed = Vec::new();
                let mut from = 0;
                for p in placeholders_where(bytes, |_| true) {
                    if has(&plain, p.name) {
                        typed.push(Span::new(from, p.span.start));
                        from = p.span.end;
                    }
                }
                typed.push(Span::new(from, bytes.len()));
                typed
            }
            EditSource::Received => Vec::new(),
            EditSource::Derived | EditSource::Built => {
                let (plain, typed) = (replaced(false), replaced(true));
                placeholders_where(bytes, |_| true)
                    .iter()
                    .filter(|p| has(&typed, p.name) && !has(&plain, p.name))
                    .map(|p| Span::new(p.span.start, p.span.end))
                    .collect()
            }
        };
        self.replace_span(span, bytes)?;
        let mut spans = std::mem::take(&mut self.typed);
        spans.extend(
            new.iter()
                .map(|s| Span::new(s.start + span.start, s.end + span.start)),
        );
        self.typed = tidy(spans);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use proptest::prelude::*;

    use super::*;

    const RECORDED: &str = "GET /?a={{password}} HTTP/1.1\r\nHost: t.test\r\n\r\n";

    fn vars(m: &HttpMessage) -> Vec<String> {
        m.variables().iter().map(|p| p.name.to_owned()).collect()
    }

    fn at(m: &HttpMessage, text: &str) -> Span {
        let i = m
            .as_bytes()
            .windows(text.len())
            .position(|w| w == text.as_bytes())
            .unwrap();
        Span::new(i, i + text.len())
    }

    #[test]
    fn a_message_is_text_until_the_user_writes() {
        let mut m = HttpMessage::request(RECORDED);
        assert!(m.variables().is_empty());
        assert_eq!(m.plain_names().len(), 1);
        // What HEXE itself puts in (a jar cookie) is text too.
        m.set_header("Cookie", b"sid={{password}}").unwrap();
        assert!(m.variables().is_empty());
        // Typed next to it: only that one.
        let host = at(&m, "t.test");
        m.replace_as(host, b"{{host}}", EditSource::User).unwrap();
        assert_eq!(vars(&m), ["host"]);
        // Edits elsewhere move it along.
        m.set_header("A", b"b").unwrap();
        m.replace_span(Span::new(0, 3), b"DELETE").unwrap();
        assert_eq!(vars(&m), ["host"]);
        assert_eq!(vars(&HttpMessage::request(RECORDED).typed()), ["password"]);
    }

    /// Recorded pieces never become a variable by what is typed in or cut
    /// out between them.
    #[test]
    fn a_partly_typed_name_is_text() {
        let mut m = HttpMessage::request("GET /?a={{passXword}} HTTP/1.1\r\n\r\n");
        let x = at(&m, "X");
        m.replace_as(x, b"", EditSource::User).unwrap();
        assert!(m.variables().is_empty());
        let mut m = HttpMessage::request("GET /?a={{pass}} HTTP/1.1\r\n\r\n");
        let end = at(&m, "}}").start;
        m.replace_as(Span::empty(end), b"word", EditSource::User)
            .unwrap();
        assert!(m.variables().is_empty());
        assert_eq!(m.plain_names().first().unwrap().name, "password");
    }

    #[test]
    fn a_decoded_selection_stays_what_it_was() {
        let mut m = HttpMessage::request("GET /?a=%7B%7Bpassword%7D%7D HTTP/1.1\r\n\r\n");
        let s = at(&m, "%7B%7Bpassword%7D%7D");
        m.replace_as(s, b"{{password}}", EditSource::Derived)
            .unwrap();
        assert!(m.variables().is_empty());
        let mut m = m.clone().typed();
        let s = at(&m, "{{password}}");
        m.replace_as(s, b"{{PASSWORD}}", EditSource::Derived)
            .unwrap();
        assert_eq!(vars(&m), ["PASSWORD"]);
    }

    /// A rewritten stretch keeps recorded names as text, also next to new
    /// ones; another body format keeps the user's names.
    #[test]
    fn rewritten_and_derived_stretches_keep_who_wrote_a_name() {
        let mut m = HttpMessage::request(RECORDED);
        let all = Span::new(0, m.len());
        m.replace_as(
            all,
            b"GET /?b={{token}}&a={{ password }} HTTP/1.1\r\n\r\n",
            EditSource::Rewritten,
        )
        .unwrap();
        assert_eq!(vars(&m), ["token"]);
        let all = Span::new(0, m.len());
        m.replace_as(
            all,
            b"POST / HTTP/1.1\r\n\r\n{\"b\":\"{{token}}\",\"a\":\"{{password}}\",\"c\":\"{{new}}\"}",
            EditSource::Derived,
        )
        .unwrap();
        assert_eq!(vars(&m), ["token"]);
    }

    #[test]
    fn spans_outside_the_message_are_dropped() {
        let mut m = HttpMessage::request("{{a}}");
        m.set_typed_spans(vec![Span::new(90, 99), Span::new(0, 99), Span::new(3, 4)]);
        assert_eq!(m.typed_spans(), [Span::new(0, 5)]);
    }

    proptest! {
        /// Shifting is what marking every byte would give.
        #[test]
        fn shifted_spans_follow_their_bytes(
            marks in proptest::collection::vec(any::<bool>(), 0..40),
            cuts in proptest::collection::vec((0usize..41, 0usize..5, 0usize..4), 0..5),
        ) {
            let mut edits: Vec<(Span, Vec<u8>)> = Vec::new();
            let mut from = 0;
            let mut cuts = cuts;
            cuts.sort_unstable();
            for (start, len, new) in cuts {
                let start = start.max(from).min(marks.len());
                let end = (start + len).min(marks.len());
                edits.push((Span::new(start, end), vec![b'x'; new]));
                from = end;
            }
            let of = |marks: &[bool]| tidy(
                marks.iter().enumerate().filter(|(_, m)| **m)
                    .map(|(i, _)| Span::new(i, i + 1)).collect(),
            );
            let mut want = Vec::new();
            let mut pos = 0;
            for (s, b) in &edits {
                want.extend_from_slice(&marks[pos..s.start]);
                want.extend(b.iter().map(|_| false));
                pos = s.end;
            }
            want.extend_from_slice(&marks[pos..]);
            prop_assert_eq!(shift(&of(&marks), &edits), of(&want));
        }
    }
}
