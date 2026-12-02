//! `lower-case`: Unicode (or ASCII-only) lower-case mapping (see `case`).

use super::case::{self, Target, ARGS};
use crate::ops::{OpGroup, OpSpec};

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "lower-case",
    help: "Convert letters to lower case",
    description: "Maps valid UTF-8 text to lower case with the full Unicode mapping (lengths may change); invalid bytes pass through. ASCII only maps A-Z alone.",
    title: "Lower case",
    group: OpGroup::Text,
    names: &["To Lower case"],
    keywords: &["case", "lowercase"],
    args: ARGS,
    build: |a| case::build("lower-case", Target::Lower, a),
    summary: None,
};
