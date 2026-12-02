//! `find-replace`: one engine for plain-text and regex Find & replace
//! (docs/ux/cauldron.md §14.4), shared by recipes and the Kate-style
//! "Find and replace in selection" dialog so the two never disagree.
//!
//! - Plain text is `regex::escape(find)`, so case and whole word behave the
//!   same in both modes. The engine is `regex::bytes` with Unicode on
//!   (matches UTF-8 text; invalid bytes are reachable with `(?-u:\xFF)`),
//!   linear time, compiled size capped.
//! - Whole word wraps the pattern as `\b(?:…)\b`; `global = false`
//!   replaces the first match only; empty matches follow `replace_all`.
//! - Plain text is literal in **both** fields. In regex mode the
//!   replacement understands `$0`–`$n` (digits only: `$1a` is group 1 then
//!   `a`), `${n}` / `${name}`, `$$`, and `\n \r \t \0 \\ \xNN`; a reference
//!   to a group the pattern lacks is refused when building.
//! - An empty Find passes the input through with the warning
//!   `Find is empty`.
//! - `multiline` makes `^` and `$` match at every line and `dot_all` lets
//!   `.` match a line feed (regex mode; CyberChef's Multiline matching and
//!   Dot matches all). `extended` is CyberChef's Extended search for plain
//!   text: `\n \r \t \0 \\ \xNN` in Find and in Replace are escapes, so a
//!   plain search can name any byte. All three are off by default.

use regex::bytes::{Captures, Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::lines::flag;
use crate::ops::{
    parse_args, ArgKind, ArgSpec, ArgsError, ByteFormat, Capped, Cost, OpError, OpGroup, OpSpec,
    Operation,
};

/// Cap on the Find and Replace texts (recipe format caps, §14.5).
pub const MAX_TEXT: usize = 64 * 1024;
/// Cap on a regex pattern (the plain-text cap is [`MAX_TEXT`]).
pub const MAX_PATTERN: usize = 4 * 1024;
/// Compiled-size cap for a regex pattern.
const REGEX_SIZE_LIMIT: usize = 1024 * 1024;
/// Compiled-size cap for an escaped plain-text pattern: a 64 KiB literal
/// needs more than a regex's 1 MiB, and a literal cannot blow up.
const LITERAL_SIZE_LIMIT: usize = 16 * 1024 * 1024;

/// The warning shown while Find is empty.
pub const FIND_IS_EMPTY: &str = "Find is empty";

/// Arguments of `find-replace`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Args {
    pub(super) find: String,
    pub(super) replace: String,
    pub(super) regex: bool,
    pub(super) case_sensitive: bool,
    pub(super) whole_word: bool,
    pub(super) global: bool,
    pub(super) multiline: bool,
    pub(super) dot_all: bool,
    pub(super) extended: bool,
}

impl Default for Args {
    fn default() -> Self {
        Self {
            find: String::new(),
            replace: String::new(),
            regex: false,
            case_sensitive: true,
            whole_word: false,
            global: true,
            multiline: false,
            dot_all: false,
            extended: false,
        }
    }
}

const ARGS: &[ArgSpec] = &[
    ArgSpec {
        key: "find",
        label: "Find",
        help: "The text or regular expression to look for; empty leaves the input as it is",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Text {
            max: MAX_TEXT,
            default: "",
        },
    },
    ArgSpec {
        key: "replace",
        label: "Replace",
        help: "What each match becomes; with Regex, $1 or ${name} insert a group",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Text {
            max: MAX_TEXT,
            default: "",
        },
    },
    ArgSpec {
        key: "regex",
        label: "Regex",
        help: "Find is a regular expression (linear-time: no look-around, no back-references)",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default: false },
    },
    ArgSpec {
        key: "case_sensitive",
        label: "Match case",
        help: "Off: letters match either case",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default: true },
    },
    ArgSpec {
        key: "whole_word",
        label: "Whole word",
        help: "Only matches with no word character just before or after them",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default: false },
    },
    ArgSpec {
        key: "global",
        label: "Global",
        help: "Replace every match; off replaces the first only",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default: true },
    },
    flag(
        "multiline",
        "Multiline",
        "Regex: ^ and $ match at the start and end of every line.",
        false,
    ),
    flag(
        "dot_all",
        "Dot matches all",
        "Regex: . also matches a line feed.",
        false,
    ),
    flag(
        "extended",
        "Extended",
        "Plain text: \\n \\r \\t \\0 \\\\ \\xNN in Find and Replace are escapes.",
        false,
    ),
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "find-replace",
    help: "Replace text or regex matches",
    description: "Replaces matches of a plain string or a regular expression (linear-time dialect: no look-around, no back-references; an unsupported pattern is refused with its position). In regex mode the replacement understands $0-$n, ${name}, $$ and the escapes \\n \\r \\t \\0 \\\\ \\xNN; Multiline lets ^ and $ match at every line and Dot matches all lets . match a line feed. Extended makes the same escapes work in a plain Find and Replace, so a plain search can name any byte. The pattern matches UTF-8 text; bytes that are not valid UTF-8 pass through and are matched only by (?-u:\\xNN) or an Extended \\xNN.",
    title: "Find & replace",
    group: OpGroup::Text,
    names: &["Find / Replace"],
    keywords: &["regex", "sed", "substitute", "sub"],
    args: ARGS,
    build,
    summary: Some(summary),
};

/// `/pattern/ → $1` (regex) or `"text" → x` (plain), plus the flags that
/// differ from their defaults.
fn summary(args: &Value) -> String {
    let text = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or_default();
    let flag = |k: &str, d: bool| args.get(k).and_then(Value::as_bool).unwrap_or(d);
    let (find, replace) = (text("find"), text("replace"));
    let mut s = if flag("regex", false) {
        format!("/{find}/ → {replace}")
    } else {
        format!("\"{find}\" → {replace}")
    };
    if !flag("case_sensitive", true) {
        s.push_str(" · any case");
    }
    if flag("whole_word", false) {
        s.push_str(" · whole word");
    }
    if !flag("global", true) {
        s.push_str(" · first only");
    }
    for (key, label) in [
        ("multiline", " · multiline"),
        ("dot_all", " · dot all"),
        ("extended", " · extended"),
    ] {
        if flag(key, false) {
            s.push_str(label);
        }
    }
    s
}

/// One piece of a parsed replacement.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Piece {
    /// Bytes copied as they are.
    Literal(Vec<u8>),
    /// A capture group's text (empty when it did not take part).
    Group(usize),
}

/// A built Find & replace.
#[derive(Debug, Clone)]
pub struct FindReplace {
    /// `None` while Find is empty (pass-through).
    regex: Option<Regex>,
    template: Vec<Piece>,
    global: bool,
}

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args: Args = parse_args(ARGS, args)?;
    Ok(Box::new(FindReplace::new(&args)?))
}

impl FindReplace {
    /// Builds from validated arguments: compiles the pattern and parses the
    /// replacement, so applying can only fail on output size.
    fn new(args: &Args) -> Result<Self, ArgsError> {
        if args.find.is_empty() {
            if args.extended && !args.regex {
                // Still validated, so a bad escape shows before Find is typed.
                unescape("replace", &args.replace)?;
            }
            return Ok(Self {
                regex: None,
                template: Vec::new(),
                global: args.global,
            });
        }
        let regex = compile(args)?;
        let template = if args.regex {
            parse_template(&args.replace, &regex)?
        } else if args.extended {
            vec![Piece::Literal(unescape("replace", &args.replace)?)]
        } else {
            vec![Piece::Literal(args.replace.as_bytes().to_vec())]
        };
        Ok(Self {
            regex: Some(regex),
            template,
            global: args.global,
        })
    }

    /// Number of matches in `input` (what the Find and replace dialog
    /// counts); 0 while Find is empty.
    pub fn count_matches(&self, input: &[u8]) -> usize {
        match &self.regex {
            Some(re) if self.global => re.find_iter(input).count(),
            Some(re) => usize::from(re.is_match(input)),
            None => 0,
        }
    }

    /// Appends the replacement for one match to `out`.
    fn expand(&self, caps: &Captures<'_>, out: &mut Capped) -> Result<(), OpError> {
        for piece in &self.template {
            match piece {
                Piece::Literal(bytes) => out.push(bytes)?,
                Piece::Group(i) => {
                    if let Some(m) = caps.get(*i) {
                        out.push(m.as_bytes())?;
                    }
                }
            }
        }
        Ok(())
    }
}

impl Operation for FindReplace {
    fn id(&self) -> &'static str {
        SPEC.id
    }

    /// Linear in the input, scaled by the size of the pattern (a regex
    /// program grows with it), as `filter`, `count-occurrences` and the
    /// extractors charge theirs.
    fn cost(&self, input_len: usize) -> Cost {
        let scale = self.regex.as_ref().map_or(1, |re| {
            u64::try_from(re.as_str().len() / 256)
                .unwrap_or(u64::MAX)
                .saturating_add(1)
        });
        Cost {
            work: Cost::linear(input_len).work.saturating_mul(scale),
            memory: 0,
        }
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        let Some(re) = &self.regex else {
            return crate::ops::check_len(input.to_vec(), limit);
        };
        let mut out = Capped::new(limit, input.len());
        let mut last = 0;
        for caps in re.captures_iter(input) {
            // Group 0 always takes part in a match.
            let Some(m) = caps.get(0) else { continue };
            out.push(input.get(last..m.start()).unwrap_or_default())?;
            self.expand(&caps, &mut out)?;
            last = m.end();
            if !self.global {
                break;
            }
        }
        out.push(input.get(last..).unwrap_or_default())?;
        Ok(out.into_inner())
    }

    fn warning(&self) -> Option<&'static str> {
        self.regex.is_none().then_some(FIND_IS_EMPTY)
    }
}

/// Builds the public handle for the dialog (N5) from JSON arguments.
pub fn build_find_replace(args: &Value) -> Result<FindReplace, ArgsError> {
    let args: Args = parse_args(ARGS, args)?;
    FindReplace::new(&args)
}

/// Compiles Find (non-empty) with the options.
fn compile(args: &Args) -> Result<Regex, ArgsError> {
    let (core, size_limit) = if args.regex {
        if args.find.len() > MAX_PATTERN {
            return Err(ArgsError::TooLong {
                key: "find".to_owned(),
                max: MAX_PATTERN,
            });
        }
        // The user's own pattern is checked alone first, so error offsets
        // point into what they typed and wrapping cannot change its meaning.
        check_syntax(args)?;
        (args.find.clone(), REGEX_SIZE_LIMIT)
    } else if args.extended {
        (
            literal_pattern(&unescape("find", &args.find)?),
            LITERAL_SIZE_LIMIT,
        )
    } else {
        (regex::escape(&args.find), LITERAL_SIZE_LIMIT)
    };
    let pattern = if args.whole_word {
        format!(r"\b(?:{core})\b")
    } else {
        core
    };
    RegexBuilder::new(&pattern)
        .case_insensitive(!args.case_sensitive)
        .multi_line(args.regex && args.multiline)
        .dot_matches_new_line(args.regex && args.dot_all)
        .unicode(true)
        .size_limit(size_limit)
        .dfa_size_limit(size_limit)
        .build()
        .map_err(|e| match e {
            regex::Error::CompiledTooBig(_) => {
                ArgsError::Regex("pattern is too large once compiled".to_owned())
            }
            // `check_syntax` passed, so this is rare; keep the first line.
            other => ArgsError::Regex(
                other
                    .to_string()
                    .lines()
                    .rfind(|l| l.starts_with("error:"))
                    .map_or_else(
                        || "invalid pattern".to_owned(),
                        |l| l.trim_start_matches("error:").trim().to_owned(),
                    ),
            ),
        })
}

/// Reads the Extended text of argument `key` as bytes; the error names the
/// argument and the character index of the bad escape.
fn unescape(key: &str, text: &str) -> Result<Vec<u8>, ArgsError> {
    ByteFormat::Escaped
        .decode(text)
        .map_err(|reason| ArgsError::Invalid {
            key: key.to_owned(),
            reason,
        })
}

/// A pattern that matches exactly `bytes`: the escaped text when they are
/// UTF-8 (so ignoring case and whole word work on characters, as for a
/// plain Find), else byte by byte.
fn literal_pattern(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => regex::escape(text),
        Err(_) => {
            let hex: String = bytes.iter().map(|b| format!("\\x{b:02X}")).collect();
            format!("(?-u:{hex})")
        }
    }
}

/// Parses and translates the regex Find with `regex-syntax` to turn a syntax
/// error into `unclosed group at 7` (byte offset into the pattern).
fn check_syntax(args: &Args) -> Result<(), ArgsError> {
    let (pattern, case_insensitive) = (args.find.as_str(), !args.case_sensitive);
    let ast = regex_syntax::ast::parse::Parser::new()
        .parse(pattern)
        .map_err(|e| ArgsError::Regex(format!("{} at {}", e.kind(), e.span().start.offset)))?;
    regex_syntax::hir::translate::TranslatorBuilder::new()
        .utf8(false)
        .unicode(true)
        .case_insensitive(case_insensitive)
        .multi_line(args.multiline)
        .dot_matches_new_line(args.dot_all)
        .build()
        .translate(pattern, &ast)
        .map_err(|e| ArgsError::Regex(format!("{} at {}", e.kind(), e.span().start.offset)))?;
    Ok(())
}

/// Parses a regex-mode replacement against the compiled pattern.
fn parse_template(src: &str, re: &Regex) -> Result<Vec<Piece>, ArgsError> {
    // `captures_len` counts group 0.
    let groups = re.captures_len().saturating_sub(1);
    let bytes = src.as_bytes();
    let mut pieces = Vec::new();
    let mut lit = Vec::new();
    let mut i = 0;
    let group = |n: usize, reference: String| {
        if n > groups {
            Err(ArgsError::MissingGroup { reference, groups })
        } else {
            Ok(Piece::Group(n))
        }
    };
    while let Some(&b) = bytes.get(i) {
        match b {
            b'$' => {
                let rest = bytes.get(i + 1..).unwrap_or_default();
                match rest.first() {
                    Some(b'$') => {
                        lit.push(b'$');
                        i += 2;
                    }
                    Some(b'0'..=b'9') => {
                        let len = rest.iter().take_while(|c| c.is_ascii_digit()).count();
                        let digits = src.get(i + 1..i + 1 + len).unwrap_or_default();
                        let reference = format!("${digits}");
                        // More digits than any pattern can have groups.
                        let n = digits.parse::<usize>().unwrap_or(usize::MAX);
                        flush(&mut pieces, &mut lit);
                        pieces.push(group(n, reference)?);
                        i += 1 + len;
                    }
                    Some(b'{') => {
                        let Some(close) = rest.iter().position(|&c| c == b'}') else {
                            return Err(ArgsError::Replace(format!("unclosed ${{ at {i}")));
                        };
                        let name = src.get(i + 2..i + 1 + close).unwrap_or_default();
                        flush(&mut pieces, &mut lit);
                        pieces.push(named_group(name, re, groups, i)?);
                        i += 2 + close;
                    }
                    _ => {
                        return Err(ArgsError::Replace(format!(
                            "lone $ at {i} (write $$ for a dollar sign)"
                        )))
                    }
                }
            }
            b'\\' => {
                let (byte, used) = parse_escape(bytes.get(i + 1..).unwrap_or_default())
                    .ok_or_else(|| ArgsError::Replace(format!("unknown escape at {i}")))?;
                lit.push(byte);
                i += 1 + used;
            }
            _ => {
                lit.push(b);
                i += 1;
            }
        }
    }
    flush(&mut pieces, &mut lit);
    Ok(pieces)
}

/// `${…}`: a number or a group name.
fn named_group(name: &str, re: &Regex, groups: usize, at: usize) -> Result<Piece, ArgsError> {
    if name.is_empty() {
        return Err(ArgsError::Replace(format!("empty ${{}} at {at}")));
    }
    if name.bytes().all(|c| c.is_ascii_digit()) {
        let n = name.parse::<usize>().unwrap_or(usize::MAX);
        if n > groups {
            return Err(ArgsError::MissingGroup {
                reference: format!("${{{name}}}"),
                groups,
            });
        }
        return Ok(Piece::Group(n));
    }
    re.capture_names()
        .position(|n| n == Some(name))
        .map(Piece::Group)
        .ok_or_else(|| ArgsError::MissingName {
            name: name.to_owned(),
        })
}

/// One escape after `\`: the byte and how many bytes it used.
fn parse_escape(rest: &[u8]) -> Option<(u8, usize)> {
    Some(match rest.first()? {
        b'n' => (b'\n', 1),
        b'r' => (b'\r', 1),
        b't' => (b'\t', 1),
        b'0' => (0, 1),
        b'\\' => (b'\\', 1),
        b'x' => {
            let hi = hex_val(*rest.get(1)?)?;
            let lo = hex_val(*rest.get(2)?)?;
            (hi << 4 | lo, 3)
        }
        _ => return None,
    })
}

fn hex_val(c: u8) -> Option<u8> {
    char::from(c)
        .to_digit(16)
        .and_then(|d| u8::try_from(d).ok())
}

/// Moves pending literal bytes into `pieces`.
fn flush(pieces: &mut Vec<Piece>, lit: &mut Vec<u8>) {
    if !lit.is_empty() {
        pieces.push(Piece::Literal(std::mem::take(lit)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(args: Value, input: &[u8]) -> Vec<u8> {
        build(&args).unwrap().apply(input).unwrap()
    }

    fn run_s(args: Value, input: &str) -> String {
        String::from_utf8(run(args, input.as_bytes())).unwrap()
    }

    fn err(args: Value) -> String {
        build(&args).unwrap_err().to_string()
    }

    #[test]
    fn plain_text_is_literal_in_both_fields() {
        let a = json!({"find": "a.b", "replace": "$1\\n"});
        assert_eq!(run_s(a, "a.b axb a.b"), "$1\\n axb $1\\n");
    }

    #[test]
    fn regex_groups_and_escapes() {
        let a = json!({"find": r"(\w+)=(\w+)", "replace": "$2=$1", "regex": true});
        assert_eq!(run_s(a, "a=1; b=2"), "1=a; 2=b");
        let a = json!({"find": "x", "replace": r"\n\r\t\\\x41\0", "regex": true});
        assert_eq!(run(a, b"x"), b"\n\r\t\\A\0");
        let a = json!({"find": "x", "replace": "$$0", "regex": true});
        assert_eq!(run_s(a, "x"), "$0");
        let a = json!({"find": "(x)", "replace": "$0$1a${1}b", "regex": true});
        assert_eq!(run_s(a, "x"), "xxaxb");
    }

    #[test]
    fn group_ten_and_names() {
        let find = "(a)(b)(c)(d)(e)(f)(g)(h)(i)(j)";
        let a = json!({"find": find, "replace": "$10|$1", "regex": true});
        assert_eq!(run_s(a, "abcdefghij"), "j|a");
        let a = json!({"find": "(?P<k>\\w+)", "replace": "<${k}>", "regex": true});
        assert_eq!(run_s(a, "hi there"), "<hi> <there>");
    }

    #[test]
    fn unmatched_optional_group_is_empty() {
        let a = json!({"find": "a(b)?", "replace": "[$1]", "regex": true});
        assert_eq!(run_s(a, "a ab"), "[] [b]");
    }

    #[test]
    fn missing_groups_refused_at_build() {
        let e = err(json!({"find": "(a)(b)", "replace": "$3", "regex": true}));
        assert_eq!(e, "$3: the pattern has 2 groups");
        let e = err(json!({"find": "(a)", "replace": "${2}", "regex": true}));
        assert_eq!(e, "${2}: the pattern has 1 group");
        let e = err(json!({"find": "a", "replace": "${x}", "regex": true}));
        assert_eq!(e, "${x}: the pattern has no group named \"x\"");
        let e = err(json!({"find": "a", "replace": "$99999999999999999999999", "regex": true}));
        assert!(e.contains("the pattern has 0 groups"), "{e}");
    }

    #[test]
    fn bad_templates_refused() {
        for (replace, want) in [
            ("a$", "replace: lone $ at 1 (write $$ for a dollar sign)"),
            ("$x", "replace: lone $ at 0 (write $$ for a dollar sign)"),
            ("${1", "replace: unclosed ${ at 0"),
            ("${}", "replace: empty ${} at 0"),
            (r"\q", "replace: unknown escape at 0"),
            (r"\x4", "replace: unknown escape at 0"),
        ] {
            let e = err(json!({"find": "a", "replace": replace, "regex": true}));
            assert_eq!(e, want, "{replace}");
        }
    }

    #[test]
    fn regex_syntax_errors_name_the_offset() {
        assert_eq!(
            err(json!({"find": "abc(def", "regex": true})),
            "regex: unclosed group at 3"
        );
        let e = err(json!({"find": "a(?=b)", "regex": true}));
        assert!(e.starts_with("regex: look-around"), "{e}");
        assert_eq!(
            build(&json!({"find": "(", "regex": true}))
                .unwrap_err()
                .key(),
            Some("find")
        );
    }

    #[test]
    fn caps() {
        let long = "a".repeat(MAX_PATTERN + 1);
        assert_eq!(
            err(json!({"find": long, "regex": true})),
            "find: over 4 KiB"
        );
        // A literal may be longer than a regex pattern.
        let lit = "a".repeat(MAX_TEXT);
        assert!(build(&json!({"find": lit})).is_ok());
        let over = "a".repeat(MAX_TEXT + 1);
        assert_eq!(err(json!({"find": over})), "find: over 64 KiB");
        let e = err(json!({"find": r"\w{1000}{1000}", "regex": true}));
        assert!(e.starts_with("regex: "), "{e}");
    }

    #[test]
    fn case_whole_word_and_first_only() {
        let a = json!({"find": "cat", "replace": "dog", "case_sensitive": false});
        assert_eq!(run_s(a, "Cat CAT cat"), "dog dog dog");
        let a = json!({"find": "cat", "replace": "dog", "whole_word": true});
        assert_eq!(run_s(a, "cat cats bobcat cat."), "dog cats bobcat dog.");
        let a = json!({"find": "a|b", "replace": "-", "regex": true, "whole_word": true});
        assert_eq!(run_s(a, "a ab b"), "- ab -");
        let a = json!({"find": "x", "replace": "y", "global": false});
        assert_eq!(run_s(a, "xxx"), "yxx");
    }

    #[test]
    fn empty_matches_follow_replace_all() {
        let a = json!({"find": "", "replace": "-"});
        let op = build(&a).unwrap();
        assert_eq!(op.apply(b"ab").unwrap(), b"ab");
        assert_eq!(op.warning(), Some(FIND_IS_EMPTY));
        let a = json!({"find": "x*", "replace": "-", "regex": true});
        assert_eq!(run_s(a.clone(), "abc"), "-a-b-c-");
        assert_eq!(
            run_s(a, "abc"),
            regex::Regex::new("x*").unwrap().replace_all("abc", "-")
        );
    }

    #[test]
    fn invalid_utf8_input_and_byte_patterns() {
        let a = json!({"find": "é", "replace": "e"});
        assert_eq!(run(a, b"\xFF\xC3\xA9\xFE"), b"\xFFe\xFE");
        let a = json!({"find": r"(?-u:\xFF)", "replace": r"\x00", "regex": true});
        assert_eq!(run(a, b"a\xFFb"), b"a\x00b");
    }

    #[test]
    fn output_cap_refused_while_building() {
        let a = json!({"find": "a", "replace": "x".repeat(1000)});
        let op = build(&a).unwrap();
        assert_eq!(
            op.apply_within(&[b'a'; 100], 50_000),
            Err(OpError::OutputTooLarge { limit: 50_000 })
        );
        assert_eq!(op.apply_within(&[b'a'; 50], 50_000).unwrap().len(), 50_000);
    }

    #[test]
    fn count_matches() {
        let fr = build_find_replace(&json!({"find": "a"})).unwrap();
        assert_eq!(fr.count_matches(b"banana"), 3);
        let fr = build_find_replace(&json!({"find": "a", "global": false})).unwrap();
        assert_eq!(fr.count_matches(b"banana"), 1);
        let fr = build_find_replace(&json!({})).unwrap();
        assert_eq!(fr.count_matches(b"banana"), 0);
    }

    #[test]
    fn summaries() {
        assert_eq!(
            summary(&json!({"find": "^a(.)", "replace": "$1", "regex": true})),
            "/^a(.)/ → $1"
        );
        assert_eq!(
            summary(
                &json!({"find": "a", "replace": "b", "global": false, "case_sensitive": false})
            ),
            "\"a\" → b · any case · first only"
        );
    }
}
