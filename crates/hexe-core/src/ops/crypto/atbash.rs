//! `atbash`: the Atbash cipher, a ↔ z, b ↔ y, ….
//!
//! The affine cipher with `a = b = 25` (as CyberChef computes it), through
//! [`super::affine::substitute`]; it is its own inverse.

use serde_json::Value;

use super::affine::{affine_table, Substitution};
use super::typed;
use crate::ops::{ArgSpec, ArgsError, OpGroup, OpSpec, Operation};

const ARGS: &[ArgSpec] = &[];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "atbash",
    title: "Atbash cipher",
    group: OpGroup::Crypto,
    help: "Reverse the alphabet: a ↔ z, b ↔ y (its own inverse)",
    description: "The Atbash cipher, first used on the Hebrew alphabet: each ASCII letter is \
        replaced by the letter as far from the end of the alphabet as it is from the start \
        (a ↔ z, b ↔ y, …), keeping its case. Applying it twice gives the input back. Every \
        other byte, including the bytes of non-ASCII characters and invalid UTF-8, passes \
        through unchanged.",
    names: &["Atbash Cipher"],
    keywords: &["atbash", "classical", "substitution", "reverse alphabet"],
    args: ARGS,
    build,
    summary: None,
};

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    typed(ARGS, args)?;
    Ok(Box::new(Substitution {
        id: SPEC.id,
        table: affine_table(25, 25),
    }))
}
