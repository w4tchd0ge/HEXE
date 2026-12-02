//! `sql-beautify`: SQL laid out by the `sqlformat` crate.
//!
//! `sqlformat` cannot be cancelled once called and its tokeniser re-reads
//! the rest of the input at some tokens (upper-casing it to match keywords),
//! so its time is quadratic in the worst case: the input is capped at
//! [`MAX_INPUT`] before the call, the declared cost is quadratic (and its
//! declared memory keeps every call off the UI thread's inline budget), and
//! the call is contained, since the crate indexes and unwraps internally.
//! Its output grows with nesting depth times lines (every line is indented
//! per open block), so the depth is capped at [`MAX_DEPTH`] before the call
//! too (`sql_lex::max_depth`).

use serde_json::Value;

use super::common::{indent, typed};
use super::sql_lex;
use crate::contain::contained;
use crate::ops::{check_len, ArgSpec, ArgsError, Cost, OpCx, OpError, OpGroup, OpSpec, Operation};

/// Largest input accepted, in bytes: its quadratic cost, 2^24 units, stays
/// under the uncancellable-call ceiling (`ops::UNCANCELLABLE_WORK`, 2^25).
pub(super) const MAX_INPUT: usize = 16 * 1024;

/// Deepest nesting of parentheses and `CASE` accepted (each level indents
/// every line inside it, so the output grows with depth times lines).
pub(super) const MAX_DEPTH: usize = 64;

/// Longest indent string, in bytes.
const MAX_INDENT: usize = 16;

const ARGS: &[ArgSpec] = &[indent(
    "indent",
    "A tab indents with tabs; anything else with that many spaces",
    MAX_INDENT,
    "\\t",
)];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "sql-beautify",
    help: "Lay SQL out on indented lines",
    description: "Puts each clause of an SQL query on its own line and indents its arguments, with the sqlformat crate (generic dialect, keyword case kept). The indent follows CyberChef: exactly one tab indents with tabs, any other string with as many spaces as it has bytes (empty: 4). The input must be UTF-8 (NotUtf8 otherwise) and at most 16 KiB and nested at most 64 parentheses or CASE blocks deep, since the formatter cannot be interrupted and is quadratic at worst. The indent may be at most 16 bytes. CyberChef uses the sql-formatter JavaScript library (MySQL dialect), so line breaks can differ for constructs the two libraries know differently.",
    title: "SQL beautify",
    group: OpGroup::Formats,
    names: &["SQL Beautify"],
    keywords: &["pretty", "format", "indent", "prettify", "query"],
    args: ARGS,
    build,
    summary: None,
};

/// A built `sql-beautify`.
#[derive(Debug, Clone, Copy)]
struct Beautify {
    indent: sqlformat::Indent,
    /// Bytes one level of indent writes.
    width: usize,
}

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ARGS, args)?;
    let written = args.bytes("indent");
    // CyberChef: tabs only for exactly "\t"; otherwise spaces, as many as
    // the string is long, 4 when it is empty.
    let indent = if written == b"\t" {
        sqlformat::Indent::Tabs
    } else if written.is_empty() {
        sqlformat::Indent::Spaces(4)
    } else {
        // MAX_INDENT fits a u8; the spec caps the length at build.
        sqlformat::Indent::Spaces(u8::try_from(written.len()).unwrap_or(u8::MAX))
    };
    let width = match indent {
        sqlformat::Indent::Tabs => 1,
        sqlformat::Indent::Spaces(n) => usize::from(n),
    };
    Ok(Box::new(Beautify { indent, width }))
}

/// Quadratic work, one unit per 16 byte-steps of a re-read of the rest of
/// the input per byte: measured in release (TX-T2R, `sql_beautify_timings`)
/// 16 KiB of `a,` takes 491 ms, `$$` 351 ms, `(a),` 245 ms, i.e. at most
/// about 29 ns per declared unit against the ~50 ns the ceiling assumes;
/// memory for the tokens and an output of up to one
/// line per input byte, each indented at most [`MAX_DEPTH`] levels.
fn cost(input_len: usize, width: usize) -> Cost {
    let n = u64::try_from(input_len).unwrap_or(u64::MAX);
    let line =
        u64::try_from(MAX_DEPTH.saturating_mul(width).saturating_add(64)).unwrap_or(u64::MAX);
    Cost {
        work: (n.saturating_mul(n) / 16).saturating_add(Cost::linear(input_len).work),
        memory: n.saturating_mul(line),
    }
}

impl Operation for Beautify {
    fn id(&self) -> &'static str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        cx.check()?;
        if input.len() > MAX_INPUT {
            return Err(OpError::Refused(
                "SQL beautify input is over 16 KiB".to_owned(),
            ));
        }
        if sql_lex::max_depth(input) > MAX_DEPTH {
            return Err(OpError::Refused(format!(
                "SQL nested deeper than {MAX_DEPTH} parentheses or CASE blocks"
            )));
        }
        let text = std::str::from_utf8(input).map_err(|e| OpError::NotUtf8 {
            offset: e.valid_up_to(),
        })?;
        let options = sqlformat::FormatOptions {
            indent: self.indent,
            ..sqlformat::FormatOptions::default()
        };
        let out = contained(|| sqlformat::format(text, &sqlformat::QueryParams::None, &options))
            .map_err(|panic| {
                OpError::Refused(format!("the SQL formatter failed on this input: {panic}"))
            })?;
        check_len(out.into_bytes(), cx.limit)
    }

    fn cost(&self, input_len: usize) -> Cost {
        cost(input_len, self.width)
    }
}
