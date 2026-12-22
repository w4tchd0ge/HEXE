//! Find and replace over message bytes (feedback F5 / F5b, the message
//! role's bottom bar; `docs/ux/message-views.md` §5): the engine side of a
//! Kate-style find bar. Four [`Mode`]s:
//!
//! - **plain**: both fields are literal text;
//! - **regex**: the find field is a regex, the replacement may name its
//!   groups (`${1}`, `$name`, `$$` for a dollar);
//! - **escape**: both fields may hold `\r \n \t \0 \\ \xNN`, so a CRLF or
//!   any raw byte can be found and written;
//! - **recipe**: the find field is a regex and each match is replaced by a
//!   Transmuter recipe run on it (on group 1 when the regex has one that
//!   took part, so the context around a value can be matched and kept).
//!
//! Byte-exact (rule 2): it reads bytes and returns spans and bytes, never
//! text. The haystack is hostile by design: nothing here panics on any
//! input, a pattern is capped ([`MAX_PATTERN`]) and compiled with size and
//! DFA limits ([`REGEX_SIZE_LIMIT`]; the `regex` crate is linear in the
//! haystack, so a pattern cannot blow up the search), the reported matches
//! are capped ([`MAX_MATCHES`]) and so is what a replace may build
//! ([`MAX_RESULT`]). Nothing here touches the terminal, the disk or the
//! network; a caller runs it on a blocking pool for a large message.

use std::sync::Arc;

use thiserror::Error;

use crate::http::Span;
use crate::recipe::BuiltRecipe;

/// Longest find or replace field, in bytes.
pub const MAX_PATTERN: usize = 4 * 1024;
/// Most matches reported by [`Pattern::find_all`] (the count then reads
/// `N+`) and most matches one recipe replace runs its recipe on.
pub const MAX_MATCHES: usize = 10_000;
/// Compiled size and lazy-DFA cache cap of a find regex, in bytes.
pub const REGEX_SIZE_LIMIT: usize = 1 << 20;
/// Largest message a replace may build, in bytes.
pub const MAX_RESULT: usize = 64 * 1024 * 1024;

/// How the find and replace fields are read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Mode {
    /// Both fields are literal text.
    #[default]
    Plain,
    /// The find field is a regex; `${1}` in the replacement is a group.
    Regex,
    /// Both fields may hold `\r`, `\n`, `\t`, `\0`, `\\` and `\xNN`.
    Escape,
    /// The find field is a regex; each match (group 1 when there is one)
    /// is replaced by a recipe run on it.
    Recipe,
}

impl Mode {
    /// Every mode, in the mode menu's order.
    pub const ALL: [Mode; 4] = [Mode::Plain, Mode::Regex, Mode::Escape, Mode::Recipe];

    /// The name on the mode chip.
    pub fn title(self) -> &'static str {
        match self {
            Mode::Plain => "Plain",
            Mode::Regex => "Regex",
            Mode::Escape => "Escape",
            Mode::Recipe => "Recipe",
        }
    }

    /// The mode menu's row.
    pub fn long_title(self) -> &'static str {
        match self {
            Mode::Plain => "Plain text",
            Mode::Regex => "Regular expression",
            Mode::Escape => "Escape sequences",
            Mode::Recipe => "Transmuter recipe",
        }
    }

    /// True when the find field is a regex.
    pub fn is_regex(self) -> bool {
        matches!(self, Mode::Regex | Mode::Recipe)
    }
}

/// Why a find or a replace cannot run. No message carries haystack bytes.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum FindError {
    /// The find field is empty.
    #[error("nothing to find")]
    Empty,
    /// A field is longer than [`MAX_PATTERN`].
    #[error("longer than {MAX_PATTERN} bytes")]
    TooLong,
    /// An escape sequence cannot be read (`at`: its byte offset).
    #[error("{why} at {at}")]
    BadEscape {
        /// Byte offset of the backslash in the field.
        at: usize,
        /// What is wrong with it.
        why: &'static str,
    },
    /// The regex does not compile (or is over the size limit).
    #[error("{0}")]
    BadRegex(String),
    /// The recipe failed on a match, or there is none to run.
    #[error("{0}")]
    Recipe(String),
    /// More than [`MAX_MATCHES`] matches for a recipe replace.
    #[error("more than {MAX_MATCHES} matches: narrow the pattern or select a part")]
    TooManyMatches,
    /// The result would be larger than [`MAX_RESULT`].
    #[error("the result would be larger than 64 MiB")]
    TooLarge,
    /// The match to replace is no longer there.
    #[error("the match is gone")]
    Gone,
}

/// Reads `\r`, `\n`, `\t`, `\0`, `\\` and `\xNN` in `s` as bytes; every
/// other character is its UTF-8 bytes. A lone or unknown escape is an
/// error naming its offset, never a guess.
pub fn unescape(s: &str) -> Result<Vec<u8>, FindError> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while let Some(&c) = b.get(i) {
        if c != b'\\' {
            out.push(c);
            i += 1;
            continue;
        }
        let bad = |why| FindError::BadEscape { at: i, why };
        match b.get(i + 1) {
            Some(b'r') => out.push(b'\r'),
            Some(b'n') => out.push(b'\n'),
            Some(b't') => out.push(b'\t'),
            Some(b'0') => out.push(0),
            Some(b'\\') => out.push(b'\\'),
            Some(b'x') => {
                let digit = |at: usize| b.get(at).and_then(|d| (*d as char).to_digit(16));
                match (digit(i + 2), digit(i + 3)) {
                    // Two hex digits are at most 0xff.
                    (Some(hi), Some(lo)) => out.push(u8::try_from(hi * 16 + lo).unwrap_or(0)),
                    _ => return Err(bad("\\x needs two hex digits")),
                }
                i += 2;
            }
            Some(_) => return Err(bad("unknown escape")),
            None => return Err(bad("lone backslash")),
        }
        i += 2;
    }
    Ok(out)
}

/// `bytes` as [`unescape`] reads them back: printable ASCII as itself, a
/// backslash doubled, CR, LF, tab and NUL by name, every other byte as
/// `\xNN` (so a selection of raw bytes can seed the find field).
pub fn escape(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len());
    for &b in bytes {
        match b {
            b'\\' => s.push_str("\\\\"),
            b'\r' => s.push_str("\\r"),
            b'\n' => s.push_str("\\n"),
            b'\t' => s.push_str("\\t"),
            0 => s.push_str("\\0"),
            0x20..=0x7e => s.push(char::from(b)),
            other => s.push_str(&format!("\\x{other:02x}")),
        }
    }
    s
}

/// `text` as a regex that matches it literally (a selection seeding a
/// regex find field).
pub fn regex_escape(text: &str) -> String {
    regex::escape(text)
}

/// A compiled find field.
#[derive(Debug, Clone)]
pub struct Pattern {
    kind: Kind,
    mode: Mode,
}

#[derive(Debug, Clone)]
enum Kind {
    /// Literal bytes, case as written.
    Literal(Vec<u8>),
    /// A regex (also a literal found ignoring ASCII case).
    Regex(regex::bytes::Regex),
}

/// What [`Pattern::find_all`] found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    /// The matches, in order, none empty, none overlapping.
    pub spans: Vec<Span>,
    /// There are more than [`MAX_MATCHES`]: `spans` holds the first ones.
    pub capped: bool,
}

/// One replacement: `span` of the haystack becomes `bytes`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    /// The bytes replaced.
    pub span: Span,
    /// What replaces them.
    pub bytes: Vec<u8>,
}

/// A compiled replace field.
#[derive(Debug, Clone)]
pub enum Replacement {
    /// These bytes, as they are (plain and escape mode).
    Bytes(Vec<u8>),
    /// A regex template: `${1}`, `$name`, `$$`.
    Template(Vec<u8>),
    /// A recipe run on each match.
    Recipe(Arc<BuiltRecipe>),
}

impl Replacement {
    /// The replace field `text` as `mode` reads it. [`Mode::Recipe`] has
    /// no text form: its recipe is built by the caller
    /// ([`Replacement::Recipe`]).
    pub fn parse(mode: Mode, text: &str) -> Result<Self, FindError> {
        if text.len() > MAX_PATTERN {
            return Err(FindError::TooLong);
        }
        match mode {
            Mode::Plain => Ok(Self::Bytes(text.as_bytes().to_vec())),
            Mode::Escape => unescape(text).map(Self::Bytes),
            Mode::Regex => Ok(Self::Template(text.as_bytes().to_vec())),
            Mode::Recipe => Err(FindError::Recipe("pick a recipe".to_owned())),
        }
    }
}

/// A short reason from a regex build error: its last line (the cause),
/// without the pattern it quotes.
fn regex_reason(e: &regex::Error) -> String {
    match e {
        regex::Error::CompiledTooBig(_) => "regex too large".to_owned(),
        other => {
            let text = other.to_string();
            let last = text.lines().last().unwrap_or("bad regex").trim();
            let last = last.strip_prefix("error: ").unwrap_or(last);
            format!("regex: {last}")
        }
    }
}

fn build(pattern: &str, case: bool) -> Result<regex::bytes::Regex, FindError> {
    regex::bytes::RegexBuilder::new(pattern)
        .case_insensitive(!case)
        .multi_line(true)
        // Bytes, not text: `.` is any byte but LF, `\xff` is that byte.
        .unicode(false)
        .size_limit(REGEX_SIZE_LIMIT)
        .dfa_size_limit(REGEX_SIZE_LIMIT)
        .build()
        .map_err(|e| FindError::BadRegex(regex_reason(&e)))
}

impl Pattern {
    /// Compiles the find field `text` as `mode` reads it; `case`: match
    /// case (off: ASCII case is ignored).
    pub fn compile(text: &str, mode: Mode, case: bool) -> Result<Self, FindError> {
        if text.is_empty() {
            return Err(FindError::Empty);
        }
        if text.len() > MAX_PATTERN {
            return Err(FindError::TooLong);
        }
        let literal = |bytes: Vec<u8>| -> Result<Kind, FindError> {
            if bytes.is_empty() {
                return Err(FindError::Empty);
            }
            if case {
                return Ok(Kind::Literal(bytes));
            }
            // Ignoring ASCII case: the bytes as a regex of `\xNN`s.
            let mut p = String::with_capacity(bytes.len() * 4);
            for b in &bytes {
                p.push_str(&format!("\\x{b:02x}"));
            }
            build(&p, false).map(Kind::Regex)
        };
        let kind = match mode {
            Mode::Plain => literal(text.as_bytes().to_vec())?,
            Mode::Escape => literal(unescape(text)?)?,
            Mode::Regex | Mode::Recipe => Kind::Regex(build(text, case)?),
        };
        Ok(Self { kind, mode })
    }

    /// The mode it was compiled for.
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Calls `each` with every match in `hay` (inside `scope` when given),
    /// in order: the span that stands for the match (see the module docs
    /// for recipe mode) and, for a regex, its groups. `each` returns
    /// false to stop.
    fn walk(
        &self,
        hay: &[u8],
        scope: Option<Span>,
        mut each: impl FnMut(Span, Option<&regex::bytes::Captures<'_>>) -> bool,
    ) {
        let (base, part) = match scope {
            Some(s) => {
                let end = s.end.min(hay.len());
                let start = s.start.min(end);
                (start, hay.get(start..end).unwrap_or_default())
            }
            None => (0, hay),
        };
        match &self.kind {
            Kind::Literal(needle) => {
                for at in memchr::memmem::find_iter(part, needle) {
                    if !each(Span::new(base + at, base + at + needle.len()), None) {
                        return;
                    }
                }
            }
            Kind::Regex(re) => {
                for caps in re.captures_iter(part) {
                    let whole = caps.get(0);
                    let m = match self.mode {
                        Mode::Recipe => caps.get(1).or(whole),
                        _ => whole,
                    };
                    let Some(m) = m.filter(|m| !m.is_empty()) else {
                        continue;
                    };
                    if !each(Span::new(base + m.start(), base + m.end()), Some(&caps)) {
                        return;
                    }
                }
            }
        }
    }

    /// Every match in `hay` (inside `scope` when given), in order, at most
    /// [`MAX_MATCHES`]. Empty matches are left out.
    pub fn find_all(&self, hay: &[u8], scope: Option<Span>) -> Found {
        let mut found = Found::default();
        // No groups needed: the cheaper iterator.
        if let (Kind::Regex(re), false) = (&self.kind, self.mode == Mode::Recipe) {
            let (base, part) = match scope {
                Some(s) => {
                    let end = s.end.min(hay.len());
                    let start = s.start.min(end);
                    (start, hay.get(start..end).unwrap_or_default())
                }
                None => (0, hay),
            };
            for m in re.find_iter(part).filter(|m| !m.is_empty()) {
                if found.spans.len() == MAX_MATCHES {
                    found.capped = true;
                    break;
                }
                found
                    .spans
                    .push(Span::new(base + m.start(), base + m.end()));
            }
            return found;
        }
        self.walk(hay, scope, |span, _| {
            if found.spans.len() == MAX_MATCHES {
                found.capped = true;
                return false;
            }
            // Recipe mode: group 1 of two matches never overlaps, but keep
            // the invariant whatever the regex does.
            if found.spans.last().is_none_or(|l| l.end <= span.start) {
                found.spans.push(span);
            }
            true
        });
        found
    }

    /// The edits a replace makes in `hay`: one per match (inside `scope`
    /// when given), or only the match at `only`. In order, none
    /// overlapping. An edit that would write the bytes already there is
    /// kept (the caller sees how many matches were replaced).
    pub fn plan(
        &self,
        hay: &[u8],
        scope: Option<Span>,
        with: &Replacement,
        only: Option<Span>,
    ) -> Result<Vec<Edit>, FindError> {
        let mut edits: Vec<Edit> = Vec::new();
        let mut error = None;
        let mut grown = 0usize;
        self.walk(hay, scope, |span, caps| {
            if only.is_some_and(|o| o != span) {
                // Past the one asked for: stop looking.
                return only.is_some_and(|o| span.start < o.start);
            }
            if edits.last().is_some_and(|l| l.span.end > span.start) {
                return true;
            }
            let bytes = match with {
                Replacement::Bytes(b) => b.clone(),
                Replacement::Template(t) => match caps {
                    Some(c) => {
                        let mut out = Vec::new();
                        c.expand(t, &mut out);
                        out
                    }
                    None => t.clone(),
                },
                Replacement::Recipe(recipe) => {
                    if edits.len() == MAX_MATCHES {
                        error = Some(FindError::TooManyMatches);
                        return false;
                    }
                    let input = hay.get(span.start..span.end).unwrap_or_default();
                    match recipe.apply(input) {
                        Ok(out) => out,
                        Err(e) => {
                            error = Some(FindError::Recipe(format!(
                                "the recipe failed on match {} · {e}",
                                edits.len() + 1
                            )));
                            return false;
                        }
                    }
                }
            };
            grown = grown.saturating_add(bytes.len());
            if grown > MAX_RESULT {
                error = Some(FindError::TooLarge);
                return false;
            }
            edits.push(Edit { span, bytes });
            only.is_none()
        });
        if let Some(e) = error {
            return Err(e);
        }
        if only.is_some() && edits.is_empty() {
            return Err(FindError::Gone);
        }
        let kept: usize = hay.len() - edits.iter().map(|e| e.span.len()).sum::<usize>();
        if kept.saturating_add(grown) > MAX_RESULT {
            return Err(FindError::TooLarge);
        }
        Ok(edits)
    }
}

/// `edits` (in order, none overlapping, inside `hay`: what
/// [`Pattern::plan`] returns) as **one** replacement: the span from the
/// first edit's start to the last one's end, and the bytes that replace
/// it. `None` for no edits or edits that are not in order and in bounds.
/// A caller applies it as one undoable step.
pub fn splice(hay: &[u8], edits: &[Edit]) -> Option<(Span, Vec<u8>)> {
    let first = edits.first()?;
    let last = edits.last()?;
    let mut out = Vec::new();
    let mut at = first.span.start;
    for e in edits {
        if e.span.start < at || e.span.end < e.span.start {
            return None;
        }
        out.extend_from_slice(hay.get(at..e.span.start)?);
        out.extend_from_slice(&e.bytes);
        at = e.span.end;
    }
    (last.span.end <= hay.len()).then(|| (Span::new(first.span.start, last.span.end), out))
}

/// `hay` with `edits` applied ([`splice`]'s rules); `None` when they do
/// not fit it.
pub fn apply(hay: &[u8], edits: &[Edit]) -> Option<Vec<u8>> {
    let Some((span, mid)) = splice(hay, edits) else {
        return edits.is_empty().then(|| hay.to_vec());
    };
    let mut out = Vec::with_capacity(hay.len() - span.len() + mid.len());
    out.extend_from_slice(hay.get(..span.start)?);
    out.extend_from_slice(&mid);
    out.extend_from_slice(hay.get(span.end..)?);
    Some(out)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::ops::OpRegistry;
    use crate::recipe::Profile;

    fn pat(text: &str, mode: Mode) -> Pattern {
        Pattern::compile(text, mode, false).expect("compiles")
    }

    fn recipe(op: &str) -> Replacement {
        let built = crate::recipe::single(op, serde_json::Value::Null)
            .build(&OpRegistry::installed(), Profile::Payload)
            .expect("the recipe builds");
        Replacement::Recipe(Arc::new(built))
    }

    fn replaced(hay: &[u8], p: &Pattern, with: &Replacement) -> Vec<u8> {
        let edits = p.plan(hay, None, with, None).expect("plans");
        apply(hay, &edits).expect("applies")
    }

    #[test]
    fn plain_finds_every_occurrence_and_case_is_a_switch() {
        let hay = b"GET /a HTTP/1.1\r\nHost: a\r\nX-Get: get\r\n\r\n";
        let any = pat("get", Mode::Plain).find_all(hay, None);
        assert_eq!(any.spans.len(), 3);
        assert!(!any.capped);
        let exact = Pattern::compile("get", Mode::Plain, true)
            .expect("compiles")
            .find_all(hay, None);
        assert_eq!(exact.spans, vec![Span::new(33, 36)]);
        // A regex metacharacter is a plain character here.
        assert_eq!(pat("/a", Mode::Plain).find_all(hay, None).spans.len(), 1);
        assert_eq!(pat("H.st", Mode::Plain).find_all(hay, None).spans.len(), 0);
    }

    #[test]
    fn regex_groups_reach_the_replacement() {
        let hay = br#"{"user":"alice","pass":"hunter2"}"#;
        let p = pat(r#""user":"(\w+)""#, Mode::Regex);
        assert_eq!(p.find_all(hay, None).spans.len(), 1);
        let with = Replacement::parse(Mode::Regex, r#""user":"${1}_admin""#).expect("parses");
        assert_eq!(
            replaced(hay, &p, &with),
            br#"{"user":"alice_admin","pass":"hunter2"}"#
        );
    }

    #[test]
    fn escapes_find_and_write_crlf_and_raw_bytes() {
        let hay = b"a\r\nb\x00c\xff\r\n";
        assert_eq!(
            pat(r"\r\n", Mode::Escape).find_all(hay, None).spans.len(),
            2
        );
        assert_eq!(
            pat(r"\0", Mode::Escape).find_all(hay, None).spans,
            vec![Span::new(4, 5)]
        );
        assert_eq!(
            pat(r"\xff", Mode::Escape).find_all(hay, None).spans,
            vec![Span::new(6, 7)]
        );
        let with = Replacement::parse(Mode::Escape, r"\n").expect("parses");
        assert_eq!(
            replaced(hay, &pat(r"\r\n", Mode::Escape), &with),
            b"a\nb\x00c\xff\n"
        );
        assert_eq!(
            Pattern::compile(r"\xZZ", Mode::Escape, true).err(),
            Some(FindError::BadEscape {
                at: 0,
                why: "\\x needs two hex digits"
            })
        );
        assert!(matches!(
            unescape("ab\\"),
            Err(FindError::BadEscape { at: 2, .. })
        ));
        assert!(matches!(
            unescape("\\q"),
            Err(FindError::BadEscape { at: 0, .. })
        ));
    }

    #[test]
    fn a_recipe_runs_on_group_one_or_the_whole_match() {
        let hay = br#"{"user":"alice","pass":"hunter2"}"#;
        let p = pat(r#""pass":"([^"]+)""#, Mode::Recipe);
        let found = p.find_all(hay, None);
        assert_eq!(found.spans.len(), 1);
        let s = found.spans[0];
        assert_eq!(&hay[s.start..s.end], b"hunter2");
        assert_eq!(
            replaced(hay, &p, &recipe("base64-encode")),
            br#"{"user":"alice","pass":"aHVudGVyMg=="}"#
        );
        // No group: the whole match.
        let whole = pat("alice", Mode::Recipe);
        assert_eq!(
            replaced(hay, &whole, &recipe("base64-encode")),
            br#"{"user":"YWxpY2U=","pass":"hunter2"}"#
        );
    }

    #[test]
    fn selection_only_keeps_matches_inside_the_scope() {
        let hay = b"aa aa aa aa";
        let p = pat("aa", Mode::Plain);
        let scope = Some(Span::new(3, 8));
        assert_eq!(
            p.find_all(hay, scope).spans,
            vec![Span::new(3, 5), Span::new(6, 8)]
        );
        let with = Replacement::parse(Mode::Plain, "b").expect("parses");
        let edits = p.plan(hay, scope, &with, None).expect("plans");
        assert_eq!(apply(hay, &edits).expect("applies"), b"aa b b aa");
        // A scope past the end is clamped, never a panic.
        assert!(p.find_all(hay, Some(Span::new(50, 90))).spans.is_empty());
    }

    #[test]
    fn one_match_is_replaced_alone_and_a_gone_match_says_so() {
        let hay = b"x=1&x=2&x=3";
        let p = pat(r"x=(\d)", Mode::Regex);
        let with = Replacement::parse(Mode::Regex, "y=${1}").expect("parses");
        let edits = p
            .plan(hay, None, &with, Some(Span::new(4, 7)))
            .expect("plans");
        assert_eq!(apply(hay, &edits).expect("applies"), b"x=1&y=2&x=3");
        assert_eq!(
            p.plan(hay, None, &with, Some(Span::new(5, 7))).err(),
            Some(FindError::Gone)
        );
    }

    #[test]
    fn bad_and_oversized_patterns_are_errors_with_a_short_reason() {
        let e = Pattern::compile("(", Mode::Regex, true).err();
        let Some(FindError::BadRegex(why)) = e else {
            panic!("{e:?}");
        };
        assert!(why.starts_with("regex: "), "{why}");
        assert!(!why.contains('\n'), "{why}");
        // A counted repetition that compiles to more than the size limit.
        assert_eq!(
            Pattern::compile(r"(\w{1000}){1000}", Mode::Regex, true).err(),
            Some(FindError::BadRegex("regex too large".to_owned()))
        );
        assert_eq!(
            Pattern::compile(&"a".repeat(MAX_PATTERN + 1), Mode::Plain, true).err(),
            Some(FindError::TooLong)
        );
        assert_eq!(
            Pattern::compile("", Mode::Plain, true).err(),
            Some(FindError::Empty)
        );
    }

    #[test]
    fn the_count_is_capped_and_empty_matches_are_left_out() {
        let hay = vec![b'a'; MAX_MATCHES + 50];
        let found = pat("a", Mode::Plain).find_all(&hay, None);
        assert_eq!(found.spans.len(), MAX_MATCHES);
        assert!(found.capped);
        assert!(pat("x*", Mode::Regex)
            .find_all(b"abc", None)
            .spans
            .is_empty());
        assert!(pat("^", Mode::Regex)
            .find_all(b"a\nb", None)
            .spans
            .is_empty());
    }

    #[test]
    fn a_large_body_is_searched_in_linear_time() {
        // 8 MiB of hostile filler with a needle at the end: a regex with
        // nested repetition stays linear (the crate's guarantee).
        let mut hay = vec![b'a'; 8 * 1024 * 1024];
        hay.extend_from_slice(b"needle");
        let started = std::time::Instant::now();
        let found = pat(r"(a+)+needle$", Mode::Regex).find_all(&hay, None);
        assert_eq!(found.spans.len(), 1);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(20),
            "took {:?}",
            started.elapsed()
        );
    }

    /// A naive plain replace-all, the reference for the property below.
    fn naive(hay: &[u8], needle: &[u8], with: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < hay.len() {
            if hay[i..].starts_with(needle) {
                out.extend_from_slice(with);
                i += needle.len();
            } else {
                out.push(hay[i]);
                i += 1;
            }
        }
        out
    }

    fn any_mode() -> impl Strategy<Value = Mode> {
        prop::sample::select(Mode::ALL.to_vec())
    }

    proptest! {
        /// The escape parser never panics, and what it reads back from
        /// `escape` is the bytes it was given.
        #[test]
        fn unescape_never_panics_and_round_trips(
            s in "\\PC{0,64}",
            raw in prop::collection::vec(any::<u8>(), 0..64),
            tail in prop::sample::select(vec!["", "\\", "\\x", "\\x4", "\\xg0", "\\q", "\\x4g"]),
        ) {
            let _ = unescape(&s);
            let _ = unescape(&format!("{s}{tail}"));
            prop_assert_eq!(unescape(&escape(&raw)), Ok(raw));
        }

        /// Any pattern in any mode over any bytes: no panic, the matches
        /// are in order, in bounds, non-empty and disjoint, and a replace
        /// plans one edit per match that `apply` fits back together.
        #[test]
        fn find_and_replace_hold_their_invariants(
            hay in prop::collection::vec(any::<u8>(), 0..300),
            pattern in "\\PC{0,12}",
            with in "\\PC{0,8}",
            mode in any_mode(),
            case in any::<bool>(),
            scope in prop::option::of((0usize..400, 0usize..400)),
        ) {
            let scope = scope.map(|(a, b)| Span::new(a.min(b), a.max(b)));
            let Ok(p) = Pattern::compile(&pattern, mode, case) else {
                return Ok(());
            };
            let found = p.find_all(&hay, scope);
            let mut at = scope.map_or(0, |s| s.start.min(hay.len()));
            let end = scope.map_or(hay.len(), |s| s.end.min(hay.len()));
            for s in &found.spans {
                prop_assert!(s.start >= at && s.start < s.end && s.end <= end, "{s:?}");
                at = s.end;
            }
            let rep = match mode {
                Mode::Recipe => recipe("hex-encode"),
                m => match Replacement::parse(m, &with) {
                    Ok(r) => r,
                    Err(_) => return Ok(()),
                },
            };
            let edits = p.plan(&hay, scope, &rep, None).expect("plans");
            let spans: Vec<Span> = edits.iter().map(|e| e.span).collect();
            prop_assert_eq!(&spans, &found.spans);
            let out = apply(&hay, &edits).expect("applies");
            let removed: usize = edits.iter().map(|e| e.span.len()).sum();
            let added: usize = edits.iter().map(|e| e.bytes.len()).sum();
            prop_assert_eq!(out.len(), hay.len() - removed + added);
            // One match alone changes only that match.
            if let Some(first) = found.spans.first() {
                let one = p.plan(&hay, scope, &rep, Some(*first)).expect("plans one");
                prop_assert_eq!(one.len(), 1);
                prop_assert_eq!(one[0].span, *first);
                let out = apply(&hay, &one).expect("applies");
                prop_assert_eq!(&out[..first.start], &hay[..first.start]);
                prop_assert!(out.ends_with(&hay[first.end..]));
            }
        }

        /// Plain replace-all with match case is the naive scan's result,
        /// byte for byte, over any bytes.
        #[test]
        fn plain_replace_all_matches_the_naive_scan(
            hay in prop::collection::vec(prop::sample::select(vec![b'a', b'b', b'\r', b'\n', 0xff]), 0..200),
            needle in "[ab]{1,3}",
            with in "[ab\\\\]{0,4}",
        ) {
            let p = Pattern::compile(&needle, Mode::Plain, true).expect("compiles");
            let rep = Replacement::parse(Mode::Plain, &with).expect("parses");
            prop_assert_eq!(
                replaced(&hay, &p, &rep),
                naive(&hay, needle.as_bytes(), with.as_bytes())
            );
        }

        /// `splice` refuses edits that are out of order or out of bounds
        /// instead of panicking.
        #[test]
        fn splice_never_panics_on_bad_edits(
            hay in prop::collection::vec(any::<u8>(), 0..40),
            edits in prop::collection::vec((0usize..60, 0usize..60, prop::collection::vec(any::<u8>(), 0..4)), 0..6),
        ) {
            let edits: Vec<Edit> = edits
                .into_iter()
                .map(|(a, b, bytes)| Edit { span: Span::new(a, b), bytes })
                .collect();
            let _ = splice(&hay, &edits);
            let _ = apply(&hay, &edits);
        }
    }
}
