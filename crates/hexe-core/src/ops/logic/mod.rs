//! Arithmetic and bit operations: ADD, SUB, AND, OR, NOT, shifts, rotations.
//!
//! One module per kind of operation; [`CATALOG`] lists them in catalog order.
//! A new operation of this group adds its module and one `CATALOG` line here
//! and its known-answer tests to `tests.rs`; no other file changes.
//!
//! Every operation here works byte by byte on raw bytes (the input need not
//! be text), its output is exactly as long as its input, and it uses no
//! crate: the rules are CyberChef's, written here from their description.
//! XOR is not here: it lives in the crypto group with its key schemes.

mod keyed;
mod not;
mod rotate;
mod shift;

#[cfg(test)]
mod tests;

use serde_json::Value;

use super::{ArgSpec, Args, ArgsError, OpCx, OpError, OpSpec};

/// The built-in operations of this group, in catalog order.
pub(super) const CATALOG: &[OpSpec] = &[
    keyed::ADD,
    keyed::SUB,
    keyed::AND,
    keyed::OR,
    not::SPEC,
    shift::LEFT,
    shift::RIGHT,
    rotate::LEFT,
    rotate::RIGHT,
];

/// How much input a loop handles between two cancellation checks.
const CHECK_EVERY: usize = 64 * 1024;

/// The typed arguments of an operation of this group: validated against
/// `specs`, defaults filled in.
fn typed(specs: &[ArgSpec<'_>], raw: &Value) -> Result<Args, ArgsError> {
    let args = Args::parse(specs, raw)?;
    match args.missing() {
        Some(key) => Err(ArgsError::Missing {
            key: key.to_owned(),
        }),
        None => Ok(args),
    }
}

/// Maps every input byte through `f(index, byte)`, refusing an input longer
/// than the cap (the output is as long as the input) and checking for
/// cancellation every [`CHECK_EVERY`] bytes.
fn map_bytes(input: &[u8], cx: &OpCx<'_>, f: impl Fn(usize, u8) -> u8) -> Result<Vec<u8>, OpError> {
    if input.len() > cx.limit {
        return Err(OpError::OutputTooLarge { limit: cx.limit });
    }
    let mut out = Vec::with_capacity(input.len());
    for (n, chunk) in input.chunks(CHECK_EVERY).enumerate() {
        cx.check()?;
        let base = n * CHECK_EVERY;
        out.extend(chunk.iter().enumerate().map(|(i, &b)| f(base + i, b)));
    }
    Ok(out)
}
