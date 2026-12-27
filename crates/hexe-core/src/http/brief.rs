//! The brief view of a message (lens shell U4, `docs/ux/shell.md` L8): the
//! start line, the headers that are not on the fold list, one fold line
//! naming the folded headers, then the body.
//!
//! This is a **view**, computed on demand from the parsed message: every
//! part is a [`Span`] into the raw buffer, nothing is copied or rewritten
//! (architecture rule 2). [`Brief::shown_bytes`] is what a copy of the
//! brief view yields: the raw bytes of what is shown, terminators included,
//! with the folded header lines left out.
//!
//! The fold list ([`FoldList`]) holds header names, ASCII case-insensitive,
//! with an optional trailing `*` for a prefix (`Accept*`, `Sec-*`).
//!
//! Bounded: at most [`MAX_KEPT`] kept header lines and [`MAX_FOLDED_NAMES`]
//! folded names are listed (the counts stay exact), so a message with
//! 10 000 headers costs the same to lay out as one with 1 000.

use super::message::HttpMessage;
use super::span::Span;

/// The default fold list (`[ui] brief_fold_headers`).
pub const DEFAULT_FOLD: &[&str] = &[
    "User-Agent",
    "Accept*",
    "Connection",
    "Proxy-Connection",
    "Content-Length",
    "Date",
    "Server",
    "Sec-*",
];

/// Framing and routing headers, in this order (index 2 is
/// `Transfer-Encoding`): never folded when anomalous (see [`Brief::of`]).
const FRAMING: [&str; 3] = ["host", "content-length", "transfer-encoding"];

/// Most kept header lines a [`Brief`] lists; the rest are counted in
/// [`Brief::more_kept`].
pub const MAX_KEPT: usize = 1000;
/// Most folded header names a [`Brief`] lists; [`Brief::folded`] counts
/// all of them.
pub const MAX_FOLDED_NAMES: usize = 64;
/// Longest accepted fold-list entry.
pub const MAX_ENTRY_LEN: usize = 128;
/// Most fold-list entries.
pub const MAX_ENTRIES: usize = 256;

/// One fold-list entry: a lowercase header name, or a prefix (`sec-`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Pattern {
    name: Vec<u8>,
    prefix: bool,
}

/// Why a fold-list entry was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadFoldEntry {
    /// The entry as written (cut to [`MAX_ENTRY_LEN`] characters).
    pub entry: String,
    /// Why.
    pub why: &'static str,
}

impl std::fmt::Display for BadFoldEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "`{}` {}", self.entry, self.why)
    }
}

impl std::error::Error for BadFoldEntry {}

/// Header names the brief view folds into its `+N` line.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FoldList {
    patterns: Vec<Pattern>,
}

impl Default for FoldList {
    fn default() -> Self {
        Self::parse(DEFAULT_FOLD.iter().copied()).unwrap_or(Self {
            patterns: Vec::new(),
        })
    }
}

/// RFC 9110 `tchar`.
fn is_tchar(b: u8) -> bool {
    b.is_ascii_alphanumeric()
        || matches!(
            b,
            b'!' | b'#'
                | b'$'
                | b'%'
                | b'&'
                | b'\''
                | b'*'
                | b'+'
                | b'-'
                | b'.'
                | b'^'
                | b'_'
                | b'`'
                | b'|'
                | b'~'
        )
}

impl FoldList {
    /// A list that folds nothing.
    pub fn empty() -> Self {
        Self {
            patterns: Vec::new(),
        }
    }

    /// Parses entries (surrounding whitespace ignored, empty entries
    /// skipped): a header name, optionally ending in `*` for a prefix. The
    /// first bad entry is the error.
    pub fn parse<'a>(entries: impl IntoIterator<Item = &'a str>) -> Result<Self, BadFoldEntry> {
        let mut patterns = Vec::new();
        for raw in entries {
            let entry = raw.trim();
            if entry.is_empty() {
                continue;
            }
            let bad = |why| BadFoldEntry {
                entry: entry.chars().take(MAX_ENTRY_LEN).collect(),
                why,
            };
            if patterns.len() >= MAX_ENTRIES {
                return Err(bad("is one entry too many (at most 256)"));
            }
            if entry.len() > MAX_ENTRY_LEN {
                return Err(bad("is too long (at most 128 characters)"));
            }
            let (name, prefix) = match entry.strip_suffix('*') {
                Some(n) => (n, true),
                None => (entry, false),
            };
            if name.is_empty() && !prefix {
                continue;
            }
            if name.bytes().any(|b| b == b'*') {
                return Err(bad("has a `*` that is not at the end"));
            }
            if !name.bytes().all(is_tchar) {
                return Err(bad("is not a header name (letters, digits, `-` …)"));
            }
            let p = Pattern {
                name: name.to_ascii_lowercase().into_bytes(),
                prefix,
            };
            if !patterns.contains(&p) {
                patterns.push(p);
            }
        }
        Ok(Self { patterns })
    }

    /// Parses a comma-separated list (`"Host, Accept*, Sec-*"`).
    pub fn parse_list(text: &str) -> Result<Self, BadFoldEntry> {
        Self::parse(text.split(','))
    }

    /// The list written as `parse_list` reads it.
    pub fn to_list(&self) -> String {
        self.patterns
            .iter()
            .map(|p| {
                let mut s = String::from_utf8_lossy(&p.name).into_owned();
                if p.prefix {
                    s.push('*');
                }
                s
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// True if no entry folds anything.
    pub fn is_empty(&self) -> bool {
        self.patterns.is_empty()
    }

    /// True if the header `name` (raw bytes) is folded: ASCII
    /// case-insensitive, a `*` entry matches by prefix (a bare `*` folds
    /// every header).
    pub fn folds(&self, name: &[u8]) -> bool {
        self.patterns.iter().any(|p| {
            if p.prefix {
                name.len() >= p.name.len()
                    && name
                        .get(..p.name.len())
                        .is_some_and(|head| head.eq_ignore_ascii_case(&p.name))
            } else {
                name.eq_ignore_ascii_case(&p.name)
            }
        })
    }
}

/// The brief view of one message: spans into its raw bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Brief {
    /// The start line's content (no terminator).
    pub start: Span,
    /// Kept header lines (name through the last continuation, no final
    /// terminator), in wire order; at most [`MAX_KEPT`].
    pub kept: Vec<Span>,
    /// Kept headers past [`MAX_KEPT`], not listed.
    pub more_kept: usize,
    /// Names of the folded headers in wire order (duplicates kept); at
    /// most [`MAX_FOLDED_NAMES`].
    pub folded_names: Vec<Span>,
    /// How many headers were folded (all of them, listed or not).
    pub folded: usize,
    /// The body (empty when there is none or no blank line).
    pub body: Span,
}

impl Brief {
    /// The brief view of `msg` under `fold`. Costs one pass over the parsed
    /// headers (the parse is cached by the message).
    ///
    /// A framing or routing header (`Host`, `Content-Length`,
    /// `Transfer-Encoding`) is never folded when it could matter to a
    /// tester (QA-1722): when its name occurs more than once, when the line
    /// is not a plain `name:` (whitespace before the colon, no colon, a
    /// byte that is not a token character), or — for `Content-Length` —
    /// when a `Transfer-Encoding` is present too.
    pub fn of(msg: &HttpMessage, fold: &FoldList) -> Self {
        let parsed = msg.parsed();
        let buf = msg.as_bytes();
        let framing = |name: &[u8]| {
            FRAMING
                .iter()
                .position(|f| name.eq_ignore_ascii_case(f.as_bytes()))
        };
        let mut seen = [0usize; FRAMING.len()];
        for h in &parsed.headers {
            if let Some(slot) = framing(msg.span_bytes(h.name)).and_then(|i| seen.get_mut(i)) {
                *slot += 1;
            }
        }
        let has_te = seen.get(2).is_some_and(|n| *n > 0);
        let exempt = |h: &super::parse::Header| {
            let name = msg.span_bytes(h.name);
            let Some(i) = framing(name) else {
                return false;
            };
            let plain = !name.is_empty()
                && name.iter().copied().all(is_tchar)
                && h.separator.is_some()
                && buf.get(h.name.end) == Some(&b':');
            seen.get(i).is_some_and(|n| *n > 1) || !plain || (i == 1 && has_te)
        };
        let mut kept = Vec::new();
        let mut more_kept = 0;
        let mut folded_names = Vec::new();
        let mut folded = 0;
        for h in &parsed.headers {
            if fold.folds(msg.span_bytes(h.name)) && !exempt(h) {
                folded += 1;
                if folded_names.len() < MAX_FOLDED_NAMES {
                    folded_names.push(h.name);
                }
            } else if kept.len() < MAX_KEPT {
                kept.push(h.line);
            } else {
                more_kept += 1;
            }
        }
        Self {
            start: parsed.start_line.content,
            kept,
            more_kept,
            folded_names,
            folded,
            body: parsed.body,
        }
    }

    /// The raw bytes of what the brief shows, as a copy takes them: the
    /// start line, the kept header lines and the blank line with their own
    /// terminators, then the body. Folded header lines are left out; no
    /// byte is changed or added.
    pub fn shown_bytes(&self, msg: &HttpMessage) -> Vec<u8> {
        let parsed = msg.parsed();
        let mut out = Vec::with_capacity(msg.len());
        let start = &parsed.start_line;
        out.extend_from_slice(msg.span_bytes(Span::new(start.content.start, start.ending.end)));
        // `kept` is a subsequence of the headers in wire order.
        let mut next = self.kept.iter().peekable();
        for h in &parsed.headers {
            if next.peek().is_some_and(|k| **k == h.line) {
                next.next();
                out.extend_from_slice(msg.span_bytes(h.full_span()));
            }
        }
        if let Some(blank) = parsed.blank_line {
            out.extend_from_slice(msg.span_bytes(blank));
        }
        out.extend_from_slice(msg.span_bytes(self.body));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(msg: &HttpMessage, b: &Brief) -> Vec<String> {
        b.folded_names
            .iter()
            .map(|s| msg.span_text(*s).into_owned())
            .collect()
    }

    fn kept(msg: &HttpMessage, b: &Brief) -> Vec<String> {
        b.kept
            .iter()
            .map(|s| msg.span_text(*s).into_owned())
            .collect()
    }

    const CART: &str = "POST /api/v1/cart HTTP/1.1\r\nHost: 127.0.0.1:9000\r\nUser-Agent: Mozilla/5.0\r\nAccept: */*\r\nProxy-Connection: Keep-Alive\r\nCookie: sid=c0ffee1234\r\nContent-Type: application/json\r\nContent-Length: 45\r\n\r\n{\"sku\":\"A-1001\",\"qty\":3,\"coupon\":\"WELCOME10\"}";

    #[test]
    fn the_default_list_folds_the_noise() {
        let msg = HttpMessage::request(CART.as_bytes().to_vec());
        let b = Brief::of(&msg, &FoldList::default());
        assert_eq!(msg.span_text(b.start), "POST /api/v1/cart HTTP/1.1");
        assert_eq!(
            kept(&msg, &b),
            [
                "Host: 127.0.0.1:9000",
                "Cookie: sid=c0ffee1234",
                "Content-Type: application/json"
            ]
        );
        assert_eq!(
            names(&msg, &b),
            ["User-Agent", "Accept", "Proxy-Connection", "Content-Length"]
        );
        assert_eq!(b.folded, 4);
        assert_eq!(
            msg.span_text(b.body),
            r#"{"sku":"A-1001","qty":3,"coupon":"WELCOME10"}"#
        );
    }

    #[test]
    fn globs_and_case() {
        let f = FoldList::default();
        for n in [
            "accept",
            "ACCEPT-ENCODING",
            "Accept-Language",
            "sec-fetch-mode",
            "Sec-CH-UA",
            "SERVER",
        ] {
            assert!(f.folds(n.as_bytes()), "{n}");
        }
        for n in ["Acc", "Sec", "Host", "X-Server", "Cookie", "Content-Type"] {
            assert!(!f.folds(n.as_bytes()), "{n}");
        }
        // A bare `*` folds everything; non-UTF-8 names never panic.
        let all = FoldList::parse(["*"]).unwrap_or_else(|e| panic!("{e}"));
        assert!(all.folds(b"\xff\xfe"));
        assert!(!FoldList::default().folds(b"\xff\xfe"));
        assert!(FoldList::empty().is_empty());
    }

    #[test]
    fn bad_entries_are_refused() {
        for (e, why) in [
            ("Ho*st", "not at the end"),
            ("X Y", "not a header name"),
            ("Ünïcode", "not a header name"),
            ("a:b", "not a header name"),
        ] {
            match FoldList::parse([e]) {
                Err(b) => assert!(b.why.contains(why), "{e}: {b}"),
                Ok(_) => panic!("{e} accepted"),
            }
        }
        let long = "x".repeat(200);
        assert!(FoldList::parse([long.as_str()]).is_err());
        let many: Vec<String> = (0..300).map(|i| format!("h{i}")).collect();
        assert!(FoldList::parse(many.iter().map(String::as_str)).is_err());
        // Whitespace and empty entries are fine; duplicates collapse.
        let f = FoldList::parse_list(" Host , ,host,Sec-* ").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(f.to_list(), "host, sec-*");
        assert!(FoldList::parse_list("").is_ok_and(|f| f.is_empty()));
    }

    #[test]
    fn duplicates_are_kept_in_wire_order() {
        let raw = "HTTP/1.1 201 Created\r\nServer: BaseHTTP/0.6\r\nDate: x\r\nContent-Type: application/json\r\nContent-Length: 24\r\nServer: shopd/2.4\r\n\r\n{\"ok\": true, \"items\": 3}";
        let msg = HttpMessage::response(raw.as_bytes().to_vec());
        let b = Brief::of(&msg, &FoldList::default());
        assert_eq!(
            names(&msg, &b),
            ["Server", "Date", "Content-Length", "Server"]
        );
        assert_eq!(b.folded, 4);
        assert_eq!(kept(&msg, &b), ["Content-Type: application/json"]);
    }

    #[test]
    fn no_headers_no_body_no_blank_line() {
        let msg = HttpMessage::request(b"GET / HTTP/1.1\r\n\r\n".to_vec());
        let b = Brief::of(&msg, &FoldList::default());
        assert!(b.kept.is_empty() && b.folded == 0 && b.body.is_empty());
        // Header-only response, no blank line at all.
        let msg = HttpMessage::response(b"HTTP/1.1 204 No Content\r\nServer: x".to_vec());
        let b = Brief::of(&msg, &FoldList::default());
        assert_eq!(b.folded, 1);
        assert!(b.body.is_empty());
        assert_eq!(b.shown_bytes(&msg), b"HTTP/1.1 204 No Content\r\n");
        // Empty buffer.
        let msg = HttpMessage::request(Vec::new());
        let b = Brief::of(&msg, &FoldList::default());
        assert!(b.start.is_empty() && b.shown_bytes(&msg).is_empty());
    }

    #[test]
    fn non_utf8_values_and_bodies_are_spans_not_text() {
        let raw =
            b"HTTP/1.1 200 OK\r\nX-Bin: \xff\xfe\x1b[2J\r\nServer: \xc3\x28\r\n\r\n\xff\x00body";
        let msg = HttpMessage::response(raw.to_vec());
        let b = Brief::of(&msg, &FoldList::default());
        assert_eq!(b.kept.len(), 1);
        assert_eq!(msg.span_bytes(b.kept[0]), b"X-Bin: \xff\xfe\x1b[2J");
        assert_eq!(msg.span_bytes(b.body), b"\xff\x00body");
    }

    #[test]
    fn shown_bytes_are_the_raw_bytes_minus_folded_lines() {
        let msg = HttpMessage::request(CART.as_bytes().to_vec());
        let before = msg.as_bytes().to_vec();
        let b = Brief::of(&msg, &FoldList::default());
        let shown = b.shown_bytes(&msg);
        assert_eq!(
            String::from_utf8_lossy(&shown),
            "POST /api/v1/cart HTTP/1.1\r\nHost: 127.0.0.1:9000\r\nCookie: sid=c0ffee1234\r\nContent-Type: application/json\r\n\r\n{\"sku\":\"A-1001\",\"qty\":3,\"coupon\":\"WELCOME10\"}"
        );
        assert_eq!(msg.as_bytes(), before.as_slice(), "the view never mutates");
        // Nothing folded: the copy is the message itself.
        let none = Brief::of(&msg, &FoldList::empty());
        assert_eq!(none.shown_bytes(&msg), before);
    }

    #[test]
    fn ten_thousand_headers_are_bounded() {
        let mut raw = String::from("GET / HTTP/1.1\r\n");
        for i in 0..10_000 {
            raw.push_str(&format!("X-H{i}: v\r\nSec-F{i}: v\r\n"));
        }
        raw.push_str("\r\n");
        let msg = HttpMessage::request(raw.into_bytes());
        let b = Brief::of(&msg, &FoldList::default());
        assert_eq!(b.kept.len(), MAX_KEPT);
        assert_eq!(b.more_kept, 10_000 - MAX_KEPT);
        assert_eq!(b.folded_names.len(), MAX_FOLDED_NAMES);
        assert_eq!(b.folded, 10_000);
    }

    /// QA-1722: a framing header that matters to a tester is shown, not
    /// folded: a second `Content-Length` or `Host`, `Content-Length` next to
    /// `Transfer-Encoding`, whitespace before the colon, no colon.
    #[test]
    fn anomalous_framing_headers_are_never_folded() {
        let shown = |raw: &str| {
            let msg = HttpMessage::request(raw.as_bytes().to_vec());
            let b = Brief::of(&msg, &FoldList::default());
            (kept(&msg, &b), names(&msg, &b), b.folded)
        };
        let (k, n, f) = shown(
            "POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 5\r\nContent-Length: 50\r\n\r\nhello",
        );
        assert_eq!(k, ["Host: a", "Content-Length: 5", "Content-Length: 50"]);
        assert_eq!((n, f), (Vec::<String>::new(), 0));
        let (k, _, f) = shown("GET / HTTP/1.1\r\nHost: a\r\nhost: b\r\n\r\n");
        assert_eq!(k, ["Host: a", "host: b"]);
        assert_eq!(f, 0);
        let (k, n, _) = shown(
            "POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 4\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
        );
        assert_eq!(
            k,
            ["Host: a", "Content-Length: 4", "Transfer-Encoding: chunked"]
        );
        assert!(n.is_empty(), "{n:?}");
        let (k, n, _) = shown("POST / HTTP/1.1\r\nHost: a\r\nContent-Length : 4\r\n\r\nbody");
        assert_eq!(k, ["Host: a", "Content-Length : 4"]);
        assert!(n.is_empty(), "{n:?}");
        let (k, _, _) = shown("GET / HTTP/1.1\r\nHost\r\n\r\n");
        assert_eq!(k, ["Host"]);
        // The ordinary case still folds, and `Server` twice is just noise.
        let (k, n, _) = shown("POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 4\r\n\r\nbody");
        assert_eq!(k, ["Host: a"]);
        assert_eq!(n, ["Content-Length"]);
    }

    proptest::proptest! {
        /// Nothing folded: the brief's bytes are the message's bytes, for
        /// any input (no byte is dropped or reordered by the view).
        #[test]
        fn nothing_folded_shows_every_byte(raw in proptest::collection::vec(
            proptest::prop_oneof![
                proptest::strategy::Just(b'\r'), proptest::strategy::Just(b'\n'),
                proptest::strategy::Just(b':'), proptest::strategy::Just(b' '),
                proptest::strategy::Just(b'\t'), proptest::strategy::Just(b'A'),
                proptest::strategy::Just(b'H'), proptest::num::u8::ANY,
            ], 0..80)) {
            for msg in [HttpMessage::request(raw.clone()), HttpMessage::response(raw.clone())] {
                let b = Brief::of(&msg, &FoldList::empty());
                proptest::prop_assert_eq!(b.shown_bytes(&msg), raw.clone());
            }
        }
    }

    #[test]
    fn very_long_header_lines_are_one_span() {
        let raw = format!("GET / HTTP/1.1\r\nX-Long: {}\r\n\r\n", "a".repeat(100_000));
        let msg = HttpMessage::request(raw.into_bytes());
        let b = Brief::of(&msg, &FoldList::default());
        assert_eq!(b.kept.len(), 1);
        assert_eq!(b.kept[0].len(), 8 + 100_000);
    }
}
