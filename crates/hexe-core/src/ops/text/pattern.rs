//! The search argument of the text operations: a regular expression or a
//! literal byte string, behind one [`Matcher`].
//!
//! Regular expressions are the `regex` crate's linear-time dialect on bytes
//! (`regex::bytes`, Unicode on): no look-around and no back-references. A
//! pattern that uses one, or does not parse, is refused when the operation
//! is built, with the byte offset into the pattern (`look-around ... at 1`).
//! A literal is searched for as bytes, so it also finds text inside input
//! that is not valid UTF-8.

use memchr::memmem;
use regex::bytes::{Regex, RegexBuilder};

use super::lines::Ticker;
use crate::ops::{ArgsError, ByteFormat, Choice, Cost, OpCx, OpError, MAX_PATTERN};

/// Compiled-size cap of a pattern, in bytes of program.
const REGEX_SIZE_LIMIT: usize = 1 << 20;

/// Toggle option: the text is a regular expression.
pub(super) const REGEX: &str = "regex";
/// Toggle option: the text is a literal with `\n \r \t \0 \\ \xNN` escapes.
pub(super) const EXTENDED: &str = "extended";
/// Toggle option: the text is a literal.
pub(super) const SIMPLE: &str = "simple";

/// The options of a regex-or-literal search argument.
pub(super) const REGEX_OR_SIMPLE: &[Choice] = &[
    Choice {
        value: REGEX,
        label: "Regex",
    },
    Choice {
        value: SIMPLE,
        label: "Simple string",
    },
];

/// The options of a search argument that also takes escapes.
pub(super) const REGEX_EXTENDED_OR_SIMPLE: &[Choice] = &[
    Choice {
        value: REGEX,
        label: "Regex",
    },
    Choice {
        value: EXTENDED,
        label: "Extended (\\n, \\t, \\x...)",
    },
    Choice {
        value: SIMPLE,
        label: "Simple string",
    },
];

fn invalid(key: &str, reason: String) -> ArgsError {
    ArgsError::Invalid {
        key: key.to_owned(),
        reason,
    }
}

/// What is wrong with `pattern` as the user typed it, with the byte offset
/// into it (`unclosed group at 3`); `None` when it parses and translates.
pub(super) fn syntax_error(pattern: &str, case_insensitive: bool) -> Option<String> {
    let ast = match regex_syntax::ast::parse::Parser::new().parse(pattern) {
        Ok(ast) => ast,
        Err(e) => return Some(format!("{} at {}", e.kind(), e.span().start.offset)),
    };
    regex_syntax::hir::translate::TranslatorBuilder::new()
        .utf8(false)
        .unicode(true)
        .case_insensitive(case_insensitive)
        .build()
        .translate(pattern, &ast)
        .err()
        .map(|e| format!("{} at {}", e.kind(), e.span().start.offset))
}

/// Compiles the regular expression `pattern` of argument `key`. The error
/// names the argument and the offset into the pattern.
pub(super) fn compile(
    key: &str,
    pattern: &str,
    case_insensitive: bool,
) -> Result<Regex, ArgsError> {
    if pattern.len() > MAX_PATTERN {
        return Err(ArgsError::TooLong {
            key: key.to_owned(),
            max: MAX_PATTERN,
        });
    }
    if let Some(problem) = syntax_error(pattern, case_insensitive) {
        return Err(invalid(key, format!("regex: {problem}")));
    }
    RegexBuilder::new(pattern)
        .case_insensitive(case_insensitive)
        .unicode(true)
        .size_limit(REGEX_SIZE_LIMIT)
        .dfa_size_limit(REGEX_SIZE_LIMIT)
        .build()
        .map_err(|e| {
            let reason = match e {
                regex::Error::CompiledTooBig(_) => "pattern is too large once compiled",
                // The syntax was checked above, so nothing else is expected.
                _ => "invalid pattern",
            };
            invalid(key, format!("regex: {reason}"))
        })
}

/// What a search argument looks for.
#[derive(Debug, Clone)]
pub(super) enum Matcher {
    /// Nothing was typed.
    Empty,
    /// A regular expression.
    Regex(Regex),
    /// A literal byte string (never empty).
    Literal(Box<memmem::Finder<'static>>),
}

impl Matcher {
    /// Builds the matcher of toggle argument `key` from its chosen `option`
    /// and `text`. A regular expression is compiled `case_insensitive` or
    /// not; a literal always matches bytes exactly.
    pub(super) fn build(
        key: &str,
        option: &str,
        text: &str,
        case_insensitive: bool,
    ) -> Result<Matcher, ArgsError> {
        if text.is_empty() {
            return Ok(Matcher::Empty);
        }
        let literal = match option {
            REGEX => return compile(key, text, case_insensitive).map(Matcher::Regex),
            EXTENDED => ByteFormat::Escaped
                .decode(text)
                .map_err(|e| invalid(key, e))?,
            _ => text.as_bytes().to_vec(),
        };
        if literal.is_empty() {
            return Ok(Matcher::Empty);
        }
        Ok(Matcher::Literal(Box::new(
            memmem::Finder::new(&literal).into_owned(),
        )))
    }

    /// Whether the pattern occurs in `bytes`; an empty pattern occurs in
    /// everything.
    pub(super) fn is_match(&self, bytes: &[u8]) -> bool {
        match self {
            Matcher::Empty => true,
            Matcher::Regex(re) => re.is_match(bytes),
            Matcher::Literal(finder) => finder.find(bytes).is_some(),
        }
    }

    /// Number of non-overlapping occurrences in `bytes`, left to right; 0
    /// for an empty pattern. Checks for cancellation between matches.
    pub(super) fn count(&self, bytes: &[u8], cx: &OpCx<'_>) -> Result<usize, OpError> {
        let mut ticker = Ticker::new(cx);
        let mut count = 0usize;
        let mut last = 0usize;
        let mut seen = |end: usize| {
            count += 1;
            let step = end.saturating_sub(last) + 1;
            last = end;
            ticker.tick(step)
        };
        match self {
            Matcher::Empty => {}
            Matcher::Regex(re) => {
                for m in re.find_iter(bytes) {
                    seen(m.end())?;
                }
            }
            Matcher::Literal(finder) => {
                for at in finder.find_iter(bytes) {
                    seen(at)?;
                }
            }
        }
        Ok(count)
    }

    /// What scanning `input_len` bytes costs: linear in the input, scaled
    /// by the size of a regular expression (its program grows with it), as
    /// the recipe executor charges its own regex scans.
    pub(super) fn cost(&self, input_len: usize) -> Cost {
        let scale = match self {
            Matcher::Regex(re) => u64::try_from(re.as_str().len() / 256)
                .unwrap_or(u64::MAX)
                .saturating_add(1),
            _ => 1,
        };
        Cost {
            work: Cost::linear(input_len).work.saturating_mul(scale),
            memory: 0,
        }
    }
}
