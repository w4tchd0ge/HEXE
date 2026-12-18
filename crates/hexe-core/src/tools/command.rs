//! A command line as data, with exact shell-quoted rendering.
//!
//! The spec requires showing "the exact command before running"; the
//! [`Display`](std::fmt::Display) impl of [`CommandSpec`] is that rendering.
//! It is POSIX-shell quoted so it can be copied into a terminal verbatim. The
//! runner never goes through a shell: arguments are passed as an argv vector.

use std::fmt;
use std::path::{Path, PathBuf};

use super::error::ToolError;

/// Where the tool writes the output that [`Tool::parse`](super::Tool::parse) expects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputSource {
    /// Parse the captured stdout.
    Stdout,
    /// Parse the contents of this file after the process exits.
    File(PathBuf),
    /// The tool has no parseable output.
    None,
}

/// A program, its arguments and extra environment: what will be executed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSpec {
    /// Program path or bare name (looked up on `PATH` by the OS).
    pub program: PathBuf,
    /// Arguments, passed verbatim (no shell).
    pub args: Vec<String>,
    /// Extra environment variables layered over the inherited environment.
    pub env: Vec<(String, String)>,
    /// Where parseable output ends up.
    pub output: OutputSource,
}

impl CommandSpec {
    /// A spec running `program` with no arguments, parsing stdout.
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            env: Vec::new(),
            output: OutputSource::Stdout,
        }
    }

    /// Appends one argument (builder style).
    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }

    /// Appends several arguments (builder style).
    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }
}

impl CommandSpec {
    /// Checks that [`Display`](fmt::Display) renders exactly what will run:
    /// the program path is UTF-8 and non-empty, and every env key is a
    /// portable shell name (`[A-Za-z_][A-Za-z0-9_]*`). Keys like `A=B` would
    /// be passed to the OS verbatim but read by a shell as `A` = `B=…`.
    pub fn validate(&self) -> Result<(), ToolError> {
        let program = self
            .program
            .to_str()
            .ok_or_else(|| ToolError::NonUtf8Path(self.program.clone()))?;
        if program.is_empty() {
            return Err(ToolError::InvalidCommand("program is empty".to_owned()));
        }
        for (key, value) in &self.env {
            let mut bytes = key.bytes();
            let ok = bytes
                .next()
                .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
                && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_');
            if !ok {
                return Err(ToolError::InvalidCommand(format!(
                    "invalid environment variable name {key:?}"
                )));
            }
            if value.contains('\0') {
                return Err(ToolError::InvalidCommand(format!(
                    "environment variable {key} contains a NUL byte"
                )));
            }
        }
        if self.args.iter().any(|a| a.contains('\0')) {
            return Err(ToolError::InvalidCommand(
                "argument contains a NUL byte".to_owned(),
            ));
        }
        Ok(())
    }
}

impl CommandSpec {
    /// The command line as shell words (quoted where needed): the
    /// environment assignments, the program, then each argument, one word
    /// per argv element. [`fmt::Display`] joins them with spaces.
    pub fn words(&self) -> Vec<String> {
        let mut out = Vec::with_capacity(self.env.len() + 1 + self.args.len());
        for (key, value) in &self.env {
            out.push(format!("{}={}", shell_quote(key), shell_quote(value)));
        }
        let program = shell_quote(&self.program.to_string_lossy());
        // In command position an unquoted `NAME=…` word is an assignment,
        // not a program: force quotes on a program word containing `=`.
        if program.contains('=') && !program.starts_with('\'') {
            out.push(format!("'{program}'"));
        } else {
            out.push(program);
        }
        out.extend(self.args.iter().map(|a| shell_quote(a)));
        out
    }
}

impl fmt::Display for CommandSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.words().join(" "))
    }
}

/// Quotes `word` for a POSIX shell; safe words are returned unchanged.
pub fn shell_quote(word: &str) -> String {
    let safe = !word.is_empty()
        && word.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'_' | b'-' | b'.' | b'/' | b':' | b'=' | b'@' | b'%' | b'+' | b','
                )
        });
    if safe {
        return word.to_owned();
    }
    let mut out = String::with_capacity(word.len() + 2);
    out.push('\'');
    for c in word.chars() {
        if c == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(c);
        }
    }
    out.push('\'');
    out
}

/// Converts a path into an argument, refusing non-UTF-8 paths.
pub(crate) fn path_arg(path: &Path) -> Result<String, ToolError> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| ToolError::NonUtf8Path(path.to_path_buf()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_words_are_unquoted() {
        assert_eq!(shell_quote("nmap"), "nmap");
        assert_eq!(shell_quote("--top-ports"), "--top-ports");
        assert_eq!(
            shell_quote("https://a.example/FUZZ"),
            "https://a.example/FUZZ"
        );
    }

    #[test]
    fn unsafe_words_are_single_quoted() {
        assert_eq!(shell_quote(""), "''");
        assert_eq!(shell_quote("a b"), "'a b'");
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
        assert_eq!(shell_quote("$(rm -rf /)"), "'$(rm -rf /)'");
        assert_eq!(shell_quote("a\"b"), "'a\"b'");
        assert_eq!(shell_quote("x;y"), "'x;y'");
        assert_eq!(shell_quote("a?b=c&d"), "'a?b=c&d'");
    }

    #[test]
    fn display_renders_env_program_and_args() {
        let mut spec = CommandSpec::new("/usr/bin/my tool").args(["-x", "two words", "o'k"]);
        spec.env.push(("LANG".into(), "C".into()));
        assert_eq!(
            spec.to_string(),
            "LANG=C '/usr/bin/my tool' -x 'two words' 'o'\\''k'"
        );
    }

    #[cfg(unix)]
    #[test]
    fn rendering_round_trips_through_sh() {
        // The rendered line must be what `sh` would execute: echo each arg on
        // its own line and compare.
        let args = ["plain", "two words", "it's", "\"dq\"", "$HOME", "a\\b", ""];
        let spec = CommandSpec::new("printf").arg("%s\\n").args(args);
        let out = std::process::Command::new("sh")
            .arg("-c")
            .arg(spec.to_string())
            .output();
        let Ok(out) = out else { return };
        let text = String::from_utf8_lossy(&out.stdout);
        let lines: Vec<&str> = text.split('\n').collect();
        assert_eq!(&lines[..args.len()], &args[..]);
    }
}
