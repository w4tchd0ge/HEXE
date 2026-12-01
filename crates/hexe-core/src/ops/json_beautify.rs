//! `json-beautify`: one member per line, indented (see `json_fmt`).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::json_fmt::{reformat, Layout};
use super::{parse_args, ArgKind, ArgSpec, ArgsError, Choice, OpError, OpGroup, OpSpec, Operation};

/// Indent unit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Indent {
    /// Two spaces.
    #[default]
    #[serde(rename = "2")]
    Two,
    /// Four spaces.
    #[serde(rename = "4")]
    Four,
    /// One tab.
    #[serde(rename = "tab")]
    Tab,
}

impl Indent {
    fn unit(self) -> &'static [u8] {
        match self {
            Self::Two => b"  ",
            Self::Four => b"    ",
            Self::Tab => b"\t",
        }
    }
}

/// Arguments of `json-beautify`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Args {
    indent: Indent,
}

const ARGS: &[ArgSpec] = &[ArgSpec {
    key: "indent",
    label: "Indent",
    kind: ArgKind::Choice {
        choices: &[
            Choice {
                value: "2",
                label: "2 spaces",
            },
            Choice {
                value: "4",
                label: "4 spaces",
            },
            Choice {
                value: "tab",
                label: "Tab",
            },
        ],
        default: "2",
    },
}];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "json-beautify",
    title: "JSON beautify",
    group: OpGroup::Formats,
    keywords: &["pretty", "format", "indent"],
    args: ARGS,
    build,
    summary: None,
};

/// A built `json-beautify`.
#[derive(Debug, Clone, Copy)]
struct Beautify {
    indent: Indent,
}

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let Args { indent } = parse_args(ARGS, args)?;
    Ok(Box::new(Beautify { indent }))
}

impl Operation for Beautify {
    fn id(&self) -> &'static str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        reformat(input, Layout::Pretty(self.indent.unit()), limit)
    }
}
