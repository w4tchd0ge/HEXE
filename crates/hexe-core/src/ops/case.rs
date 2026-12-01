//! Case mapping shared by `upper-case` and `lower-case`.
//!
//! Valid UTF-8 runs are mapped with Rust's full Unicode mapping (lengths may
//! change: `ß` → `SS`); invalid bytes pass through unchanged. `ascii_only`
//! maps only `A–Z`/`a–z`, because Unicode case mapping is itself a filter
//! bypass vector (`ſ` → `S`, Kelvin `K` → `k`) a tester may want to avoid.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{parse_args, ArgKind, ArgSpec, ArgsError, Capped, OpError, Operation};

/// Arguments of both case operations.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Args {
    ascii_only: bool,
}

/// The argument specs of both case operations.
pub(super) const ARGS: &[ArgSpec] = &[ArgSpec {
    key: "ascii_only",
    label: "ASCII only",
    kind: ArgKind::Bool { default: false },
}];

/// Which way to map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    /// Upper case.
    Upper,
    /// Lower case.
    Lower,
}

/// A built case operation.
#[derive(Debug, Clone, Copy)]
pub(super) struct CaseOp {
    id: &'static str,
    target: Target,
    ascii_only: bool,
}

/// Builds a case operation from its arguments.
pub(super) fn build(
    id: &'static str,
    target: Target,
    args: &Value,
) -> Result<Box<dyn Operation>, ArgsError> {
    let Args { ascii_only } = parse_args(ARGS, args)?;
    Ok(Box::new(CaseOp {
        id,
        target,
        ascii_only,
    }))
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
}

impl Operation for CaseOp {
    fn id(&self) -> &'static str {
        self.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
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
