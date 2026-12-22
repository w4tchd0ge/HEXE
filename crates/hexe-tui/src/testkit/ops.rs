//! Test operations for the recipe form (QA-3069): no built-in operation
//! declares a `Path` argument — only plugin operations can — so a test
//! op with one exists here, to make the form's path field reachable.

use hexe_core::ops::{
    ArgKind, ArgSpec, Args, ArgsError, OpDef, OpError, OpGroup, OpMeta, Operation,
};

/// The id the fixture operation is listed under.
pub const PATH_ARG_OP_ID: &str = "path-arg-fixture";

/// The arguments of [`PathArgOp`]: a path naming a folder, then a plain
/// text (so Tab on the path has a next field to move to).
pub const PATH_ARG_ARGS: &[ArgSpec<'static>] = &[
    ArgSpec {
        key: "dir",
        label: "Output dir",
        help: "The folder the result is written to",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Path {
            dir: true,
            default: "",
        },
    },
    ArgSpec {
        key: "name",
        label: "Name",
        help: "A name for the result",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Text {
            max: 64,
            default: "",
        },
    },
];

/// A test operation with a `Path` argument (QA-3069): the recipe form's
/// path field, which no built-in operation reaches.
pub struct PathArgOp;

impl OpDef for PathArgOp {
    fn meta(&self) -> OpMeta<'_> {
        OpMeta {
            id: PATH_ARG_OP_ID,
            title: "Path arg fixture",
            group: OpGroup::Text,
            help: "A test operation with a Path argument",
            description: "Test fixture (QA-3069): no built-in operation declares a Path argument; plugin operations can. This one makes the recipe form's path field reachable in tests. It copies its input through unchanged.",
            names: &[],
            keywords: &[],
            args: PATH_ARG_ARGS,
            flow: false,
            plugin: false,
            checks: &[],
        }
    }

    fn static_args(&self) -> Option<&'static [ArgSpec<'static>]> {
        Some(PATH_ARG_ARGS)
    }

    fn build(&self, _args: &Args) -> Result<Box<dyn Operation>, ArgsError> {
        Ok(Box::new(PathArgRun))
    }
}

#[derive(Debug)]
struct PathArgRun;

impl Operation for PathArgRun {
    fn id(&self) -> &str {
        PATH_ARG_OP_ID
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        if input.len() > limit {
            return Err(OpError::OutputTooLarge { limit });
        }
        Ok(input.to_vec())
    }
}
