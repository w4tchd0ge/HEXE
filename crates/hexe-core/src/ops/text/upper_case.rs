//! `upper-case`: Unicode (or ASCII-only) upper-case mapping of every letter,
//! or of the first letter of each word, sentence or paragraph (see `case`).

use super::case::{self, Target, UPPER_ARGS};
use crate::ops::{OpGroup, OpSpec};

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "upper-case",
    help: "Convert letters to upper case",
    description: "Maps valid UTF-8 text to upper case with the full Unicode mapping (lengths may change); invalid bytes pass through. Scope maps every letter, or only the first letter of each word (a run of letters, digits and _), of each sentence (at the start and after a full stop and any whitespace) or of each paragraph (at the start and after a line feed and any whitespace). ASCII only maps a-z alone.",
    title: "Upper case",
    group: OpGroup::Text,
    names: &["To Upper case"],
    keywords: &["case", "uppercase", "capitalise", "capitalize", "title"],
    args: UPPER_ARGS,
    build: |a| case::build("upper-case", Target::Upper, a),
    summary: None,
};
