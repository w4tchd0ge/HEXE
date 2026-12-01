//! Grep-match and grep-extract rules evaluated on every attack response.
//!
//! Rules are compiled once per attack ([`Grep::new`]). Matching runs on the
//! raw response bytes (optionally the body only), so binary and non-UTF-8
//! responses work. Extracted values are lossy UTF-8 strings capped at
//! [`GrepExtract::max_len`] bytes, keeping result rows small.

use regex::bytes::Regex;

use super::process::compile;

/// Default cap on one extracted value (bytes).
pub const DEFAULT_EXTRACT_LEN: usize = 100;
/// Largest accepted [`GrepExtract::max_len`]: every result row carries one
/// value per rule, and the event channel holds many rows.
pub const MAX_EXTRACT_LEN: usize = 64 * 1024;

/// How a grep-match pattern is interpreted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum MatchKind {
    /// A literal string.
    #[default]
    Literal,
    /// A regular expression.
    Regex,
}

/// Flag responses that contain a string or match a regex.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct GrepMatch {
    /// The literal or regex.
    pub pattern: String,
    /// Literal or regex.
    pub kind: MatchKind,
    /// Match case-sensitively.
    pub case_sensitive: bool,
}

impl GrepMatch {
    /// A case-insensitive literal match.
    pub fn literal(pattern: impl Into<String>) -> Self {
        Self {
            pattern: pattern.into(),
            kind: MatchKind::Literal,
            case_sensitive: false,
        }
    }

    /// A case-insensitive regex match.
    pub fn regex(pattern: impl Into<String>) -> Self {
        Self {
            pattern: pattern.into(),
            kind: MatchKind::Regex,
            case_sensitive: false,
        }
    }
}

/// How a grep-extract rule finds its value.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ExtractRule {
    /// Capture group `group` of the first match of `pattern` (0 = whole
    /// match).
    Regex {
        /// The regex.
        pattern: String,
        /// Capture group number.
        group: usize,
        /// Match case-sensitively.
        case_sensitive: bool,
    },
    /// The bytes between the first `start` and the next `end` after it.
    Between {
        /// Opening delimiter (literal).
        start: String,
        /// Closing delimiter (literal).
        end: String,
        /// Match the delimiters case-sensitively.
        case_sensitive: bool,
    },
}

/// Pull a value out of each response into the result row.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct GrepExtract {
    /// The rule.
    pub rule: ExtractRule,
    /// Longest extracted value kept (bytes, at most [`MAX_EXTRACT_LEN`]).
    pub max_len: usize,
}

impl GrepExtract {
    /// A regex-group rule with the default length cap.
    pub fn regex(pattern: impl Into<String>, group: usize) -> Self {
        Self {
            rule: ExtractRule::Regex {
                pattern: pattern.into(),
                group,
                case_sensitive: true,
            },
            max_len: DEFAULT_EXTRACT_LEN,
        }
    }

    /// A between-delimiters rule with the default length cap.
    pub fn between(start: impl Into<String>, end: impl Into<String>) -> Self {
        Self {
            rule: ExtractRule::Between {
                start: start.into(),
                end: end.into(),
                case_sensitive: true,
            },
            max_len: DEFAULT_EXTRACT_LEN,
        }
    }
}

/// Why a grep rule does not compile.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("grep rule {index}: {message}")]
pub struct GrepError {
    /// 0-based index within its list (matches or extracts).
    pub index: usize,
    /// What is wrong.
    pub message: String,
}

#[derive(Debug, Clone)]
enum Extractor {
    Group(Regex, usize),
    Between(Regex, Regex),
}

/// Compiled grep rules.
#[derive(Debug, Clone, Default)]
pub struct Grep {
    matches: Vec<Regex>,
    extracts: Vec<(Extractor, usize)>,
    body_only: bool,
}

impl Grep {
    /// Compiles the rules. With `body_only`, rules see only the response
    /// body (the "exclude HTTP headers" option).
    pub fn new(
        matches: &[GrepMatch],
        extracts: &[GrepExtract],
        body_only: bool,
    ) -> Result<Self, GrepError> {
        let err = |index, e: regex::Error| GrepError {
            index,
            message: e.to_string(),
        };
        let literal = |s: &str, cs: bool| compile(&regex::escape(s), !cs);
        let mut out = Self {
            body_only,
            ..Self::default()
        };
        for (i, m) in matches.iter().enumerate() {
            let re = match m.kind {
                MatchKind::Literal => literal(&m.pattern, m.case_sensitive),
                MatchKind::Regex => compile(&m.pattern, !m.case_sensitive),
            };
            out.matches.push(re.map_err(|e| err(i, e))?);
        }
        for (i, x) in extracts.iter().enumerate() {
            if x.max_len > MAX_EXTRACT_LEN {
                return Err(GrepError {
                    index: i,
                    message: format!("extract length {} exceeds {MAX_EXTRACT_LEN}", x.max_len),
                });
            }
            let ex = match &x.rule {
                ExtractRule::Regex {
                    pattern,
                    group,
                    case_sensitive,
                } => {
                    let re = compile(pattern, !case_sensitive).map_err(|e| err(i, e))?;
                    if *group >= re.captures_len() {
                        return Err(GrepError {
                            index: i,
                            message: format!("no capture group {group}"),
                        });
                    }
                    Extractor::Group(re, *group)
                }
                ExtractRule::Between {
                    start,
                    end,
                    case_sensitive,
                } => {
                    if start.is_empty() {
                        return Err(GrepError {
                            index: i,
                            message: "empty start delimiter".into(),
                        });
                    }
                    Extractor::Between(
                        literal(start, *case_sensitive).map_err(|e| err(i, e))?,
                        literal(end, *case_sensitive).map_err(|e| err(i, e))?,
                    )
                }
            };
            out.extracts.push((ex, x.max_len));
        }
        Ok(out)
    }

    /// Number of match rules.
    pub fn match_count(&self) -> usize {
        self.matches.len()
    }

    /// Number of extract rules.
    pub fn extract_count(&self) -> usize {
        self.extracts.len()
    }

    /// Evaluates every rule on a response (`body` is its body span's bytes).
    /// Extracts that find nothing yield an empty string.
    pub fn run(&self, response: &[u8], body: &[u8]) -> (Vec<bool>, Vec<String>) {
        let hay = if self.body_only { body } else { response };
        let matched = self.matches.iter().map(|re| re.is_match(hay)).collect();
        let extracted = self
            .extracts
            .iter()
            .map(|(ex, max)| {
                let found: &[u8] = match ex {
                    Extractor::Group(re, g) => re
                        .captures(hay)
                        .and_then(|c| c.get(*g))
                        .map_or(&[], |m| m.as_bytes()),
                    Extractor::Between(start, end) => start
                        .find(hay)
                        .and_then(|s| {
                            let rest = hay.get(s.end()..)?;
                            let e = end.find(rest).map_or(rest.len(), |m| m.start());
                            rest.get(..e)
                        })
                        .unwrap_or_default(),
                };
                let cut = found.get(..found.len().min(*max)).unwrap_or_default();
                String::from_utf8_lossy(cut).into_owned()
            })
            .collect();
        (matched, extracted)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    const RESP: &[u8] = b"HTTP/1.1 200 OK\r\nX-Token: abc\r\n\r\n<title>Hello Admin</title>\xff";

    fn body() -> &'static [u8] {
        &RESP[RESP.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4..]
    }

    #[test]
    fn match_literal_regex_and_case() {
        let g = Grep::new(
            &[
                GrepMatch::literal("hello admin"),
                GrepMatch {
                    case_sensitive: true,
                    ..GrepMatch::literal("hello")
                },
                GrepMatch::regex("x-token: [a-c]+"),
                GrepMatch::literal("a.c"),
            ],
            &[],
            false,
        )
        .unwrap();
        let (m, x) = g.run(RESP, body());
        assert_eq!(m, [true, false, true, false]);
        assert!(x.is_empty());
        let body_only = Grep::new(&[GrepMatch::regex("x-token")], &[], true).unwrap();
        assert_eq!(body_only.run(RESP, body()).0, [false]);
    }

    #[test]
    fn extract_group_and_between() {
        let mut capped = GrepExtract::between("<title>", "</title>");
        capped.max_len = 5;
        let g = Grep::new(
            &[],
            &[
                GrepExtract::regex("X-Token: (\\w+)", 1),
                GrepExtract::between("<title>", "</title>"),
                capped,
                GrepExtract::between("</title>", "never"),
                GrepExtract::regex("nomatch(x)", 1),
            ],
            false,
        )
        .unwrap();
        let (_, x) = g.run(RESP, body());
        assert_eq!(x, ["abc", "Hello Admin", "Hello", "\u{fffd}", ""]);
    }

    #[test]
    fn bad_rules_are_rejected() {
        assert_eq!(
            Grep::new(&[GrepMatch::regex("(")], &[], false)
                .unwrap_err()
                .index,
            0
        );
        assert!(Grep::new(&[], &[GrepExtract::regex("a(b)", 2)], false).is_err());
        assert!(Grep::new(&[], &[GrepExtract::between("", "x")], false).is_err());
        let mut huge = GrepExtract::between("a", "b");
        huge.max_len = MAX_EXTRACT_LEN + 1;
        assert!(Grep::new(&[], &[huge], false).is_err());
        assert!(Grep::new(&[GrepMatch::regex("\\w{1000}{1000}")], &[], false).is_err());
    }

    #[test]
    fn binary_bodies_and_long_values_are_bounded() {
        let mut resp = b"HTTP/1.1 200 OK\r\n\r\n\x00\xff<a>".to_vec();
        resp.extend(std::iter::repeat_n(b'\xfe', 200_000));
        let body_start = resp.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        let mut x = GrepExtract::between("<a>", "</a>");
        x.max_len = MAX_EXTRACT_LEN;
        let g = Grep::new(
            &[
                GrepMatch::literal("\u{0}"),
                GrepMatch::regex("(?-u)\\xff<a>"),
            ],
            &[x, GrepExtract::regex("(?s-u)<a>(.*)", 1)],
            true,
        )
        .unwrap();
        let (m, e) = g.run(&resp, &resp[body_start..]);
        assert_eq!(m, [true, true]);
        // Lossy text of at most `max_len` bytes (each 0xFE -> U+FFFD).
        assert_eq!(e[0].chars().count(), MAX_EXTRACT_LEN);
        assert_eq!(e[1].chars().count(), DEFAULT_EXTRACT_LEN);
    }
}
