//! `lower-case`: Unicode (or ASCII-only) lower-case mapping (see `case`).

use super::case::{self, Target, ARGS};
use super::{OpGroup, OpSpec};

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "lower-case",
    title: "Lower case",
    group: OpGroup::Text,
    keywords: &["case", "lowercase"],
    args: ARGS,
    build: |a| case::build("lower-case", Target::Lower, a),
    summary: None,
};
