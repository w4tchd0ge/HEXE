//! Error type for the tool-runner framework and adapters.

use std::io;
use std::path::PathBuf;

use super::policy::Decision;

/// Everything that can go wrong preparing, running or parsing a tool.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ToolError {
    /// The target string is empty, looks like an option, or has control bytes.
    #[error("invalid target {target:?}: {reason}")]
    InvalidTarget {
        /// The rejected target as given.
        target: String,
        /// Why it was rejected.
        reason: &'static str,
    },
    /// ffuf needs the `FUZZ` keyword in the URL.
    #[error("target URL {0:?} has no FUZZ keyword")]
    MissingFuzzKeyword(String),
    /// A required option (e.g. a wordlist) was not supplied.
    #[error("missing required option: {0}")]
    MissingOption(&'static str),
    /// A path could not be passed as an argument because it is not UTF-8.
    #[error("path is not valid UTF-8: {0:?}")]
    NonUtf8Path(PathBuf),
    /// The command cannot be rendered faithfully or executed as given.
    #[error("invalid command: {0}")]
    InvalidCommand(String),
    /// The policy did not allow this run (denied, or confirmation missing).
    #[error("run not permitted: target decision is {0:?}")]
    NotPermitted(Decision),
    /// The process could not be started.
    #[error("failed to start {program:?}: {source}")]
    Spawn {
        /// Program that failed to start.
        program: PathBuf,
        /// Underlying OS error.
        #[source]
        source: io::Error,
    },
    /// I/O error while running or reading output.
    #[error("tool I/O error: {0}")]
    Io(#[from] io::Error),
    /// The tool's output could not be parsed.
    #[error("cannot parse {tool} output: {message}")]
    Parse {
        /// Tool id whose output failed to parse.
        tool: String,
        /// Parser message.
        message: String,
    },
    /// A config-defined tool entry is invalid.
    #[error("invalid tool config [tools.{id}]: {message}")]
    Config {
        /// Tool id (config key).
        id: String,
        /// What is wrong.
        message: String,
    },
    /// A tool with this id is already registered.
    #[error("tool id {0:?} is already registered")]
    DuplicateTool(String),
}

impl ToolError {
    /// Convenience constructor for [`ToolError::Parse`].
    pub(crate) fn parse(tool: &str, message: impl Into<String>) -> Self {
        Self::Parse {
            tool: tool.to_owned(),
            message: message.into(),
        }
    }
}
