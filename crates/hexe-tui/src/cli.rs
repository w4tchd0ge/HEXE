//! Command-line parsing.
//!
//! Deliberately hand-rolled: hexe takes a handful of flags, and `--help` /
//! `--version` must be answered before any terminal or logging setup. A full
//! argument-parser dependency (clap) would add compile time for no benefit yet.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::path::PathBuf;

/// Options for a normal (interactive) run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Options {
    /// `--debug`: log `hexe*` targets at debug level.
    pub debug: bool,
    /// `--log-dir <path>`: write logs (and crash reports) here instead of the
    /// platform data directory.
    pub log_dir: Option<PathBuf>,
    /// `--config-dir <path>`: read `config.toml`, `keymap.toml` and
    /// `theme.toml` from here instead of the platform config directory.
    pub config_dir: Option<PathBuf>,
    /// `--data-dir <path>`: keep the CA and project history here instead of
    /// the platform data directory.
    pub data_dir: Option<PathBuf>,
    /// `--project <name|path>`: the project to open (V0; see
    /// [`crate::project::classify`]). Default: the last one opened.
    pub project: Option<PathBuf>,
    /// `--list-projects`: print the projects and exit.
    pub list_projects: bool,
    /// `--temp`: start in a new temporary project (deleted on quit unless
    /// saved), without the startup prompt.
    pub temp: bool,
    /// `--example`: open a fresh example project with the demo shop (Q7),
    /// discarded on quit.
    pub example: bool,
    /// `--fully-controlled`: a local agent may read and do everything over
    /// the tree watch socket ([`crate::watch::control`]).
    pub fully_controlled: bool,
}

/// What the command line asks hexe to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Invocation {
    /// Start the TUI.
    Run(Options),
    /// Print usage and exit 0.
    Help,
    /// Print the version and exit 0.
    Version,
    /// Print the built-in `config.toml` and exit 0.
    PrintDefaultConfig,
    /// Run a hidden render worker subprocess (`--render-worker <kind>`,
    /// e.g. `pdf`). Not shown in `--help`: hexe spawns this itself to
    /// render hostile content in a sandbox (R7).
    RenderWorker(String),
    /// `hexe launch`: open HEXE in its own terminal window.
    Launch(LaunchOptions),
    /// `hexe docs-shots`: render the documentation's screenshots (hidden
    /// dev command, not shown in `--help`; see [`crate::docs_shots`]).
    DocsShots(DocsShotsOptions),
    /// `hexe ui …`: read a running HEXE's tree watch ([`crate::watch`]).
    Ui(UiOptions),
    /// `hexe konsole install|remove`: HEXE's Konsole profile in the user's
    /// Konsole directory ([`crate::launch::konsole_install`]).
    Konsole(KonsoleOptions),
}

/// What `hexe konsole` does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KonsoleCommand {
    /// Write the files.
    Install,
    /// Delete them again.
    Remove,
}

/// `hexe konsole install|remove [--dir PATH] [--force]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KonsoleOptions {
    /// The request.
    pub command: KonsoleCommand,
    /// `--dir`: this directory instead of the user's Konsole one.
    pub dir: Option<PathBuf>,
    /// `--force`: replace or remove changed files without asking.
    pub force: bool,
}

/// What `hexe ui` asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiCommand {
    /// The visible tree, focus, view and size.
    Snapshot,
    /// The stream of events until Ctrl+C.
    Watch,
    /// The focused node with its ancestors and actions.
    Focus,
    /// Every node with its id and actions.
    Nodes,
    /// Run an action on a node (`--fully-controlled`, as all below).
    Act {
        /// The node's id.
        node: String,
        /// The action's name.
        action: String,
    },
    /// Press keys (keymap syntax, separated by spaces).
    Key(String),
    /// Type text.
    Type(String),
    /// Click a cell.
    Click {
        /// The column, from 0.
        x: u16,
        /// The row, from 0.
        y: u16,
        /// The right button.
        right: bool,
    },
    /// The screen as text.
    Screen,
}

/// `hexe ui <command> [--pid N] [--redact] [--since S]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiOptions {
    /// The request.
    pub command: UiCommand,
    /// `--pid`: this HEXE (default: the newest that answers).
    pub pid: Option<u32>,
    /// `--redact`: a target's text as its byte length.
    pub redact: bool,
    /// `--since`: `watch` replays the events of the last S seconds first.
    pub since: Option<u64>,
}

/// `hexe docs-shots --scenes <FILE> --out <DIR> [--only <NAME>]... [--text]`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DocsShotsOptions {
    /// `--scenes`: the scene file (TOML).
    pub scenes: PathBuf,
    /// `--out`: the directory the SVGs are written to (created).
    pub out: PathBuf,
    /// `--only`: run just these scenes (repeatable; default: all).
    pub only: Vec<String>,
    /// `--text`: also write each shot's plain text as `<shot>.txt`.
    pub text: bool,
}

/// `hexe launch [--term T] [--no-user-style] [-- <hexe args>]`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LaunchOptions {
    /// `--term`: the terminal to open (else `[launch] terminal`, else
    /// detection).
    pub term: Option<crate::launch::Terminal>,
    /// `--no-user-style`: leave the user's own terminal config out.
    pub no_user_style: bool,
    /// The arguments after `--`, byte-exact, passed to the launched hexe.
    pub args: Vec<OsString>,
    /// The same arguments, parsed (they are checked before any window
    /// opens; also what runs here when no terminal is found).
    pub run: Options,
}

/// A command line hexe does not understand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArgError {
    /// An argument that is not a known flag.
    Unknown(String),
    /// A flag that needs a value was last on the line.
    MissingValue(&'static str),
    /// The same single-valued flag was given twice.
    Duplicate(&'static str),
    /// Two flags that cannot be used together.
    Conflict(&'static str, &'static str),
    /// A flag given a value it does not take (`--term`'s terminal).
    BadValue(&'static str, String),
    /// An argument after `hexe launch --` that a launched window cannot
    /// use (`--help`, `--list-projects`, another `launch`, …).
    NotLaunchable(String),
}

impl fmt::Display for ArgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown(a) => write!(f, "unknown argument '{a}'"),
            Self::MissingValue(flag) => write!(f, "{flag} needs a value"),
            Self::Duplicate(flag) => write!(f, "{flag} given more than once"),
            Self::Conflict(a, b) => write!(f, "{a} and {b} cannot be used together"),
            Self::BadValue(flag, v) => write!(
                f,
                "{flag} '{v}' is not one of {}",
                crate::launch::TERMINAL_VALUES.trim_start_matches("auto, ")
            ),
            Self::NotLaunchable(a) => {
                write!(f, "'{a}' cannot be passed to a launched hexe")
            }
        }
    }
}

impl std::error::Error for ArgError {}

/// Usage text for `--help` and argument errors.
pub fn usage() -> String {
    format!(
        "hexe {version}: HEXE, the HTTP EXploitation Engine
A terminal workbench for web application security testing.

Usage: hexe [OPTIONS]
       hexe launch [--term kitty|wezterm|ghostty|konsole] [--no-user-style]
                   [-- OPTIONS]
       hexe konsole install|remove [--dir PATH] [--force]
       hexe ui snapshot|nodes|watch|focus [--pid N] [--redact] [--since SECONDS]
       hexe ui act NODE ACTION|key KEYS|type TEXT|click X Y|screen [--pid N]

Commands:
  launch             Open HEXE in its own terminal window with a HEXE-owned
                     terminal config, so the terminal's shortcuts do not take
                     Ctrl/Alt keys. Terminal: --term, else [launch] terminal
                     in config.toml, else the first of kitty, ghostty,
                     wezterm, konsole on PATH (ghostty and konsole not on
                     macOS); none found: HEXE runs here. OPTIONS after -- go
                     to the launched hexe
    --term <TERMINAL>
                     The terminal to open (kitty, wezterm, ghostty or
                     konsole)
    --no-user-style  Leave your own terminal config (colours, font) out
                     (konsole never reads it)
  konsole            install: put HEXE's Konsole profile, colours, key table
                     and shortcut scheme into your Konsole directory
                     (~/.local/share/konsole) and list what was written.
                     remove: delete them again. A file you changed is only
                     touched after you say yes. Your default profile and
                     konsolerc stay as they are
    --dir <PATH>     Another directory
    --force          Do not ask about changed files
  ui                 Read a running HEXE's semantic tree over its local tree
                     watch socket ([ui] tree_watch = true, Settings › Display):
                     snapshot (the visible tree, focus, view, size), watch
                     (focus changes, actions, views, dialogs, toasts; until
                     Ctrl+C) or focus (the focused node, its ancestors and
                     actions), nodes (every node with its id and actions).
                     It shows whatever is on screen, captured traffic too.
                     Of a HEXE started with --fully-controlled also: act (run
                     a node's action), key (press keys, \"ctrl+t j enter\"),
                     type (text), click (a cell from 0,0; --right), screen
                     (the screen as text, dialogs too)
    --pid <N>        That HEXE (default: the newest one running)
    --redact         Replace a target's text with its length in bytes
    --since <SECONDS>
                     watch: first replay the events of the last SECONDS

Options:
  --debug            Log hexe's own modules at debug level (default: info)
  --log-dir <PATH>   Write log files and crash reports under PATH
  --config-dir <PATH>
                     Read config.toml, keymap.toml and theme.toml from PATH
                     (default: {config_dir})
  --data-dir <PATH>  Keep the CA (ca/), history (projects/) and the
                     tutorial's progress (tutorial.toml) under PATH
                     (default: {data_dir})
  --project <NAME|PATH>
                     Open this project: a NAME lives under projects/ in the
                     data directory, a PATH (containing '/' or starting with
                     '.' or '~') is any directory. Created if missing.
                     Default: the startup prompt ([startup] mode in
                     config.toml)
  --temp             Start in a new temporary project, deleted on quit
                     unless saved (palette: Save project as…)
  --example          Start in a new example project with the demo shop
                     (loopback only; nothing leaves this machine),
                     deleted on quit
  --fully-controlled Let a local agent read and do everything you can, over
                     the tree watch socket (hexe ui): send traffic, change
                     scope, answer confirms. Your user's programs only, for
                     this run only
  --list-projects    List the projects and exit
  --print-default-config
                     Print the built-in config.toml (commented reference)
                     and exit; redirect it into your config directory
  -h, --help         Print this help and exit
  -V, --version      Print the version and exit

Environment:
  HEXE_LOG           tracing filter directive (e.g. 'hexe=trace,info');
                     overrides --debug
  HEXE_LAUNCHED      Set to 1 in a window opened by hexe launch; hexe launch
                     there runs HEXE in that window instead of opening another

Only test systems you own or are authorised to test.
",
        version = hexe_core::VERSION,
        config_dir =
            crate::config::default_dir().map_or_else(|| "none found".to_owned(), |d| safe_path(&d)),
        data_dir = crate::logging::default_base_dir()
            .map_or_else(|| "none found".to_owned(), |d| safe_path(&d)),
    )
}

/// Parses the arguments *after* the program name.
///
/// `--help`/`--version`/`--print-default-config` win as soon as they are
/// seen, so `hexe --bogus -h` still prints help. Value flags accept both
/// `--flag PATH` and `--flag=PATH`.
pub fn parse<I>(args: I) -> Result<Invocation, ArgError>
where
    I: IntoIterator<Item = OsString>,
{
    let mut args = args.into_iter().peekable();
    if args.peek().is_some_and(|a| a == "launch") {
        args.next();
        return parse_launch(args);
    }
    if args.peek().is_some_and(|a| a == "ui") {
        args.next();
        return parse_ui(args);
    }
    if args.peek().is_some_and(|a| a == "konsole") {
        args.next();
        return parse_konsole(args);
    }
    // Hidden dev command: the documentation's screenshots.
    if args.peek().is_some_and(|a| a == "docs-shots") {
        args.next();
        return parse_docs_shots(args);
    }
    let mut opts = Options::default();
    let mut first_error: Option<ArgError> = None;
    while let Some(arg) = args.next() {
        let text = arg.to_string_lossy();
        match text.as_ref() {
            "-h" | "--help" => return Ok(Invocation::Help),
            "-V" | "--version" => return Ok(Invocation::Version),
            "--print-default-config" => return Ok(Invocation::PrintDefaultConfig),
            // Hidden: hexe re-invokes itself as a sandboxed render worker.
            // It wins immediately and takes exactly one value.
            "--render-worker" => return render_worker(args.next()),
            // Boolean flags are rejected when repeated, like the value flags
            // below (QA-9): a second `--debug` is a mistake, not a no-op.
            "--debug" => set_flag(&mut opts.debug, "--debug", &mut first_error),
            "--list-projects" => {
                set_flag(&mut opts.list_projects, "--list-projects", &mut first_error);
            }
            "--temp" => set_flag(&mut opts.temp, "--temp", &mut first_error),
            "--example" => set_flag(&mut opts.example, "--example", &mut first_error),
            "--fully-controlled" => set_flag(
                &mut opts.fully_controlled,
                "--fully-controlled",
                &mut first_error,
            ),
            other => {
                if let Some(v) = eq_value(&arg, "--render-worker") {
                    return render_worker(Some(v));
                }
                let Some((flag, inline)) = value_flag(&arg) else {
                    first_error.get_or_insert(ArgError::Unknown(other.to_owned()));
                    continue;
                };
                // `--flag=VALUE` or `--flag VALUE` (the next token, even if
                // it looks like a flag).
                // An empty value is missing: an empty path would silently
                // mean the working directory.
                let value = match inline {
                    Some(v) => Some(v),
                    None => args.next(),
                }
                .filter(|v| !v.is_empty())
                .map(PathBuf::from);
                let Some(value) = value else {
                    first_error.get_or_insert(ArgError::MissingValue(flag));
                    continue;
                };
                let slot = match flag {
                    "--log-dir" => &mut opts.log_dir,
                    "--data-dir" => &mut opts.data_dir,
                    "--project" => &mut opts.project,
                    _ => &mut opts.config_dir,
                };
                if slot.is_some() {
                    first_error.get_or_insert(ArgError::Duplicate(flag));
                } else {
                    *slot = Some(value);
                }
            }
        }
    }
    if opts.temp && opts.project.is_some() {
        first_error.get_or_insert(ArgError::Conflict("--temp", "--project"));
    }
    if opts.example && opts.project.is_some() {
        first_error.get_or_insert(ArgError::Conflict("--example", "--project"));
    }
    if opts.example && opts.temp {
        first_error.get_or_insert(ArgError::Conflict("--example", "--temp"));
    }
    match first_error {
        Some(e) => Err(e),
        None => Ok(Invocation::Run(opts)),
    }
}

/// The next argument of a `ui` request, taken literally.
fn operand<I>(args: &mut I, of: &'static str) -> Result<String, ArgError>
where
    I: Iterator<Item = OsString>,
{
    args.next()
        .map(|v| v.to_string_lossy().into_owned())
        .filter(|v| !v.is_empty())
        .ok_or(ArgError::MissingValue(of))
}

/// Parses what follows `ui`: the request, then its flags.
fn parse_ui<I>(mut args: I) -> Result<Invocation, ArgError>
where
    I: Iterator<Item = OsString>,
{
    let Some(cmd) = args.next() else {
        return Err(ArgError::MissingValue("ui"));
    };
    let command = match cmd.to_string_lossy().as_ref() {
        "-h" | "--help" => return Ok(Invocation::Help),
        "snapshot" => UiCommand::Snapshot,
        "watch" => UiCommand::Watch,
        "focus" => UiCommand::Focus,
        "nodes" => UiCommand::Nodes,
        "screen" => UiCommand::Screen,
        "act" => UiCommand::Act {
            node: operand(&mut args, "ui act")?,
            action: operand(&mut args, "ui act")?,
        },
        "key" => UiCommand::Key(operand(&mut args, "ui key")?),
        "type" => UiCommand::Type(operand(&mut args, "ui type")?),
        "click" => {
            let mut cell = || {
                let v = operand(&mut args, "ui click")?;
                v.parse()
                    .map_err(|_| ArgError::Unknown(format!("ui click {v}")))
            };
            UiCommand::Click {
                x: cell()?,
                y: cell()?,
                right: false,
            }
        }
        other => return Err(ArgError::Unknown(format!("ui {other}"))),
    };
    let mut opts = UiOptions {
        command,
        pid: None,
        redact: false,
        since: None,
    };
    while let Some(arg) = args.next() {
        let text = arg.to_string_lossy().into_owned();
        let (flag, inline) = match text.split_once('=') {
            Some((f, v)) => (f.to_owned(), Some(v.to_owned())),
            None => (text.clone(), None),
        };
        match flag.as_str() {
            "-h" | "--help" => return Ok(Invocation::Help),
            "--redact" if inline.is_none() => {
                if opts.redact {
                    return Err(ArgError::Duplicate("--redact"));
                }
                opts.redact = true;
            }
            "--right" if inline.is_none() => match &mut opts.command {
                UiCommand::Click { right, .. } => *right = true,
                _ => return Err(ArgError::Unknown(text)),
            },
            "--pid" | "--since" => {
                let name: &'static str = if flag == "--pid" { "--pid" } else { "--since" };
                let value = inline
                    .or_else(|| args.next().map(|v| v.to_string_lossy().into_owned()))
                    .filter(|v| !v.is_empty())
                    .ok_or(ArgError::MissingValue(name))?;
                if name == "--pid" {
                    if opts.pid.is_some() {
                        return Err(ArgError::Duplicate(name));
                    }
                    opts.pid = Some(
                        value
                            .parse()
                            .map_err(|_| ArgError::Unknown(format!("--pid {value}")))?,
                    );
                } else {
                    if opts.since.is_some() {
                        return Err(ArgError::Duplicate(name));
                    }
                    if opts.command != UiCommand::Watch {
                        return Err(ArgError::Conflict("--since", "snapshot/focus"));
                    }
                    let s: u64 = value
                        .parse()
                        .map_err(|_| ArgError::Unknown(format!("--since {value}")))?;
                    opts.since = Some(s);
                }
            }
            _ => return Err(ArgError::Unknown(text)),
        }
    }
    Ok(Invocation::Ui(opts))
}

/// Parses what follows `konsole`: the request, then its flags.
fn parse_konsole<I>(mut args: I) -> Result<Invocation, ArgError>
where
    I: Iterator<Item = OsString>,
{
    let Some(cmd) = args.next() else {
        return Err(ArgError::MissingValue("konsole"));
    };
    let command = match cmd.to_string_lossy().as_ref() {
        "-h" | "--help" => return Ok(Invocation::Help),
        "install" => KonsoleCommand::Install,
        "remove" => KonsoleCommand::Remove,
        other => return Err(ArgError::Unknown(format!("konsole {other}"))),
    };
    let mut opts = KonsoleOptions {
        command,
        dir: None,
        force: false,
    };
    let mut first_error: Option<ArgError> = None;
    while let Some(arg) = args.next() {
        if arg == "-h" || arg == "--help" {
            return Ok(Invocation::Help);
        }
        if arg == "--force" {
            set_flag(&mut opts.force, "--force", &mut first_error);
            continue;
        }
        let value = if arg == "--dir" {
            args.next()
        } else if let Some(v) = eq_value(&arg, "--dir") {
            Some(v)
        } else {
            let text = arg.to_string_lossy().into_owned();
            first_error.get_or_insert(ArgError::Unknown(text));
            continue;
        };
        match value.filter(|v| !v.is_empty()) {
            None => {
                first_error.get_or_insert(ArgError::MissingValue("--dir"));
            }
            Some(_) if opts.dir.is_some() => {
                first_error.get_or_insert(ArgError::Duplicate("--dir"));
            }
            Some(v) => opts.dir = Some(PathBuf::from(v)),
        }
    }
    match first_error {
        Some(e) => Err(e),
        None => Ok(Invocation::Konsole(opts)),
    }
}

/// Parses what follows `launch`: its own flags, then `--` and the
/// arguments for the launched hexe (checked here, so a mistake is reported
/// now and not in a window that closes at once).
fn parse_launch<I>(mut args: I) -> Result<Invocation, ArgError>
where
    I: Iterator<Item = OsString>,
{
    let mut opts = LaunchOptions::default();
    let mut first_error: Option<ArgError> = None;
    while let Some(arg) = args.next() {
        let text = arg.to_string_lossy();
        let term_value = match text.as_ref() {
            "-h" | "--help" => return Ok(Invocation::Help),
            "--" => {
                opts.args = args.by_ref().collect();
                break;
            }
            "--no-user-style" => {
                set_flag(&mut opts.no_user_style, "--no-user-style", &mut first_error);
                continue;
            }
            "--term" => Some(args.next()),
            _ => eq_value(&arg, "--term").map(Some),
        };
        let Some(value) = term_value else {
            first_error.get_or_insert(ArgError::Unknown(text.into_owned()));
            continue;
        };
        let Some(value) = value.filter(|v| !v.is_empty()) else {
            first_error.get_or_insert(ArgError::MissingValue("--term"));
            continue;
        };
        let value = value.to_string_lossy().into_owned();
        match crate::launch::Terminal::parse(&value) {
            Some(_) if opts.term.is_some() => {
                first_error.get_or_insert(ArgError::Duplicate("--term"));
            }
            Some(t) => opts.term = Some(t),
            None => {
                first_error.get_or_insert(ArgError::BadValue("--term", value));
            }
        }
    }
    if let Some(e) = first_error {
        return Err(e);
    }
    // Refused before parsing the passthrough: parsing it would recurse
    // once per nested `launch --` (a stack overflow for a long argv).
    if opts.args.first().is_some_and(|a| a == "launch") {
        return Err(ArgError::NotLaunchable("launch".to_owned()));
    }
    opts.run = match parse(opts.args.iter().cloned())? {
        Invocation::Run(o) if o.list_projects => {
            return Err(ArgError::NotLaunchable("--list-projects".to_owned()))
        }
        Invocation::Run(o) => o,
        other => {
            let flag = match other {
                Invocation::Help => "--help",
                Invocation::Version => "--version",
                Invocation::PrintDefaultConfig => "--print-default-config",
                Invocation::RenderWorker(_) => "--render-worker",
                Invocation::DocsShots(_) => "docs-shots",
                Invocation::Ui(_) => "ui",
                Invocation::Konsole(_) => "konsole",
                Invocation::Launch(_) | Invocation::Run(_) => "launch",
            };
            return Err(ArgError::NotLaunchable(flag.to_owned()));
        }
    };
    Ok(Invocation::Launch(opts))
}

/// Parses what follows `docs-shots`. Value flags accept `--flag VALUE`
/// and `--flag=VALUE`; `--scenes` and `--out` are required.
fn parse_docs_shots<I>(mut args: I) -> Result<Invocation, ArgError>
where
    I: Iterator<Item = OsString>,
{
    const FLAGS: [&str; 3] = ["--scenes", "--out", "--only"];
    let mut scenes: Option<PathBuf> = None;
    let mut out: Option<PathBuf> = None;
    let mut opts = DocsShotsOptions::default();
    while let Some(arg) = args.next() {
        if arg == "--text" {
            opts.text = true;
            continue;
        }
        let found = FLAGS.into_iter().find_map(|flag| {
            if arg == flag {
                return Some((flag, None));
            }
            eq_value(&arg, flag).map(|v| (flag, Some(v)))
        });
        let Some((flag, inline)) = found else {
            return Err(ArgError::Unknown(arg.to_string_lossy().into_owned()));
        };
        let value = match inline {
            Some(v) => Some(v),
            None => args.next(),
        };
        let Some(value) = value.filter(|v| !v.is_empty()) else {
            return Err(ArgError::MissingValue(flag));
        };
        let single = match flag {
            "--scenes" => &mut scenes,
            "--out" => &mut out,
            _ => {
                opts.only.push(value.to_string_lossy().into_owned());
                continue;
            }
        };
        if single.is_some() {
            return Err(ArgError::Duplicate(flag));
        }
        *single = Some(PathBuf::from(value));
    }
    opts.scenes = scenes.ok_or(ArgError::MissingValue("--scenes"))?;
    opts.out = out.ok_or(ArgError::MissingValue("--out"))?;
    Ok(Invocation::DocsShots(opts))
}

/// Sets a boolean flag, recording a [`ArgError::Duplicate`] if it was already
/// set (QA-9): boolean flags are rejected when repeated, like value flags.
fn set_flag(slot: &mut bool, flag: &'static str, first_error: &mut Option<ArgError>) {
    if *slot {
        first_error.get_or_insert(ArgError::Duplicate(flag));
    } else {
        *slot = true;
    }
}

/// Builds a [`Invocation::RenderWorker`] from the flag's value, or reports
/// the missing value. The kind is validated where it is dispatched.
fn render_worker(value: Option<OsString>) -> Result<Invocation, ArgError> {
    match value.filter(|v| !v.is_empty()) {
        Some(kind) => Ok(Invocation::RenderWorker(
            kind.to_string_lossy().into_owned(),
        )),
        None => Err(ArgError::MissingValue("--render-worker")),
    }
}

/// Flags taking a path value.
pub const VALUE_FLAGS: [&str; 4] = ["--log-dir", "--config-dir", "--data-dir", "--project"];

/// Recognises `--flag` (value in the next argument) or `--flag=VALUE` for a
/// [`VALUE_FLAGS`] entry. The value keeps non-UTF-8 bytes intact on unix: a
/// lossy conversion would point hexe at a different directory.
fn value_flag(arg: &OsStr) -> Option<(&'static str, Option<OsString>)> {
    VALUE_FLAGS.into_iter().find_map(|flag| {
        if arg == flag {
            return Some((flag, None));
        }
        eq_value(arg, flag).map(|v| (flag, Some(v)))
    })
}

/// The `VALUE` of `FLAG=VALUE`, byte-exact where the platform allows.
fn eq_value(arg: &OsStr, flag: &str) -> Option<OsString> {
    if let Some(text) = arg.to_str() {
        return text
            .strip_prefix(flag)?
            .strip_prefix('=')
            .map(OsString::from);
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        arg.as_bytes()
            .strip_prefix(flag.as_bytes())?
            .strip_prefix(b"=")
            .map(|v| OsStr::from_bytes(v).to_os_string())
    }
    #[cfg(not(unix))]
    {
        arg.to_string_lossy()
            .strip_prefix(flag)?
            .strip_prefix('=')
            .map(OsString::from)
    }
}

/// `s` safe to print to a terminal (QA-65): ASCII controls (ESC, BEL, …)
/// become `\xNN`, other hidden characters (C1 controls, bidi overrides,
/// zero-width and formatting characters) `U+XXXX`, as in the message
/// editor. Everything else is kept, so ordinary names read as typed.
/// Use it for every name, path or error text that reaches stdout/stderr:
/// they come from the disk, the environment or the command line.
pub fn safe_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        push_safe(&mut out, c);
    }
    out
}

/// [`safe_text`] for a multi-line message (a config parse error with its
/// source excerpt): line breaks are kept, everything else is escaped.
pub fn safe_lines(s: &str) -> String {
    s.split('\n').map(safe_text).collect::<Vec<_>>().join("\n")
}

fn push_safe(out: &mut String, c: char) {
    use std::fmt::Write as _;
    if c.is_ascii_control() {
        let _ = write!(out, "\\x{:02x}", u32::from(c));
    } else if hexe_core::http::display::is_hidden_char(c) {
        let _ = write!(out, "U+{:04X}", u32::from(c));
    } else {
        out.push(c);
    }
}

/// A path for the terminal: [`safe_text`], with bytes that are not UTF-8
/// shown as `\xNN` (unix) instead of being replaced.
pub fn safe_path(p: &std::path::Path) -> String {
    safe_os(p.as_os_str())
}

/// [`safe_path`] for any OS string.
pub fn safe_os(s: &OsStr) -> String {
    #[cfg(unix)]
    {
        use std::fmt::Write as _;
        use std::os::unix::ffi::OsStrExt;
        let mut out = String::new();
        for chunk in s.as_bytes().utf8_chunks() {
            for c in chunk.valid().chars() {
                push_safe(&mut out, c);
            }
            for b in chunk.invalid() {
                let _ = write!(out, "\\x{b:02x}");
            }
        }
        out
    }
    #[cfg(not(unix))]
    {
        safe_text(&s.to_string_lossy())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// QA-65: nothing that steers a terminal survives.
    #[test]
    fn safe_text_escapes_controls_bidi_and_zero_width() {
        assert_eq!(safe_text("acme-2026 ünï"), "acme-2026 ünï");
        assert_eq!(
            safe_text("a\u{1b}]0;PWNED\u{7}b\u{202e}c\u{200b}d\u{9b}e\u{7f}"),
            "a\\x1b]0;PWNED\\x07bU+202EcU+200BdU+009Be\\x7f"
        );
        assert_eq!(safe_text("line\nbreak\r"), "line\\x0abreak\\x0d");
        let out = safe_text("\u{1b}[2J\u{2066}\u{feff}");
        assert!(out.chars().all(|c| !c.is_control()), "{out:?}");
        assert_eq!(safe_lines("a\u{1b}\nb\r\n"), "a\\x1b\nb\\x0d\n");
    }

    #[cfg(unix)]
    #[test]
    fn safe_path_keeps_invalid_bytes_visible() {
        use std::os::unix::ffi::OsStrExt;
        let p = std::path::Path::new(OsStr::from_bytes(b"/d/a\xff\x1b[31mb"));
        assert_eq!(safe_path(p), "/d/a\\xff\\x1b[31mb");
    }

    fn p(args: &[&str]) -> Result<Invocation, ArgError> {
        parse(args.iter().map(OsString::from))
    }

    #[test]
    fn no_args_runs_with_defaults() {
        assert_eq!(p(&[]), Ok(Invocation::Run(Options::default())));
    }

    #[test]
    fn debug_and_log_dir() {
        let want = Invocation::Run(Options {
            debug: true,
            log_dir: Some(PathBuf::from("/tmp/x")),
            config_dir: None,
            data_dir: None,
            ..Options::default()
        });
        assert_eq!(p(&["--debug", "--log-dir", "/tmp/x"]), Ok(want.clone()));
        assert_eq!(p(&["--log-dir=/tmp/x", "--debug"]), Ok(want));
    }

    #[test]
    fn help_and_version_win() {
        assert_eq!(p(&["--help"]), Ok(Invocation::Help));
        assert_eq!(p(&["-h"]), Ok(Invocation::Help));
        assert_eq!(p(&["--version"]), Ok(Invocation::Version));
        assert_eq!(p(&["-V"]), Ok(Invocation::Version));
        assert_eq!(p(&["--bogus", "--help"]), Ok(Invocation::Help));
        assert_eq!(p(&["--debug", "-V", "--help"]), Ok(Invocation::Version));
    }

    #[test]
    fn errors() {
        assert_eq!(
            p(&["--bogus"]),
            Err(ArgError::Unknown("--bogus".to_owned()))
        );
        assert_eq!(p(&["--log-dir"]), Err(ArgError::MissingValue("--log-dir")));
        assert_eq!(p(&["--log-dir="]), Err(ArgError::MissingValue("--log-dir")));
        // Regression: a separate empty value used to log into the cwd.
        assert_eq!(
            p(&["--log-dir", ""]),
            Err(ArgError::MissingValue("--log-dir"))
        );
        assert_eq!(
            p(&["--log-dir", "a", "--log-dir=b"]),
            Err(ArgError::Duplicate("--log-dir"))
        );
        // `--log-dir` consumes the next token even if it looks like a flag.
        assert_eq!(
            p(&["--log-dir", "--debug"]),
            Ok(Invocation::Run(Options {
                debug: false,
                log_dir: Some(PathBuf::from("--debug")),
                config_dir: None,
                data_dir: None,
                ..Options::default()
            }))
        );
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_log_dir_is_kept_byte_exact() {
        use std::os::unix::ffi::OsStrExt;
        let raw = b"/tmp/log\xffdir";
        let want = Ok(Invocation::Run(Options {
            debug: false,
            log_dir: Some(PathBuf::from(OsStr::from_bytes(raw))),
            config_dir: None,
            data_dir: None,
            ..Options::default()
        }));
        let mut eq = b"--log-dir=".to_vec();
        eq.extend_from_slice(raw);
        assert_eq!(parse([OsStr::from_bytes(&eq).to_os_string()]), want);
        let sep = [
            OsString::from("--log-dir"),
            OsStr::from_bytes(raw).to_os_string(),
        ];
        assert_eq!(parse(sep), want);
        // Other non-UTF-8 arguments are still rejected.
        assert!(matches!(
            parse([OsStr::from_bytes(b"--x\xff").to_os_string()]),
            Err(ArgError::Unknown(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_config_dir_is_kept_byte_exact() {
        use std::os::unix::ffi::OsStrExt;
        let raw = b"/tmp/cfg\xffdir";
        let want = Ok(Invocation::Run(Options {
            config_dir: Some(PathBuf::from(OsStr::from_bytes(raw))),
            ..Options::default()
        }));
        let mut eq = b"--config-dir=".to_vec();
        eq.extend_from_slice(raw);
        assert_eq!(parse([OsStr::from_bytes(&eq).to_os_string()]), want);
        let sep = [
            OsString::from("--config-dir"),
            OsStr::from_bytes(raw).to_os_string(),
        ];
        assert_eq!(parse(sep), want);
        // A non-UTF-8 near-miss of the flag name is still unknown.
        assert!(matches!(
            parse([OsStr::from_bytes(b"--config-dirx=\xff").to_os_string()]),
            Err(ArgError::Unknown(_))
        ));
    }

    #[test]
    fn usage_mentions_every_flag() {
        let u = usage();
        for flag in [
            "--debug",
            "--log-dir",
            "--config-dir",
            "--data-dir",
            "--project",
            "--list-projects",
            "--temp",
            "--print-default-config",
            "--help",
            "--version",
            "HEXE_LOG",
        ] {
            assert!(u.contains(flag), "{flag} missing from usage");
        }
    }

    #[test]
    fn config_dir() {
        let want = Invocation::Run(Options {
            config_dir: Some(PathBuf::from("/etc/t")),
            ..Options::default()
        });
        assert_eq!(p(&["--config-dir", "/etc/t"]), Ok(want.clone()));
        assert_eq!(p(&["--config-dir=/etc/t"]), Ok(want));
        assert_eq!(
            p(&["--config-dir"]),
            Err(ArgError::MissingValue("--config-dir"))
        );
        assert_eq!(
            p(&["--config-dir="]),
            Err(ArgError::MissingValue("--config-dir"))
        );
        assert_eq!(
            p(&["--config-dir", ""]),
            Err(ArgError::MissingValue("--config-dir"))
        );
        assert_eq!(
            p(&["--config-dir=a", "--config-dir", "b"]),
            Err(ArgError::Duplicate("--config-dir"))
        );
        // Independent of --log-dir.
        assert_eq!(
            p(&["--log-dir", "l", "--config-dir", "c", "--debug"]),
            Ok(Invocation::Run(Options {
                debug: true,
                log_dir: Some(PathBuf::from("l")),
                config_dir: Some(PathBuf::from("c")),
                data_dir: None,
                ..Options::default()
            }))
        );
        // A prefix match is not the flag.
        assert_eq!(
            p(&["--config-dirx"]),
            Err(ArgError::Unknown("--config-dirx".to_owned()))
        );
    }

    #[test]
    fn data_dir() {
        let want = Invocation::Run(Options {
            data_dir: Some(PathBuf::from("/srv/t")),
            ..Options::default()
        });
        assert_eq!(p(&["--data-dir", "/srv/t"]), Ok(want.clone()));
        assert_eq!(p(&["--data-dir=/srv/t"]), Ok(want));
        assert_eq!(
            p(&["--data-dir", ""]),
            Err(ArgError::MissingValue("--data-dir"))
        );
        assert_eq!(
            p(&["--data-dir=a", "--data-dir", "b"]),
            Err(ArgError::Duplicate("--data-dir"))
        );
    }

    #[test]
    fn project_flags() {
        let want = Invocation::Run(Options {
            project: Some(PathBuf::from("acme")),
            list_projects: true,
            ..Options::default()
        });
        assert_eq!(
            p(&["--project", "acme", "--list-projects"]),
            Ok(want.clone())
        );
        assert_eq!(p(&["--list-projects", "--project=acme"]), Ok(want));
        assert_eq!(
            p(&["--project", ""]),
            Err(ArgError::MissingValue("--project"))
        );
        assert_eq!(
            p(&["--project=a", "--project", "b"]),
            Err(ArgError::Duplicate("--project"))
        );
    }

    /// QA-9: a repeated boolean flag is rejected, like a repeated value flag.
    #[test]
    fn duplicate_boolean_flags_are_rejected() {
        assert_eq!(
            p(&["--debug", "--debug"]),
            Err(ArgError::Duplicate("--debug"))
        );
        assert_eq!(
            p(&["--list-projects", "--list-projects"]),
            Err(ArgError::Duplicate("--list-projects"))
        );
        assert_eq!(p(&["--temp", "--temp"]), Err(ArgError::Duplicate("--temp")));
        // A single use of each is still fine.
        assert_eq!(
            p(&["--debug"]),
            Ok(Invocation::Run(Options {
                debug: true,
                ..Options::default()
            }))
        );
        // The first error wins: a later duplicate does not mask an earlier one.
        assert_eq!(
            p(&["--debug", "--temp", "--temp"]),
            Err(ArgError::Duplicate("--temp"))
        );
    }

    #[test]
    fn full_control_is_a_flag_and_ui_has_its_requests() {
        assert_eq!(
            p(&["--fully-controlled"]),
            Ok(Invocation::Run(Options {
                fully_controlled: true,
                ..Options::default()
            }))
        );
        assert_eq!(p(&[]), Ok(Invocation::Run(Options::default())), "off");
        let ui = |args: &[&str]| match p(args) {
            Ok(Invocation::Ui(o)) => Some((o.command, o.pid)),
            _ => None,
        };
        assert_eq!(
            ui(&["ui", "act", "0f", "recast.cast", "--pid", "7"]),
            Some((
                UiCommand::Act {
                    node: "0f".into(),
                    action: "recast.cast".into()
                },
                Some(7)
            ))
        );
        // Text is literal, a flag's look too.
        assert_eq!(
            ui(&["ui", "type", "--pid"]),
            Some((UiCommand::Type("--pid".into()), None))
        );
        assert_eq!(
            ui(&["ui", "click", "3", "4", "--right"]),
            Some((
                UiCommand::Click {
                    x: 3,
                    y: 4,
                    right: true
                },
                None
            ))
        );
        assert!(ui(&["ui", "click", "3"]).is_none());
        assert!(ui(&["ui", "screen", "--right"]).is_none());
        assert!(ui(&["ui", "act", "0f"]).is_none());
    }

    #[test]
    fn temp_flag() {
        assert_eq!(
            p(&["--temp"]),
            Ok(Invocation::Run(Options {
                temp: true,
                ..Options::default()
            }))
        );
        assert_eq!(
            p(&["--temp", "--project", "acme"]),
            Err(ArgError::Conflict("--temp", "--project"))
        );
        assert_eq!(
            p(&["--project=acme", "--temp"]),
            Err(ArgError::Conflict("--temp", "--project"))
        );
    }

    #[test]
    fn konsole_parses_its_request_and_flags() {
        let opts = |command, dir: Option<&str>, force| {
            Ok(Invocation::Konsole(KonsoleOptions {
                command,
                dir: dir.map(PathBuf::from),
                force,
            }))
        };
        assert_eq!(
            p(&["konsole", "install"]),
            opts(KonsoleCommand::Install, None, false)
        );
        assert_eq!(
            p(&["konsole", "remove", "--force", "--dir", "/x"]),
            opts(KonsoleCommand::Remove, Some("/x"), true)
        );
        assert_eq!(p(&["konsole", "install", "-h"]), Ok(Invocation::Help));
        for bad in [
            &["konsole"][..],
            &["konsole", "uninstall"],
            &["konsole", "install", "--dir"],
            &["konsole", "install", "--dir="],
            &["konsole", "install", "--force", "--force"],
            &["konsole", "install", "--dir=/a", "--dir=/b"],
            &["konsole", "install", "extra"],
            &["launch", "--", "konsole", "install"],
        ] {
            assert!(p(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn launch_parses_its_flags_and_the_passthrough() {
        use crate::launch::Terminal;
        assert_eq!(
            p(&["launch"]),
            Ok(Invocation::Launch(LaunchOptions::default()))
        );
        let got = p(&[
            "launch",
            "--term",
            "wezterm",
            "--no-user-style",
            "--",
            "--project",
            "acme corp",
            "--debug",
        ]);
        assert_eq!(
            got,
            Ok(Invocation::Launch(LaunchOptions {
                term: Some(Terminal::Wezterm),
                no_user_style: true,
                args: ["--project", "acme corp", "--debug"]
                    .map(OsString::from)
                    .to_vec(),
                run: Options {
                    debug: true,
                    project: Some(PathBuf::from("acme corp")),
                    ..Options::default()
                },
            }))
        );
        assert!(matches!(
            p(&["launch", "--term=ghostty"]),
            Ok(Invocation::Launch(LaunchOptions {
                term: Some(Terminal::Ghostty),
                ..
            }))
        ));
        // `launch` only as the first argument.
        assert_eq!(
            p(&["--debug", "launch"]),
            Err(ArgError::Unknown("launch".to_owned()))
        );
        assert_eq!(p(&["launch", "--help"]), Ok(Invocation::Help));
    }

    #[test]
    fn launch_errors() {
        assert_eq!(
            p(&["launch", "--term", "xterm"]),
            Err(ArgError::BadValue("--term", "xterm".to_owned()))
        );
        assert_eq!(
            p(&["launch", "--term"]),
            Err(ArgError::MissingValue("--term"))
        );
        assert_eq!(
            p(&["launch", "--term="]),
            Err(ArgError::MissingValue("--term"))
        );
        assert_eq!(
            p(&["launch", "--term", "kitty", "--term=wezterm"]),
            Err(ArgError::Duplicate("--term"))
        );
        assert_eq!(
            p(&["launch", "--no-user-style", "--no-user-style"]),
            Err(ArgError::Duplicate("--no-user-style"))
        );
        // hexe's own flags go after `--`.
        assert_eq!(
            p(&["launch", "--debug"]),
            Err(ArgError::Unknown("--debug".to_owned()))
        );
        // The passthrough is checked now, not in a window that closes.
        assert_eq!(
            p(&["launch", "--", "--bogus"]),
            Err(ArgError::Unknown("--bogus".to_owned()))
        );
        assert_eq!(
            p(&["launch", "--", "--temp", "--project", "a"]),
            Err(ArgError::Conflict("--temp", "--project"))
        );
        for (arg, flag) in [
            ("--help", "--help"),
            ("-V", "--version"),
            ("--print-default-config", "--print-default-config"),
            ("--list-projects", "--list-projects"),
            ("launch", "launch"),
        ] {
            assert_eq!(
                p(&["launch", "--", arg]),
                Err(ArgError::NotLaunchable(flag.to_owned())),
                "{arg}"
            );
        }
        let e = ArgError::BadValue("--term", "xterm".to_owned()).to_string();
        assert!(e.contains("kitty, wezterm, ghostty or konsole"), "{e}");
        // Usage names the command and its flags.
        let u = usage();
        for s in ["hexe launch", "--term", "--no-user-style", "HEXE_LAUNCHED"] {
            assert!(u.contains(s), "{s}");
        }
    }

    /// QA (launch review): a deeply nested `launch -- launch -- …` is
    /// refused at the first level, not parsed recursively (a long argv
    /// would overflow the stack), and passthrough values that look like
    /// flags or hold spaces reach the launched hexe as given.
    #[test]
    fn nested_launch_is_refused_without_recursion() {
        let mut args = Vec::new();
        for _ in 0..200_000 {
            args.extend(["launch", "--"]);
        }
        assert_eq!(p(&args), Err(ArgError::NotLaunchable("launch".to_owned())));
        let got = p(&["launch", "--", "--project", "--odd name -- x", "--debug"]);
        let Ok(Invocation::Launch(l)) = got else {
            panic!("{got:?}")
        };
        assert_eq!(
            l.args,
            ["--project", "--odd name -- x", "--debug"].map(OsString::from)
        );
        assert_eq!(l.run.project, Some(PathBuf::from("--odd name -- x")));
    }

    /// `--render-worker` is unaffected by `launch`.
    #[test]
    fn render_worker_still_wins() {
        assert_eq!(
            p(&["--render-worker", "pdf"]),
            Ok(Invocation::RenderWorker("pdf".to_owned()))
        );
    }

    /// `docs-shots` is a hidden dev command with its own flags.
    #[test]
    fn docs_shots_parses_its_flags() {
        assert_eq!(
            p(&[
                "docs-shots",
                "--scenes",
                "s.toml",
                "--out=shots",
                "--only",
                "a",
                "--only=b",
                "--text"
            ]),
            Ok(Invocation::DocsShots(DocsShotsOptions {
                scenes: PathBuf::from("s.toml"),
                out: PathBuf::from("shots"),
                only: vec!["a".to_owned(), "b".to_owned()],
                text: true,
            }))
        );
        assert_eq!(
            p(&["docs-shots", "--out", "o"]),
            Err(ArgError::MissingValue("--scenes"))
        );
        assert_eq!(
            p(&["docs-shots", "--scenes", "s", "--out"]),
            Err(ArgError::MissingValue("--out"))
        );
        assert_eq!(
            p(&["docs-shots", "--scenes", "s", "--scenes", "t", "--out", "o"]),
            Err(ArgError::Duplicate("--scenes"))
        );
        assert_eq!(
            p(&["docs-shots", "--bogus"]),
            Err(ArgError::Unknown("--bogus".to_owned()))
        );
        assert!(!usage().contains("docs-shots"), "hidden from --help");
    }

    #[test]
    fn print_default_config() {
        assert_eq!(
            p(&["--print-default-config"]),
            Ok(Invocation::PrintDefaultConfig)
        );
        assert_eq!(
            p(&["--bogus", "--print-default-config"]),
            Ok(Invocation::PrintDefaultConfig)
        );
        assert_eq!(
            p(&["--print-default-config", "--help"]),
            Ok(Invocation::PrintDefaultConfig)
        );
    }
}
