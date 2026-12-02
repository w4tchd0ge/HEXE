//! `diff`: compare two samples held in one input and write what changed.
//!
//! The input is the two samples with the sample delimiter between them
//! (exactly one occurrence). They are compared by character, word or line
//! with the Comparer's bounded Myers diff ([`crate::compare::myers`]); the
//! result is plain text, never HTML:
//!
//! - by character and by word the second sample is written out with the
//!   changes inline, removed text as `[-removed-]` and added text as
//!   `{+added+}` (the `wdiff` notation), where CyberChef shows red and green
//!   highlights;
//! - by line every line gets a one-byte prefix, `-` removed, `+` added,
//!   space unchanged, as in a unified diff without its headers.
//!
//! The markers are not escaped: input that already contains them stays as
//! it is. Tokens are compared as bytes; a byte that is not valid UTF-8 is a
//! character of its own and is written through unchanged.
//!
//! The diff keeps the Comparer's limits (8 MiB and 1,000,000 tokens per
//! sample, [`MAX_WORK`] work units; by word, the whitespace between two
//! words is a token as well). When the work budget runs out the
//! operation fails; it never writes the coarse diff the Comparer falls
//! back to.

use std::collections::HashMap;
use std::ops::Range;

use memchr::memmem;
use serde_json::Value;

use super::lines::{flag, slice, wide, Splitter, Ticker, MAX_DELIMITER};
use crate::compare::{myers, word_tokens, MAX_INPUT, MAX_TOKENS, MAX_WORK};
use crate::ops::{
    format_size, ArgKind, ArgSpec, Args, ArgsError, ByteFormat, Capped, Choice, Cost, OpCx,
    OpError, OpGroup, OpSpec, Operation,
};

/// Bytes held per token: its range, its id and its entry in the intern
/// table (with the table's spare room).
const BYTES_PER_TOKEN: u64 = 72;
/// Most entries of the two diagonal vectors of the diff, together.
const MAX_DIAGONALS: usize = 4 * myers::D_LIMIT + 6;

const ARGS: &[ArgSpec] = &[
    ArgSpec {
        key: "sample_delimiter",
        label: "Sample delimiter",
        help: "Bytes between the two samples (\\n \\r \\t \\0 \\\\ \\xNN are escapes); must occur exactly once.",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bytes {
            max: MAX_DELIMITER,
            formats: &[
                ByteFormat::Escaped,
                ByteFormat::Utf8,
                ByteFormat::Hex,
                ByteFormat::Base64,
            ],
            default_format: ByteFormat::Escaped,
            default: "\\n\\n",
        },
    },
    ArgSpec {
        key: "by",
        label: "Diff by",
        help: "Character and word write changes inline as [-removed-]{+added+}; line prefixes each line with -, + or a space.",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: &[
                Choice {
                    value: "character",
                    label: "Character",
                },
                Choice {
                    value: "word",
                    label: "Word",
                },
                Choice {
                    value: "line",
                    label: "Line",
                },
            ],
            default: "character",
        },
    },
    flag(
        "show_added",
        "Show added",
        "Write what only the second sample has.",
        true,
    ),
    flag(
        "show_removed",
        "Show removed",
        "Write what only the first sample has.",
        true,
    ),
    flag(
        "show_subtraction",
        "Show subtraction",
        "Write the changes only, without the unchanged text.",
        false,
    ),
];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "diff",
    title: "Diff",
    group: OpGroup::Text,
    help: "Compare two samples and mark the differences",
    description: "Compares two samples that are in the input with the sample delimiter between them (a blank line by default), by character, word or line. The output is plain text: where CyberChef shows coloured HTML, HEXE writes removed text as [-removed-] and added text as {+added+} inside the unchanged text, and by line prefixes every line with - (removed), + (added) or a space (unchanged). Show subtraction leaves the unchanged text out. The markers are not escaped. Samples are compared as bytes; a byte that is not valid UTF-8 is a character of its own and is written through. Limits per sample: 8 MiB and 1,000,000 characters, lines, or words and the spaces between them; samples that differ too much to compare within the work budget are refused with an error instead of a rough diff.",
    names: &[],
    keywords: &["compare", "difference", "changes", "delta", "wdiff", "patch"],
    args: ARGS,
    build,
    summary: None,
};

/// What the samples are cut into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum By {
    Character,
    Word,
    Line,
}

/// One stretch of the result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Equal,
    Removed,
    Added,
}

/// A built `diff`.
#[derive(Debug, Clone)]
pub(super) struct Diff {
    delimiter: Vec<u8>,
    by: By,
    show_added: bool,
    show_removed: bool,
    show_subtraction: bool,
    /// Work budget of the diff ([`MAX_WORK`]; tests lower it).
    pub(super) max_work: u64,
}

fn build(raw: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    build_diff(raw).map(|op| Box::new(op) as Box<dyn Operation>)
}

/// Builds the operation itself (tests lower its work budget).
pub(super) fn build_diff(raw: &Value) -> Result<Diff, ArgsError> {
    let args = Args::parse(ARGS, raw)?;
    let delimiter = args.bytes("sample_delimiter").to_vec();
    if delimiter.is_empty() {
        return Err(ArgsError::Invalid {
            key: "sample_delimiter".to_owned(),
            reason: "the delimiter is empty".to_owned(),
        });
    }
    Ok(Diff {
        delimiter,
        by: match args.choice("by") {
            "word" => By::Word,
            "line" => By::Line,
            _ => By::Character,
        },
        show_added: args.flag("show_added"),
        show_removed: args.flag("show_removed"),
        show_subtraction: args.flag("show_subtraction"),
        max_work: MAX_WORK,
    })
}

fn too_many(what: &str) -> OpError {
    OpError::Refused(format!(
        "a sample has more than {MAX_TOKENS} {what} to compare"
    ))
}

impl Diff {
    /// The two samples of `input`.
    fn samples<'a>(&self, input: &'a [u8]) -> Result<(&'a [u8], &'a [u8]), OpError> {
        let mut found = memmem::find_iter(input, &self.delimiter);
        let Some(at) = found.next() else {
            return Err(OpError::Refused(
                "one sample only: the sample delimiter does not occur in the input".to_owned(),
            ));
        };
        if let Some(again) = found.next() {
            return Err(OpError::Invalid {
                offset: again,
                message: "more than two samples: the sample delimiter occurs again".to_owned(),
            });
        }
        let (first, rest) = input.split_at_checked(at).unwrap_or((input, &[]));
        let second = rest.get(self.delimiter.len()..).unwrap_or_default();
        for sample in [first, second] {
            if sample.len() > MAX_INPUT {
                return Err(OpError::Refused(format!(
                    "a sample is over {}",
                    format_size(MAX_INPUT)
                )));
            }
        }
        Ok((first, second))
    }

    /// The tokens of `sample` as byte ranges. Characters and words cover
    /// the sample without gaps; lines leave out the line feeds.
    fn tokens(
        &self,
        sample: &[u8],
        ticker: &mut Ticker<'_, '_>,
    ) -> Result<Vec<Range<usize>>, OpError> {
        let (splitter, what) = match self.by {
            By::Character => (Splitter::new(b""), "characters"),
            By::Line => (Splitter::new(b"\n"), "lines"),
            By::Word => {
                // The Comparer's words; the whitespace between them is a
                // token too, so that the samples can be written out again.
                // The cap counts both.
                let what = "words and spaces";
                let words = word_tokens(sample, MAX_TOKENS).ok_or_else(|| too_many(what))?;
                let mut out = Vec::with_capacity(words.len().saturating_add(1));
                let mut pos = 0;
                for word in words {
                    if word.start > pos {
                        out.push(pos..word.start);
                    }
                    pos = word.end;
                    ticker.tick(word.len() + 1)?;
                    out.push(word);
                }
                if pos < sample.len() {
                    out.push(pos..sample.len());
                }
                if out.len() > MAX_TOKENS {
                    return Err(too_many(what));
                }
                return Ok(out);
            }
        };
        let mut out = Vec::new();
        for range in splitter.items(sample) {
            if out.len() >= MAX_TOKENS {
                return Err(too_many(what));
            }
            ticker.tick(range.len() + 1)?;
            out.push(range);
        }
        Ok(out)
    }

    /// Writes tokens `range` of `sample` to `out` as a stretch of `kind`.
    fn emit(
        &self,
        kind: Kind,
        sample: &[u8],
        tokens: &[Range<usize>],
        range: Range<usize>,
        out: &mut Capped,
    ) -> Result<(), OpError> {
        let shown = match kind {
            Kind::Equal => !self.show_subtraction,
            Kind::Removed => self.show_removed,
            Kind::Added => self.show_added,
        };
        let part = tokens.get(range).unwrap_or_default();
        let (Some(first), Some(last), true) = (part.first(), part.last(), shown) else {
            return Ok(());
        };
        if self.by == By::Line {
            let prefix = match kind {
                Kind::Equal => b' ',
                Kind::Removed => b'-',
                Kind::Added => b'+',
            };
            for line in part {
                if out.len() > 0 {
                    out.push_byte(b'\n')?;
                }
                out.push_byte(prefix)?;
                out.push(slice(sample, line))?;
            }
            return Ok(());
        }
        // Characters and words cover their sample without gaps.
        let bytes = slice(sample, &(first.start..last.end));
        let (open, close): (&[u8], &[u8]) = match kind {
            Kind::Equal => (b"", b""),
            Kind::Removed => (b"[-", b"-]"),
            Kind::Added => (b"{+", b"+}"),
        };
        out.push(open)?;
        out.push(bytes)?;
        out.push(close)
    }
}

impl Operation for Diff {
    fn id(&self) -> &str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        cx.check()?;
        let (first, second) = self.samples(input)?;
        let mut ticker = Ticker::new(cx);
        let tokens_a = self.tokens(first, &mut ticker)?;
        let tokens_b = self.tokens(second, &mut ticker)?;
        // Equal tokens get equal ids, so the diff compares numbers. The
        // table is only looked up, never iterated: the hasher cannot change
        // the result.
        let mut table: HashMap<&[u8], u32> = HashMap::new();
        let mut intern = |sample, tokens: &[Range<usize>]| {
            tokens
                .iter()
                .map(|range| {
                    let next = u32::try_from(table.len()).unwrap_or(u32::MAX);
                    *table.entry(slice(sample, range)).or_insert(next)
                })
                .collect::<Vec<u32>>()
        };
        let ids_a = intern(first, &tokens_a);
        cx.check()?;
        let ids_b = intern(second, &tokens_b);
        cx.check()?;
        let diff = myers::diff_cancellable(&ids_a, &ids_b, self.max_work, Some(cx.cancel));
        if diff.cancelled {
            return Err(OpError::Cancelled);
        }
        cx.check()?;
        if diff.coarse {
            return Err(OpError::Refused(
                "the samples differ too much to compare within the work budget (try by word or by line, or smaller samples)"
                    .to_owned(),
            ));
        }
        let mut out = Capped::new(cx.limit, input.len());
        let mut at_b = 0;
        for (removed, added) in diff.changes {
            // Between two changes both samples hold the same tokens.
            self.emit(Kind::Equal, second, &tokens_b, at_b..added.start, &mut out)?;
            at_b = added.end;
            self.emit(Kind::Removed, first, &tokens_a, removed, &mut out)?;
            self.emit(Kind::Added, second, &tokens_b, added, &mut out)?;
            ticker.tick(64)?;
        }
        self.emit(
            Kind::Equal,
            second,
            &tokens_b,
            at_b..tokens_b.len(),
            &mut out,
        )?;
        Ok(out.into_inner())
    }

    fn cost(&self, input_len: usize) -> Cost {
        // Tokenising and interning are linear; the diff proper is bounded
        // by its own budget (and by N * D <= n^2 for small inputs).
        let n = wide(input_len);
        let search = n.saturating_mul(n).min(self.max_work) / 64;
        let tokens = input_len.min(2 * MAX_TOKENS);
        let diagonals = input_len
            .saturating_mul(2)
            .saturating_add(14)
            .min(MAX_DIAGONALS);
        Cost {
            work: Cost::linear(input_len)
                .work
                .saturating_mul(4)
                .saturating_add(search),
            memory: wide(tokens)
                .saturating_mul(BYTES_PER_TOKEN)
                .saturating_add(wide(diagonals).saturating_mul(8)),
        }
    }
}
