//! What the three password hashes (`bcrypt`, `scrypt`, `argon2`) share: the
//! explicit salt argument, their cost declaration and the two refusals that
//! can only be made when the operation runs.
//!
//! **The salt is an argument, never drawn.** A run is a pure function of
//! (recipe, input), so there is no ambient randomness (design note §2,
//! "Determinism"). The salt's default is empty so that the operation can be
//! added to a recipe before the salt is known; an empty salt is then refused
//! when the operation runs, before any work, with a message saying how to
//! supply one. A salt of the wrong length is refused at build.
//!
//! **Cost.** None of the three crates can be cancelled once entered, and
//! scrypt and Argon2 allocate their whole memory at once. Each operation
//! therefore declares its work and memory from its arguments
//! ([`Operation::cost`](crate::ops::Operation::cost)), which the recipe
//! build and the executor check against the profile's budgets before the
//! call, and each caps its parameters at build as well.

use crate::ops::{ArgKind, ArgSpec, ArgsError, ByteFormat, Cost, OpError, UNCANCELLABLE_WORK};

use super::algo::invalid;

/// The formats a salt may be written in (hex unless one is named).
const SALT_FORMATS: &[ByteFormat] = &[
    ByteFormat::Hex,
    ByteFormat::Utf8,
    ByteFormat::Base64,
    ByteFormat::Latin1,
];

/// Bytes the form's `random` button puts in a salt.
const RANDOM_SALT: usize = 16;

/// The `salt` argument: at most `max` bytes, required (it has no default and is
/// never drawn at random by a run; the form can fill it once, at edit time).
pub(super) const fn salt(max: usize, help: &'static str) -> ArgSpec<'static> {
    ArgSpec {
        key: "salt",
        label: "Salt",
        help,
        secret: false,
        required: true,
        // The form's `random` button fills 16 bytes (or the cap) once.
        random_len: Some(if max < RANDOM_SALT { max } else { RANDOM_SALT }),
        kind: ArgKind::Bytes {
            max,
            formats: SALT_FORMATS,
            default_format: ByteFormat::Hex,
            default: "",
        },
    }
}

/// A whole-number argument.
pub(super) const fn int(
    key: &'static str,
    label: &'static str,
    help: &'static str,
    (min, max, default): (i64, i64, i64),
) -> ArgSpec<'static> {
    ArgSpec {
        key,
        label,
        help,
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Int { min, max, default },
    }
}

/// An argument refused when the operation runs (an empty salt, or two
/// arguments that are each in range and do not fit together).
pub(super) fn refused(key: &str, reason: impl Into<String>) -> OpError {
    OpError::Args(invalid(key, reason))
}

/// The refusal of an empty salt: `need` says what to supply.
pub(super) fn no_salt(need: &str) -> OpError {
    refused(
        "salt",
        format!(
            "no salt: supply {need}, e.g. salt = {{ hex = \"…\" }} or {{ utf8 = \"…\" }} \
             (nothing is drawn at random when the recipe runs)"
        ),
    )
}

/// The most memory one call may declare: the workbench profile's per-call
/// budget, the largest any run has (a test keeps the two equal).
pub(super) const MEMORY_CEILING: u64 = 256 * 1024 * 1024;

/// Refuses a call whose declared cost is over what one uncancellable call
/// may take ([`UNCANCELLABLE_WORK`]) or no profile could pay. A recipe run
/// never gets here over budget (the build and the executor refuse first);
/// this guards a caller that applies the built operation directly, so that
/// the allocation is never attempted.
pub(super) fn within_ceiling(work: u64, memory: u64) -> Result<(), OpError> {
    if work > UNCANCELLABLE_WORK {
        return Err(OpError::Cost {
            what: "work",
            need: work,
            have: UNCANCELLABLE_WORK,
        });
    }
    if memory > MEMORY_CEILING {
        return Err(OpError::Cost {
            what: "memory",
            need: memory,
            have: MEMORY_CEILING,
        });
    }
    Ok(())
}

/// A password hash's cost: `work` units and `memory` bytes from its
/// arguments, plus the linear pass over the password.
pub(super) fn cost(work: u64, memory: u64, input_len: usize) -> Cost {
    Cost {
        work: work.saturating_add(Cost::linear(input_len).work),
        memory,
    }
}

/// The build refusal of parameters whose `product` (what the work grows
/// with) is over `max`, the most one call may take: it cannot be interrupted
/// ([`UNCANCELLABLE_WORK`]). `key` is the argument named; `what` says what
/// the product is.
pub(super) fn over_ceiling(key: &str, what: &str, product: u64, max: u64) -> Result<(), ArgsError> {
    if product > max {
        return Err(invalid(
            key,
            format!(
                "{what} is at most {max} in one call, which cannot be interrupted; this is {product}"
            ),
        ));
    }
    Ok(())
}
