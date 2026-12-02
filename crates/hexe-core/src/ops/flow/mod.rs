//! Flow-control operations: Fork, Merge, Register, Subsection, Label, Jump,
//! Conditional Jump, Return and Comment
//! (docs/design/transmutations-engine.md §5).
//!
//! They are registry entries like any other operation (id, arguments, help),
//! so a recipe file needs no extra grammar, but they do nothing on their
//! own: the recipe executor ([`crate::recipe`]) interprets them. This module
//! owns their argument specs and turns validated arguments into a
//! [`FlowStep`] for the executor ([`compile`]).

use regex::bytes::{Regex, RegexBuilder};
use serde_json::Value;

use super::{
    check_len, ArgKind, ArgSpec, Args, ArgsError, ByteFormat, Choice, OpError, OpGroup, OpSpec,
    Operation, MAX_PATTERN,
};

/// Size limit for a compiled flow regex (bytes of program), as Find & replace.
const REGEX_SIZE_LIMIT: usize = 1 << 20;
/// Longest delimiter of a fork, in bytes.
const MAX_DELIMITER: usize = 64;
/// Longest label name, in bytes.
const MAX_LABEL: usize = 64;
/// Longest comment, in bytes.
const MAX_COMMENT: usize = 4096;
/// Default of `max_jumps` (CyberChef's).
pub const DEFAULT_MAX_JUMPS: i64 = 10;
/// Hard cap of `max_jumps`.
pub const MAX_JUMPS: i64 = 10_000;

/// What a fork or subsection does with a branch that fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OnError {
    /// The run fails at that step (default).
    Stop,
    /// The branch keeps the bytes it held when it failed.
    Keep,
    /// The branch is left out.
    Drop,
}

/// A flow-control step with its arguments validated, for the executor.
#[derive(Debug, Clone)]
pub(crate) enum FlowStep {
    /// Split the data, run the block per piece, join the results.
    Fork {
        /// Delimiter the input is split on (never empty).
        split: Vec<u8>,
        /// Delimiter written between the branches' outputs.
        join: Vec<u8>,
        /// What a failing branch does.
        on_error: OnError,
    },
    /// Close the innermost open block, or every open one.
    Merge {
        /// Close every open block.
        all: bool,
    },
    /// Capture groups into registers.
    Register {
        /// The extractor.
        regex: Regex,
        /// Fail the step when the pattern does not match (else leave the
        /// registers unset).
        fail_unmatched: bool,
    },
    /// Run the block on each match of a pattern, in place.
    Subsection {
        /// The section pattern.
        regex: Regex,
        /// Every match (else the first only).
        global: bool,
        /// What a failing section does.
        on_error: OnError,
    },
    /// A jump target (the build reads its name from the arguments).
    Label,
    /// Jump to a label.
    Jump {
        /// Jumps allowed before the step falls through.
        max_jumps: u32,
    },
    /// Jump to a label when a pattern matches the data.
    JumpIf {
        /// The test; `None` (an empty pattern) never jumps.
        regex: Option<Regex>,
        /// Jump when the pattern does *not* match.
        invert: bool,
        /// Jumps allowed before the step falls through.
        max_jumps: u32,
    },
    /// End the current block (a branch, or the recipe at top level).
    Return,
    /// A note; never runs.
    Comment,
}

/// The built form of a flow operation outside a recipe: a pass-through, so
/// building one through the registry validates its arguments and nothing
/// else. The executor never calls it.
#[derive(Debug)]
struct Marker(&'static str);

impl Operation for Marker {
    fn id(&self) -> &str {
        self.0
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        check_len(input.to_vec(), limit)
    }
}

const fn text(
    key: &'static str,
    label: &'static str,
    help: &'static str,
    max: usize,
    default: &'static str,
) -> ArgSpec<'static> {
    ArgSpec {
        key,
        label,
        help,
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Text { max, default },
    }
}

const fn flag(
    key: &'static str,
    label: &'static str,
    help: &'static str,
    default: bool,
) -> ArgSpec<'static> {
    ArgSpec {
        key,
        label,
        help,
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default },
    }
}

const DELIMITER_FORMATS: &[ByteFormat] = &[
    ByteFormat::Escaped,
    ByteFormat::Utf8,
    ByteFormat::Hex,
    ByteFormat::Base64,
];

const fn delimiter(key: &'static str, label: &'static str, help: &'static str) -> ArgSpec<'static> {
    ArgSpec {
        key,
        label,
        help,
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bytes {
            max: MAX_DELIMITER,
            formats: DELIMITER_FORMATS,
            default_format: ByteFormat::Escaped,
            default: "\\n",
        },
    }
}

const ON_ERROR: ArgSpec<'static> = ArgSpec {
    key: "on_error",
    label: "On error",
    help: "When a step fails on one piece: stop the run, keep the piece's bytes as they were when it failed, or drop the piece",
    secret: false,
    required: false,
    random_len: None,
    kind: ArgKind::Choice {
        choices: &[
            Choice {
                value: "stop",
                label: "Stop",
            },
            Choice {
                value: "keep",
                label: "Keep the branch's bytes",
            },
            Choice {
                value: "drop",
                label: "Drop the branch",
            },
        ],
        default: "stop",
    },
};

const MAX_JUMPS_ARG: ArgSpec<'static> = ArgSpec {
    key: "max_jumps",
    label: "Maximum jumps",
    help: "How many times this jump may be taken in one run; after that the recipe goes on past it",
    secret: false,
    required: false,
    random_len: None,
    kind: ArgKind::Int {
        min: 0,
        max: MAX_JUMPS,
        default: DEFAULT_MAX_JUMPS,
    },
};

const FORK_ARGS: &[ArgSpec] = &[
    delimiter(
        "split",
        "Split on",
        "Where the data is cut into pieces (escapes such as \\n allowed)",
    ),
    delimiter(
        "join",
        "Join with",
        "What goes between the pieces when they are joined again",
    ),
    ON_ERROR,
];
const MERGE_ARGS: &[ArgSpec] = &[flag(
    "all",
    "Merge all",
    "Close every open Fork and Subsection; off closes the innermost one only",
    true,
)];
const REGISTER_ARGS: &[ArgSpec] = &[
    text(
        "pattern",
        "Extractor",
        "A regular expression; each capture group is stored as $R0, $R1, …",
        MAX_PATTERN,
        "([\\s\\S]*)",
    ),
    flag("case_insensitive", "Case insensitive", "Letters match either case", true),
    flag("multiline", "Multiline", "^ and $ match at every line break", false),
    flag("dot_all", "Dot matches all", ". also matches a line break", false),
    ArgSpec {
        key: "if_unmatched",
        label: "No match",
        help: "When the extractor does not match: fail, or leave $R references in later steps as written",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: &[
                Choice {
                    value: "fail",
                    label: "Fail",
                },
                Choice {
                    value: "leave",
                    label: "Leave the references as written",
                },
            ],
            default: "fail",
        },
    },
];
const SUBSECTION_ARGS: &[ArgSpec] = &[
    text(
        "pattern",
        "Section",
        "A regular expression; the steps run on each match (on group 1 if it has one)",
        MAX_PATTERN,
        "",
    ),
    flag(
        "case_insensitive",
        "Case insensitive",
        "Letters match either case",
        false,
    ),
    flag(
        "global",
        "Every match",
        "Every match, or only the first",
        true,
    ),
    ON_ERROR,
];
const LABEL_ARGS: &[ArgSpec] = &[text(
    "name",
    "Name",
    "What Jump and Conditional Jump call this place",
    MAX_LABEL,
    "",
)];
const JUMP_ARGS: &[ArgSpec] = &[
    text(
        "label",
        "Label",
        "The name of the Label to go to",
        MAX_LABEL,
        "",
    ),
    MAX_JUMPS_ARG,
];
const JUMP_IF_ARGS: &[ArgSpec] = &[
    text(
        "pattern",
        "Match",
        "A regular expression tested against the data",
        MAX_PATTERN,
        "",
    ),
    flag(
        "invert",
        "Invert",
        "Jump when the data does not match",
        false,
    ),
    text(
        "label",
        "Label",
        "The name of the Label to go to",
        MAX_LABEL,
        "",
    ),
    MAX_JUMPS_ARG,
];
const COMMENT_ARGS: &[ArgSpec] = &[text(
    "text",
    "Comment",
    "A note for the reader; it does nothing",
    MAX_COMMENT,
    "",
)];

const fn spec(
    id: &'static str,
    title: &'static str,
    help: &'static str,
    description: &'static str,
    keywords: &'static [&'static str],
    args: &'static [ArgSpec<'static>],
    build: super::BuildFn,
) -> OpSpec {
    OpSpec {
        id,
        title,
        group: OpGroup::Flow,
        help,
        description,
        // CyberChef calls `jump-if` "Conditional Jump"; the others share their ids.
        names: if matches!(id.as_bytes(), b"jump-if") {
            &["Conditional Jump"]
        } else {
            &[]
        },
        keywords,
        args,
        build,
        summary: None,
    }
}

fn marker(id: &'static str, raw: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    compile(id, raw).map(|_| Box::new(Marker(id)) as Box<dyn Operation>)
}

/// The built-in operations of this group, in catalog order.
pub(super) const CATALOG: &[OpSpec] = &[
    spec(
        "fork",
        "Fork",
        "Split the data and run the next steps per piece",
        "Splits the data on a delimiter and runs the steps up to the matching Merge (or the end of the recipe) on each piece separately, then joins the results with the join delimiter.",
        &["split", "branch", "each line"],
        FORK_ARGS,
        |a| marker("fork", a),
    ),
    spec(
        "merge",
        "Merge",
        "End a Fork or Subsection",
        "Closes every open Fork and Subsection, or with Merge all off only the innermost one. The steps after it run on the joined data again.",
        &["join", "end fork"],
        MERGE_ARGS,
        |a| marker("merge", a),
    ),
    spec(
        "register",
        "Register",
        "Capture parts of the data for later steps",
        "Matches a regular expression against the data and stores each capture group in a register. Later steps use them in their text arguments as $R0, $R1 and so on; write \\$R0 for the literal text. The data passes through unchanged.",
        &["capture", "variable", "extract"],
        REGISTER_ARGS,
        |a| marker("register", a),
    ),
    spec(
        "subsection",
        "Subsection",
        "Run the next steps on the matching parts only",
        "Runs the steps up to the matching Merge on each match of a regular expression (capture group 1 if the pattern has one) and puts the result back in place; everything else is left as it is.",
        &["section", "part", "in place"],
        SUBSECTION_ARGS,
        |a| marker("subsection", a),
    ),
    spec(
        "label",
        "Label",
        "A named place to jump to",
        "Marks a position in the recipe that Jump and Conditional Jump can name. It does nothing on its own.",
        &["target"],
        LABEL_ARGS,
        |a| marker("label", a),
    ),
    spec(
        "jump",
        "Jump",
        "Continue at a label",
        "Continues at the named Label in the same block. After the maximum number of jumps it falls through, so a backward jump cannot loop for ever.",
        &["goto", "loop"],
        JUMP_ARGS,
        |a| marker("jump", a),
    ),
    spec(
        "jump-if",
        "Conditional Jump",
        "Continue at a label if the data matches",
        "Continues at the named Label when a regular expression matches the data (or, inverted, when it does not). After the maximum number of jumps it falls through.",
        &["if", "condition", "loop", "goto"],
        JUMP_IF_ARGS,
        |a| marker("jump-if", a),
    ),
    spec(
        "return",
        "Return",
        "End this branch, or the recipe",
        "Ends the current Fork or Subsection branch; outside one, ends the recipe. The steps after it do not run.",
        &["stop", "exit", "end"],
        &[],
        |a| marker("return", a),
    ),
    spec(
        "comment",
        "Comment",
        "A note in the recipe",
        "Holds a note for whoever reads the recipe. It never runs.",
        &["note", "remark"],
        COMMENT_ARGS,
        |a| marker("comment", a),
    ),
];

/// The argument specs of flow operation `id`.
fn specs(id: &str) -> Option<&'static [ArgSpec<'static>]> {
    CATALOG.iter().find(|s| s.id == id).map(|s| s.args)
}

fn invalid(key: &str, reason: impl Into<String>) -> ArgsError {
    ArgsError::Invalid {
        key: key.to_owned(),
        reason: reason.into(),
    }
}

fn regex(
    pattern: &str,
    case_insensitive: bool,
    multiline: bool,
    dot_all: bool,
) -> Result<Regex, ArgsError> {
    RegexBuilder::new(pattern)
        .case_insensitive(case_insensitive)
        .multi_line(multiline)
        .dot_matches_new_line(dot_all)
        .size_limit(REGEX_SIZE_LIMIT)
        .build()
        .map_err(|e| {
            // The crate's report is several lines; the last one says what is wrong.
            let text = e.to_string();
            let last = text.lines().last().unwrap_or_default().trim();
            invalid(
                "pattern",
                format!("regex: {}", last.trim_start_matches("error: ")),
            )
        })
}

fn on_error(args: &Args) -> OnError {
    match args.choice("on_error") {
        "keep" => OnError::Keep,
        "drop" => OnError::Drop,
        _ => OnError::Stop,
    }
}

fn max_jumps(args: &Args) -> u32 {
    u32::try_from(args.int("max_jumps")).unwrap_or(0)
}

/// Validates the wire arguments `raw` of flow operation `id` and builds the
/// step the executor interprets. An id that is not a flow operation is an
/// unknown-argument-free [`ArgsError::Invalid`].
pub(crate) fn compile(id: &str, raw: &Value) -> Result<FlowStep, ArgsError> {
    let specs = specs(id).ok_or_else(|| invalid("op", "not a flow operation"))?;
    let args = Args::parse(specs, raw)?;
    Ok(match id {
        "fork" => {
            let split = args.bytes("split").to_vec();
            if split.is_empty() {
                return Err(invalid("split", "the delimiter is empty"));
            }
            FlowStep::Fork {
                split,
                join: args.bytes("join").to_vec(),
                on_error: on_error(&args),
            }
        }
        "merge" => FlowStep::Merge {
            all: args.flag("all"),
        },
        "register" => {
            let regex = regex(
                args.text("pattern"),
                args.flag("case_insensitive"),
                args.flag("multiline"),
                args.flag("dot_all"),
            )?;
            if regex.captures_len() < 2 {
                return Err(invalid("pattern", "the pattern has no capture group"));
            }
            FlowStep::Register {
                regex,
                fail_unmatched: args.choice("if_unmatched") != "leave",
            }
        }
        "subsection" => {
            let pattern = args.text("pattern");
            if pattern.is_empty() {
                return Err(invalid("pattern", "the pattern is empty"));
            }
            FlowStep::Subsection {
                regex: regex(pattern, args.flag("case_insensitive"), false, false)?,
                global: args.flag("global"),
                on_error: on_error(&args),
            }
        }
        "label" => FlowStep::Label,
        "jump" => FlowStep::Jump {
            max_jumps: max_jumps(&args),
        },
        "jump-if" => {
            let pattern = args.text("pattern");
            FlowStep::JumpIf {
                regex: if pattern.is_empty() {
                    None
                } else {
                    Some(regex(pattern, false, false, false)?)
                },
                invert: args.flag("invert"),
                max_jumps: max_jumps(&args),
            }
        }
        "return" => FlowStep::Return,
        _ => FlowStep::Comment,
    })
}
