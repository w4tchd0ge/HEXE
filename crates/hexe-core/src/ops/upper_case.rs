//! `upper-case`: Unicode (or ASCII-only) upper-case mapping (see `case`).

use super::case::{self, Target, ARGS};
use super::{OpGroup, OpSpec};

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "upper-case",
    title: "Upper case",
    group: OpGroup::Text,
    keywords: &["case", "uppercase"],
    args: ARGS,
    build: |a| case::build("upper-case", Target::Upper, a),
    summary: None,
};
