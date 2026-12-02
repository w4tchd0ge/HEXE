//! Case mapping shared by `upper-case` and `lower-case`.
//!
//! Valid UTF-8 runs are mapped with Rust's full Unicode mapping (lengths may
//! change: `ß` → `SS`); invalid bytes pass through unchanged. `ascii_only`
//! maps only `A–Z`/`a–z`, because Unicode case mapping is itself a filter
//! bypass vector (`ſ` → `S`, Kelvin `K` → `k`) a tester may want to avoid.
//!
//! `upper-case` also has CyberChef's scope: every letter, or only the first
//! letter of each word, sentence or paragraph. A word is a run of letters,
//! digits and `_` (Unicode); a sentence starts at the start of the input
//! and after a full stop, a paragraph at the start and after a line feed,
//! each followed by any whitespace. A byte that is not valid UTF-8 is
//! neither a word character nor whitespace.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ops::{parse_args, ArgKind, ArgSpec, ArgsError, Capped, Choice, OpError, Operation};

/// Arguments of both case operations (`scope` is `upper-case`'s alone).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Args {
    ascii_only: bool,
    scope: String,
}

impl Default for Args {
    fn default() -> Self {
        Self {
            ascii_only: false,
            scope: "all".to_owned(),
        }
    }
}

const ASCII_ONLY: ArgSpec = ArgSpec {
    key: "ascii_only",
    label: "ASCII only",
    help: "Change only the letters A-Z and a-z; others are left as they are",
    secret: false,
    required: false,
    random_len: None,
    kind: ArgKind::Bool { default: false },
};

/// The argument specs of `lower-case`.
pub(super) const ARGS: &[ArgSpec] = &[ASCII_ONLY];

/// The argument specs of `upper-case`.
pub(super) const UPPER_ARGS: &[ArgSpec] = &[
    ArgSpec {
        key: "scope",
        label: "Scope",
        help: "Every letter, or the first letter of each word, sentence or paragraph.",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: &[
                Choice {
                    value: "all",
                    label: "All",
                },
                Choice {
                    value: "word",
                    label: "Word",
                },
                Choice {
                    value: "sentence",
                    label: "Sentence",
                },
                Choice {
                    value: "paragraph",
                    label: "Paragraph",
                },
            ],
            default: "all",
        },
    },
    ASCII_ONLY,
];

/// Which way to map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    /// Upper case.
    Upper,
    /// Lower case.
    Lower,
}

/// Which letters are mapped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    /// Every letter.
    All,
    /// The first letter of each word.
    Word,
    /// The first letter after the start and after each full stop.
    Sentence,
    /// The first letter after the start and after each line feed.
    Paragraph,
}

/// A built case operation.
#[derive(Debug, Clone, Copy)]
pub(super) struct CaseOp {
    id: &'static str,
    target: Target,
    scope: Scope,
    ascii_only: bool,
}

/// Builds a case operation from its arguments.
pub(super) fn build(
    id: &'static str,
    target: Target,
    args: &Value,
) -> Result<Box<dyn Operation>, ArgsError> {
    let specs = match target {
        Target::Upper => UPPER_ARGS,
        Target::Lower => ARGS,
    };
    let Args { ascii_only, scope } = parse_args(specs, args)?;
    Ok(Box::new(CaseOp {
        id,
        target,
        scope: match scope.as_str() {
            "word" => Scope::Word,
            "sentence" => Scope::Sentence,
            "paragraph" => Scope::Paragraph,
            _ => Scope::All,
        },
        ascii_only,
    }))
}

/// A word character: a letter, a digit or `_`.
fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl CaseOp {
    /// Exact output length of mapping the valid UTF-8 text `s`. `Σ` maps
    /// to `σ` or `ς` by context; both are two bytes, so a per-character
    /// count is exact.
    fn mapped_len(&self, s: &str) -> usize {
        s.chars()
            .map(|c| match self.target {
                Target::Upper => c.to_uppercase().map(char::len_utf8).sum::<usize>(),
                Target::Lower => c.to_lowercase().map(char::len_utf8).sum::<usize>(),
            })
            .sum()
    }

    /// Appends `c` in upper case.
    fn push_upper(&self, c: char, out: &mut Capped) -> Result<(), OpError> {
        let mut buf = [0u8; 4];
        if self.ascii_only {
            return out.push(c.to_ascii_uppercase().encode_utf8(&mut buf).as_bytes());
        }
        for upper in c.to_uppercase() {
            out.push(upper.encode_utf8(&mut buf).as_bytes())?;
        }
        Ok(())
    }

    /// Upper-cases the first letter of each word, sentence or paragraph.
    fn capitalise(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        let mut out = Capped::new(limit, input.len());
        // Inside a word; and whether the next word starts a sentence or a
        // paragraph (the input's start does).
        let (mut in_word, mut armed) = (false, true);
        for chunk in input.utf8_chunks() {
            for c in chunk.valid().chars() {
                let word = is_word(c);
                let starts = word
                    && !in_word
                    && match self.scope {
                        Scope::Word => true,
                        _ => armed,
                    };
                if starts {
                    self.push_upper(c, &mut out)?;
                } else {
                    let mut buf = [0u8; 4];
                    out.push(c.encode_utf8(&mut buf).as_bytes())?;
                }
                let trigger = match self.scope {
                    Scope::Sentence => c == '.',
                    Scope::Paragraph => c == '\n',
                    _ => false,
                };
                // Whitespace after a trigger keeps it; anything else ends it.
                armed = trigger || (armed && c.is_whitespace());
                in_word = word;
            }
            if !chunk.invalid().is_empty() {
                out.push(chunk.invalid())?;
                (in_word, armed) = (false, false);
            }
        }
        Ok(out.into_inner())
    }
}

impl Operation for CaseOp {
    fn id(&self) -> &'static str {
        self.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        if self.scope != Scope::All {
            return self.capitalise(input, limit);
        }
        if self.ascii_only {
            if input.len() > limit {
                return Err(OpError::OutputTooLarge { limit });
            }
            let mut out = input.to_vec();
            match self.target {
                Target::Upper => out.make_ascii_uppercase(),
                Target::Lower => out.make_ascii_lowercase(),
            }
            return Ok(out);
        }
        // Size first (a cheap pass, no allocation), then map: the output
        // never grows past the limit.
        let len = input.utf8_chunks().fold(0usize, |n, chunk| {
            n.saturating_add(self.mapped_len(chunk.valid()))
                .saturating_add(chunk.invalid().len())
        });
        if len > limit {
            return Err(OpError::OutputTooLarge { limit });
        }
        let mut out = Capped::new(limit, len);
        for chunk in input.utf8_chunks() {
            let mapped = match self.target {
                Target::Upper => chunk.valid().to_uppercase(),
                Target::Lower => chunk.valid().to_lowercase(),
            };
            out.push(mapped.as_bytes())?;
            out.push(chunk.invalid())?;
        }
        Ok(out.into_inner())
    }
}
