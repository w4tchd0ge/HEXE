//! Process steps (playtest PT-L3.3 `shell`, PT-L2.2 `python`; proposals
//! `docs/design/proposals/playtest-L3-shell-step.md` §4.1 and
//! `playtest-L2-python-steps.md` §4.1): recipe steps that hand the bytes
//! to a program the user named or wrote and take back what it prints.
//!
//! Their definitions live here so a recipe file with `op = "shell"` loads
//! and validates like any step; they are **not** in the catalog (no
//! catalog group lists them, so neither the operation picker nor the
//! Apprentice's `cook_recipe` schema offers them). A built process step
//! never runs on its own ([`Operation::apply_within`] refuses): only the
//! recipe executor runs it, through [`crate::recipe::ProcessPermit`], where
//! the profile is the workbench, the master switch is on, the run was
//! started by a bake and the exact command or code was approved.
//!
//! The command text and the code are **never interpolated**: a register
//! reference (`$R0`) or a `{{variable}}` in them is plain text, so a value
//! taken from a response can never become shell or python source. The
//! step's input reaches the program on stdin (shell) or as the data of a
//! framed call (python), never its argv or its environment.

use std::time::Duration;

use serde_json::Value;

use super::{
    ArgKind, ArgSpec, Args, ArgsError, Cost, OpClass, OpError, OpGroup, OpSpec, Operation,
};

/// Longest `shell` command line, in bytes.
pub const MAX_COMMAND: usize = 4096;
/// Longest inline python `code`, in bytes (proposal L2 §4.1).
pub const MAX_CODE: usize = 16 * 1024;
/// Longest python `script` file name, in bytes.
pub const MAX_SCRIPT_NAME: usize = 255;
/// Longest a step's timeout may be, in seconds.
pub const MAX_TIMEOUT_S: i64 = 120;

const SHELL_ARGS: &[ArgSpec<'static>] = &[
    ArgSpec {
        key: "command",
        label: "Command",
        help: "Run by sh -c with the input on stdin; its stdout is the output. Never interpolated.",
        secret: false,
        required: true,
        random_len: None,
        kind: ArgKind::Text {
            max: MAX_COMMAND,
            default: "",
        },
    },
    ArgSpec {
        key: "timeout_s",
        label: "Timeout (s)",
        help: "Seconds the command may run, 1–120",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Int {
            min: 1,
            max: MAX_TIMEOUT_S,
            default: 10,
        },
    },
    ArgSpec {
        key: "network",
        label: "Network",
        help: "Allow the network (off: no network where the machine can isolate it)",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default: false },
    },
];

const PYTHON_ARGS: &[ArgSpec<'static>] = &[
    ArgSpec {
        key: "code",
        label: "Code",
        help: "Python that defines transform(data, ctx) -> bytes | str",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Text {
            max: MAX_CODE,
            default: "",
        },
    },
    ArgSpec {
        key: "script",
        label: "Script",
        help: "A file name in scripts/python/ of the config folder, instead of code",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Text {
            max: MAX_SCRIPT_NAME,
            default: "",
        },
    },
    ArgSpec {
        key: "timeout_s",
        label: "Timeout (s)",
        help: "Seconds the step may run in all, 1–120",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Int {
            min: 1,
            max: MAX_TIMEOUT_S,
            default: 5,
        },
    },
    ArgSpec {
        key: "network",
        label: "Network",
        help: "Allow the network (off: no network where the machine can isolate it)",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default: false },
    },
];

/// `shell`: pipe the bytes through a command line.
pub const SHELL: OpSpec = OpSpec {
    id: "shell",
    title: "Shell command",
    group: OpGroup::Process,
    help: "Pipe the input through a command; its stdout is the output",
    description: "Runs the command with sh -c in a new empty folder, the input on stdin. Output is stdout only; a non-zero exit, a timeout or output over the cap fails the step, with the first line of stderr as the reason. Runs only in the recipe view, on Bake, after you confirmed the exact command. Without network where the machine can isolate it.",
    names: &[],
    keywords: &[],
    args: SHELL_ARGS,
    build: build_shell,
    summary: Some(summary_shell),
};

/// `python`: a python3 `transform(data, ctx)`.
pub const PYTHON: OpSpec = OpSpec {
    id: "python",
    title: "Python",
    group: OpGroup::Process,
    help: "Transform the input with python3's transform(data, ctx)",
    description: "Runs python3 (isolated mode) once per recipe run and calls transform(data, ctx) for every input of the step; it returns bytes or str (UTF-8). ctx.registers holds the registers in scope as bytes. print() goes to the step's log. Runs only in the recipe view, on Bake, after you confirmed the exact code.",
    names: &[],
    keywords: &[],
    args: PYTHON_ARGS,
    build: build_python,
    summary: Some(summary_python),
};

/// The process steps (not in any catalog group).
pub(crate) const ALL: &[OpSpec] = &[SHELL, PYTHON];

/// Whether `id` (canonical) is a process step.
pub fn is_process_op(id: &str) -> bool {
    ALL.iter().any(|s| s.id == id)
}

/// Where a python step's code comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PythonSource {
    /// Inline `code`, travelling with the recipe.
    Inline(String),
    /// A `script` file name, resolved in the scripts folder at run time.
    Script(String),
}

/// What a process step runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessKind {
    /// `sh -c <command>`.
    Shell {
        /// The command line as written.
        command: String,
    },
    /// python3 with the runner.
    Python {
        /// The code or the script's name.
        source: PythonSource,
    },
}

/// A built process step. Never runs on its own: the recipe executor runs
/// it ([`Operation::process`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessOp {
    /// What it runs.
    pub kind: ProcessKind,
    /// Time the step may take (in all, for a python step).
    pub timeout: Duration,
    /// Whether the program may use the network.
    pub network: bool,
}

impl ProcessOp {
    /// `shell` or `python`.
    pub fn id(&self) -> &'static str {
        match self.kind {
            ProcessKind::Shell { .. } => SHELL.id,
            ProcessKind::Python { .. } => PYTHON.id,
        }
    }
}

impl Operation for ProcessOp {
    fn id(&self) -> &str {
        ProcessOp::id(self)
    }

    fn apply_within(&self, _input: &[u8], _limit: usize) -> Result<Vec<u8>, OpError> {
        Err(OpError::Process(ProcessError::NotPermitted))
    }

    fn class(&self) -> OpClass {
        OpClass::Process
    }

    fn cost(&self, input_len: usize) -> Cost {
        Cost::linear(input_len)
    }

    fn process(&self) -> Option<&ProcessOp> {
        Some(self)
    }
}

fn timeout_of(args: &Args) -> Duration {
    Duration::from_secs(
        u64::try_from(args.int("timeout_s"))
            .unwrap_or(1)
            .clamp(1, 120),
    )
}

fn build_shell(v: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = Args::parse(SHELL_ARGS, v)?;
    if let Some(key) = args.missing() {
        return Err(ArgsError::Missing {
            key: key.to_owned(),
        });
    }
    let command = args.text("command");
    if command.trim().is_empty() {
        return Err(ArgsError::Invalid {
            key: "command".into(),
            reason: "no command".into(),
        });
    }
    if command.contains('\0') {
        return Err(ArgsError::Invalid {
            key: "command".into(),
            reason: "a NUL byte".into(),
        });
    }
    Ok(Box::new(ProcessOp {
        kind: ProcessKind::Shell {
            command: command.to_owned(),
        },
        timeout: timeout_of(&args),
        network: args.flag("network"),
    }))
}

/// Why a `script` name is refused, if it is.
pub fn script_name_problem(name: &str) -> Option<&'static str> {
    if name.contains(['/', '\\']) || name.contains("..") {
        Some("a file name only: no folder, no ..")
    } else if name.starts_with('.') {
        Some("not a hidden file")
    } else if name.chars().any(char::is_control) || name.contains(':') {
        Some("a plain file name")
    } else if !name.ends_with(".py") {
        Some("a .py file")
    } else {
        None
    }
}

fn build_python(v: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = Args::parse(PYTHON_ARGS, v)?;
    let code = args.text("code");
    let script = args.text("script");
    let source = match (code.trim().is_empty(), script.is_empty()) {
        (false, true) => {
            if code.contains('\0') {
                return Err(ArgsError::Invalid {
                    key: "code".into(),
                    reason: "a NUL byte".into(),
                });
            }
            PythonSource::Inline(code.to_owned())
        }
        (true, false) => {
            if let Some(why) = script_name_problem(script) {
                return Err(ArgsError::Invalid {
                    key: "script".into(),
                    reason: why.into(),
                });
            }
            PythonSource::Script(script.to_owned())
        }
        (true, true) => {
            return Err(ArgsError::Invalid {
                key: "code".into(),
                reason: "give code or a script".into(),
            })
        }
        (false, false) => {
            return Err(ArgsError::Invalid {
                key: "script".into(),
                reason: "give code or a script, not both".into(),
            })
        }
    };
    Ok(Box::new(ProcessOp {
        kind: ProcessKind::Python { source },
        timeout: timeout_of(&args),
        network: args.flag("network"),
    }))
}

fn net(v: &Value) -> &'static str {
    if v.get("network").and_then(Value::as_bool) == Some(true) {
        "network on"
    } else {
        "network off"
    }
}

fn summary_shell(v: &Value) -> String {
    let command = v.get("command").and_then(Value::as_str).unwrap_or("");
    let first = command.lines().next().unwrap_or("");
    format!(
        "{} · {}",
        crate::transmuter::selection::escape_display(first.as_bytes(), 60),
        net(v)
    )
}

fn summary_python(v: &Value) -> String {
    match v
        .get("script")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        Some(s) => format!(
            "{} · {}",
            crate::transmuter::selection::escape_display(s.as_bytes(), 60),
            net(v)
        ),
        None => {
            let lines = v
                .get("code")
                .and_then(Value::as_str)
                .map_or(0, |c| c.lines().count());
            format!("inline · {lines} lines · {}", net(v))
        }
    }
}

/// Why a process step did not produce output.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ProcessError {
    /// The run was not started by a bake ([`crate::recipe::RunLimits::process`]
    /// is unset): previews and automatic runs never start a program.
    #[error("runs a program: bake the recipe to run it")]
    NotPermitted,
    /// The master switch is off.
    #[error("process steps are off ([transmutations] process_steps in config.toml)")]
    Off,
    /// This exact command or code was not approved yet.
    #[error("not approved yet: confirm this {what} to run it")]
    NotApproved {
        /// `command` or `code`.
        what: &'static str,
        /// The hash to approve ([`crate::recipe::process_hash`]).
        hash: String,
    },
    /// The program exited with a failure. `detail` is the first line of
    /// stderr (shell) or the last line of the traceback (python), escaped.
    #[error("{exit}{}", if .detail.is_empty() { String::new() } else { format!(": {}", .detail) })]
    Failed {
        /// `exit 2`, `signal 9`, `exception`.
        exit: String,
        /// The detail line, escaped.
        detail: String,
    },
    /// The host could not run it (start, timeout, cap, frame), its words.
    #[error("{0}")]
    Host(String),
    /// No usable python 3 interpreter.
    #[error("python 3 not found ({0})")]
    Interpreter(String),
    /// The script file could not be read.
    #[error("script {name}: {reason}")]
    Script {
        /// The file name.
        name: String,
        /// Why.
        reason: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn shell_builds_from_its_arguments_and_refuses_an_empty_command() {
        let op = build_shell(&json!({"command": "jq -c .user", "timeout_s": 3})).unwrap();
        let p = op.process().unwrap();
        assert_eq!(
            p.kind,
            ProcessKind::Shell {
                command: "jq -c .user".into()
            }
        );
        assert_eq!(p.timeout, Duration::from_secs(3));
        assert!(!p.network, "network is off by default");
        assert_eq!(op.class(), OpClass::Process);
        assert!(build_shell(&json!({"command": "  "})).is_err());
        assert!(build_shell(&json!({})).is_err());
        assert!(build_shell(&json!({"command": "x", "timeout_s": 0})).is_err());
        assert!(build_shell(&json!({"command": "x", "timeout_s": 121})).is_err());
        assert!(build_shell(&json!({"command": "x", "env": "A=1"})).is_err());
    }

    #[test]
    fn a_process_step_never_runs_on_its_own() {
        let op = build_shell(&json!({"command": "touch /tmp/hexe-should-not-exist"})).unwrap();
        assert_eq!(
            op.apply(b"x"),
            Err(OpError::Process(ProcessError::NotPermitted))
        );
    }

    #[test]
    fn python_takes_code_or_a_plain_script_name() {
        let op = build_python(&json!({"code": "def transform(d, c):\n    return d\n"})).unwrap();
        assert!(matches!(
            op.process().unwrap().kind,
            ProcessKind::Python {
                source: PythonSource::Inline(_)
            }
        ));
        assert_eq!(op.process().unwrap().timeout, Duration::from_secs(5));
        let op = build_python(&json!({"script": "sign.py"})).unwrap();
        assert_eq!(
            op.process().unwrap().kind,
            ProcessKind::Python {
                source: PythonSource::Script("sign.py".into())
            }
        );
        for bad in [
            json!({}),
            json!({"code": "x", "script": "a.py"}),
            json!({"script": "../a.py"}),
            json!({"script": "dir/a.py"}),
            json!({"script": "a\\b.py"}),
            json!({"script": ".hidden.py"}),
            json!({"script": "a.sh"}),
            json!({"code": "x".repeat(MAX_CODE + 1)}),
        ] {
            assert!(build_python(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn process_steps_are_resolvable_but_not_in_the_catalog() {
        assert!(super::super::lookup("shell").is_some());
        assert!(super::super::resolve_builtin("Python").is_some());
        assert!(!super::super::builtins().any(|s| is_process_op(s.id)));
        assert!(!crate::ops::OpRegistry::builtin()
            .catalog()
            .iter()
            .any(|e| is_process_op(&e.id)));
    }

    #[test]
    fn summaries_escape_the_command() {
        let s = summary_shell(&json!({"command": "printf '\u{202e}x'\nsecond"}));
        assert!(s.contains("\\u{202e}"), "{s}");
        assert!(!s.contains("second"));
        assert!(s.ends_with("network off"));
    }
}
