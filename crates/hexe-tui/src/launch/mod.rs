//! `hexe launch`: HEXE in its own terminal window, with a HEXE-owned
//! terminal config so the terminal's own shortcuts do not take the Ctrl and
//! Alt chords HEXE binds.
//!
//! Runs before anything else (no raw mode, no log file, no runtime): errors
//! are plain stderr lines and nothing here touches terminal state.
//!
//! Everything terminal-specific sits behind [`Terminal`]: another terminal
//! is one match arm per function plus an asset in `assets/term/`. The
//! command line is built by the pure [`command`] and the config text by the
//! pure [`files::render`], so both are tested without spawning anything.
//!
//! Order: `--term`, then `[launch] terminal`, then the first of
//! [`DETECT_ORDER`] found on `PATH` (Ghostty and Konsole not on macOS). With
//! nothing found the caller prints [`NOT_FOUND_HINT`] and runs HEXE in the
//! current terminal. A HEXE started by `hexe launch` carries
//! `HEXE_LAUNCHED=1`; `hexe launch` inside it never opens another window.

pub mod files;
pub mod konsole;
pub mod konsole_install;

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::path::{Path, PathBuf};

/// Environment variable set in the launched HEXE's environment.
pub const LAUNCHED_ENV: &str = "HEXE_LAUNCHED";

/// The window class (`WM_CLASS`, Wayland app id) of the launched window,
/// matching `StartupWMClass` in `hexe.desktop`.
pub const WINDOW_CLASS: &str = "hexe";

/// Ghostty's `--class` must be a valid GTK application id (reverse DNS), so
/// a bare `hexe` is refused there; its X11 instance name is still `hexe`.
pub const GHOSTTY_APP_ID: &str = "io.hexe.Hexe";

/// The window title.
pub const WINDOW_TITLE: &str = "HEXE";

/// The `[launch] terminal` values, for messages.
pub const TERMINAL_VALUES: &str = "auto, kitty, wezterm, ghostty or konsole";

/// The one-line hint when no supported terminal is installed.
pub const NOT_FOUND_HINT: &str =
    "hexe: launch: no supported terminal found (kitty, ghostty, wezterm, konsole); running here instead";

/// Detection order on `PATH`.
pub const DETECT_ORDER: [Terminal; 4] = [
    Terminal::Kitty,
    Terminal::Ghostty,
    Terminal::Wezterm,
    Terminal::Konsole,
];

/// True when this process was started by `hexe launch`.
pub fn launched() -> bool {
    launched_from(std::env::var_os(LAUNCHED_ENV).as_deref())
}

/// [`launched`] for a given value of [`LAUNCHED_ENV`].
pub fn launched_from(value: Option<&OsStr>) -> bool {
    value.is_some_and(|v| v == "1")
}

/// A terminal `hexe launch` can open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Terminal {
    /// kitty.
    Kitty,
    /// WezTerm.
    Wezterm,
    /// Ghostty (Linux only for now).
    Ghostty,
    /// Konsole (not on macOS).
    Konsole,
}

impl Terminal {
    /// The id used by `--term` and `[launch] terminal`.
    pub fn id(self) -> &'static str {
        match self {
            Self::Kitty => "kitty",
            Self::Wezterm => "wezterm",
            Self::Ghostty => "ghostty",
            Self::Konsole => "konsole",
        }
    }

    /// Parses an id.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "kitty" => Some(Self::Kitty),
            "wezterm" => Some(Self::Wezterm),
            "ghostty" => Some(Self::Ghostty),
            "konsole" => Some(Self::Konsole),
            _ => None,
        }
    }

    /// The program looked up on `PATH`.
    pub fn binary(self) -> &'static str {
        self.id()
    }

    /// Whether `hexe launch` opens it on `os`.
    pub fn supported_on(self, os: Os) -> bool {
        !(matches!(self, Self::Ghostty | Self::Konsole) && os == Os::Mac)
    }
}

impl fmt::Display for Terminal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

/// `[launch] terminal`: auto or one terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TerminalSetting {
    /// Detect on `PATH`.
    #[default]
    Auto,
    /// This terminal.
    Fixed(Terminal),
}

impl TerminalSetting {
    /// Parses `auto` or a terminal id.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "auto" => Some(Self::Auto),
            other => Terminal::parse(other).map(Self::Fixed),
        }
    }

    /// The fixed terminal, if any.
    pub fn fixed(self) -> Option<Terminal> {
        match self {
            Self::Auto => None,
            Self::Fixed(t) => Some(t),
        }
    }
}

/// The operating system, as far as launching cares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    /// Linux.
    Linux,
    /// macOS.
    Mac,
    /// Anything else.
    Other,
}

impl Os {
    /// The OS this binary was built for.
    pub fn current() -> Self {
        if cfg!(target_os = "linux") {
            Self::Linux
        } else if cfg!(target_os = "macos") {
            Self::Mac
        } else {
            Self::Other
        }
    }
}

/// Why `hexe launch` cannot open a window.
#[derive(Debug)]
pub enum LaunchError {
    /// This terminal was asked for on macOS.
    NotOnMacOs(Terminal),
    /// The terminal asked for is not on `PATH` (`from` says who asked).
    NotInstalled(Terminal, &'static str),
    /// No cache or config directory (no home directory).
    NoDirectory,
    /// A path cannot be written into the terminal's config format.
    UnsafePath(PathBuf, &'static str),
    /// The config directory or a file in it is a symlink or not a
    /// directory/file.
    NotOurs(PathBuf),
    /// Writing the config failed.
    Write(PathBuf, std::io::Error),
    /// The path of the running hexe is unknown.
    NoExe(std::io::Error),
    /// The terminal could not be started.
    Spawn(Terminal, std::io::Error),
    /// The terminal started but exited at once with an error (QA-2359: it
    /// could not open a window): its exit status and the start of what it
    /// printed.
    Exited {
        /// The terminal.
        term: Terminal,
        /// Its exit code (`None`: killed by a signal).
        code: Option<i32>,
        /// The first lines it printed on stderr (bounded).
        said: String,
    },
}

impl fmt::Display for LaunchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use crate::cli::{safe_path, safe_text};
        match self {
            Self::NotOnMacOs(t) => {
                write!(
                    f,
                    "{t} is not supported on macOS yet; use --term kitty or wezterm"
                )
            }
            Self::NotInstalled(t, from) => {
                write!(f, "{t} ({from}) was not found on PATH")
            }
            Self::NoDirectory => f.write_str("no cache or config directory (no home directory?)"),
            Self::UnsafePath(p, why) => write!(
                f,
                "cannot write {} into the terminal config: {why}",
                safe_path(p)
            ),
            Self::NotOurs(p) => write!(
                f,
                "refusing to write through {}: a symlink or not a regular file/directory",
                safe_path(p)
            ),
            Self::Write(p, e) => write!(
                f,
                "cannot write {}: {}",
                safe_path(p),
                safe_text(&e.to_string())
            ),
            Self::NoExe(e) => write!(
                f,
                "cannot find the hexe binary: {}",
                safe_text(&e.to_string())
            ),
            Self::Spawn(t, e) => write!(f, "cannot start {t}: {}", safe_text(&e.to_string())),
            Self::Exited { term, code, said } => {
                let status = code.map_or_else(|| "a signal".to_owned(), |c| format!("status {c}"));
                write!(f, "{term} exited at once with {status}; no window opened")?;
                if !said.is_empty() {
                    write!(f, "\n  {term} said: {}", safe_text(said))?;
                }
                write!(
                    f,
                    "\n  HEXE runs in this terminal too: run `hexe` without `launch`"
                )
            }
        }
    }
}

impl std::error::Error for LaunchError {}

/// The terminal to open and where its program is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    /// Open this terminal (the program's full path).
    Use(Terminal, PathBuf),
    /// Nothing supported is installed: run here.
    NotFound,
}

/// Picks the terminal: `flag`, then `config`, then [`DETECT_ORDER`] on
/// `PATH` (`lookup` finds a program). An explicit choice that is not
/// installed (or Ghostty or Konsole on macOS) is an error, not a silent fallback.
pub fn choose(
    flag: Option<Terminal>,
    config: Option<Terminal>,
    os: Os,
    lookup: impl Fn(&str) -> Option<PathBuf>,
) -> Result<Choice, LaunchError> {
    let explicit = flag
        .map(|t| (t, "--term"))
        .or_else(|| config.map(|t| (t, "[launch] terminal")));
    if let Some((t, from)) = explicit {
        if !t.supported_on(os) {
            return Err(LaunchError::NotOnMacOs(t));
        }
        return match lookup(t.binary()) {
            Some(p) => Ok(Choice::Use(t, p)),
            None => Err(LaunchError::NotInstalled(t, from)),
        };
    }
    Ok(DETECT_ORDER
        .into_iter()
        .filter(|t| t.supported_on(os))
        .find_map(|t| lookup(t.binary()).map(|p| Choice::Use(t, p)))
        .unwrap_or(Choice::NotFound))
}

/// Finds `name` on `path` (a `PATH` value): the first absolute entry
/// holding an executable regular file of that name. Relative and empty
/// entries are skipped, so a `.` in `PATH` never picks a program from the
/// working directory. No shell is involved.
pub fn find_on_path(name: &str, path: Option<&OsStr>) -> Option<PathBuf> {
    let path = path?;
    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|p| is_executable(p))
}

#[cfg(unix)]
fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(p: &Path) -> bool {
    std::fs::metadata(p).is_ok_and(|m| m.is_file())
}

/// What the launched terminal runs and how.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// The hexe binary to run in the window.
    pub exe: PathBuf,
    /// Arguments for it (after `--`), passed as argv.
    pub args: Vec<OsString>,
    /// HEXE's terminal config file (written by [`files::write`]).
    pub config_file: PathBuf,
    /// Load the user's own terminal config too (not `--no-user-style`).
    pub user_style: bool,
    /// The OS (kitty's `--detach` is Linux-only).
    pub os: Os,
}

/// A command line, ready to spawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchCommand {
    /// The terminal program.
    pub program: PathBuf,
    /// Its arguments.
    pub args: Vec<OsString>,
    /// Environment added for it (and so for the hexe it runs).
    pub env: Vec<(OsString, OsString)>,
}

/// Builds the command that opens `term` (at `program`) running `plan`.
/// Nothing is looked up or spawned; only Konsole's command reads the
/// environment (the search paths it extends).
pub fn command(term: Terminal, program: PathBuf, plan: &Plan) -> LaunchCommand {
    let s = |a: &str| OsString::from(a);
    let config = plan.config_file.clone().into_os_string();
    let mut args: Vec<OsString> = match term {
        // kitty [options] program args…
        Terminal::Kitty => {
            let mut v = vec![
                s("--config"),
                config,
                s("--class"),
                s(WINDOW_CLASS),
                s("--title"),
                s(WINDOW_TITLE),
            ];
            if plan.os == Os::Linux {
                v.push(s("--detach"));
            }
            v
        }
        // Global options before the subcommand; `start` has no title
        // option (the bundled Lua sets it).
        Terminal::Wezterm => vec![
            s("--config-file"),
            config,
            s("start"),
            s("--always-new-process"),
            s("--class"),
            s(WINDOW_CLASS),
            s("--"),
        ],
        Terminal::Ghostty => {
            let mut file = s("--config-file=");
            file.push(&config);
            let mut v = vec![file];
            // Ghostty's own default files are the user style.
            if !plan.user_style {
                v.push(s("--config-default-files=false"));
            }
            v.extend([
                s(&format!("--class={GHOSTTY_APP_ID}")),
                s(&format!("--x11-instance-name={WINDOW_CLASS}")),
                s(&format!("--title={WINDOW_TITLE}")),
                // `-e` takes the rest of the line as the command.
                s("-e"),
            ]);
            v
        }
        Terminal::Konsole => return konsole::command(program, plan, |k| std::env::var_os(k)),
    };
    args.push(plan.exe.clone().into_os_string());
    args.extend(plan.args.iter().cloned());
    LaunchCommand {
        program,
        args,
        env: vec![(s(LAUNCHED_ENV), s("1"))],
    }
}

/// Starts `cmd` detached: its own process group, stdin/stdout/stderr
/// `/dev/null`, never waited on (it outlives this process).
#[cfg_attr(not(test), allow(dead_code))] // `run` watches the start (`spawn_watched`)
pub fn spawn(term: Terminal, cmd: &LaunchCommand) -> Result<(), LaunchError> {
    use std::process::{Command, Stdio};
    let mut c = Command::new(&cmd.program);
    c.args(&cmd.args)
        .envs(cmd.env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Out of this shell's job control: Ctrl+C or closing the terminal
        // `hexe launch` was typed in does not reach the window.
        c.process_group(0);
    }
    // The child is not waited on: this process exits right after, and
    // the child is reparented.
    c.spawn().map(drop).map_err(|e| LaunchError::Spawn(term, e))
}

/// How long `hexe launch` watches the terminal for an immediate failure
/// before leaving it detached (QA-2359).
pub const EXIT_WATCH: std::time::Duration = std::time::Duration::from_millis(800);
/// Bytes of the terminal's stderr quoted in [`LaunchError::Exited`].
const SAID_MAX: usize = 400;

/// [`spawn`], then a short bounded watch (QA-2359): a terminal that exits
/// with an error within `watch` (no display, a bad option) is reported
/// with what it printed, read from `log` (its stderr goes there, never a
/// pipe that would break once this process exits). A terminal still
/// running, or one that exited 0 (`kitty --detach` forks and exits at
/// once), is left detached.
pub fn spawn_watched(
    term: Terminal,
    cmd: &LaunchCommand,
    log: &Path,
    watch: std::time::Duration,
) -> Result<(), LaunchError> {
    use std::process::{Command, Stdio};
    let file = std::fs::File::create(log).map_err(|e| LaunchError::Write(log.to_path_buf(), e))?;
    let mut c = Command::new(&cmd.program);
    c.args(&cmd.args)
        .envs(cmd.env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(file));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        c.process_group(0);
    }
    let mut child = c.spawn().map_err(|e| LaunchError::Spawn(term, e))?;
    let until = std::time::Instant::now() + watch;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => {
                let bytes = std::fs::read(log).unwrap_or_default();
                let text = String::from_utf8_lossy(&bytes[..bytes.len().min(SAID_MAX)])
                    .lines()
                    .filter(|l| !l.trim().is_empty())
                    .take(3)
                    .collect::<Vec<_>>()
                    .join(" · ");
                return Err(LaunchError::Exited {
                    term,
                    code: status.code(),
                    said: text,
                });
            }
            Ok(None) if std::time::Instant::now() < until => {
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            // Still running (or it cannot be watched): leave it detached.
            _ => return Ok(()),
        }
    }
}

/// What `hexe launch` did.
#[derive(Debug)]
pub enum Outcome {
    /// The window is open; exit 0.
    Spawned,
    /// Nothing supported is installed: run HEXE here.
    RunHere,
}

/// The whole of `hexe launch` (after the command line and config are read):
/// choose, write the config, spawn.
pub fn run(
    flag: Option<Terminal>,
    config: Option<Terminal>,
    user_style: bool,
    args: &[OsString],
    hexe_config_dir: Option<&Path>,
) -> Result<Outcome, LaunchError> {
    let path = std::env::var_os("PATH");
    let os = Os::current();
    let choice = choose(flag, config, os, |name| find_on_path(name, path.as_deref()))?;
    let Choice::Use(term, program) = choice else {
        return Ok(Outcome::RunHere);
    };
    let dir = files::term_dir().ok_or(LaunchError::NoDirectory)?;
    let local_dir = hexe_config_dir.ok_or(LaunchError::NoDirectory)?;
    let style = files::StylePaths::from_env(local_dir, |k| std::env::var_os(k));
    let config_file = if term == Terminal::Konsole {
        konsole::write(&dir, &style.local(term), |k| std::env::var_os(k))?
    } else {
        files::write(&dir, term, &files::render(term, user_style, &style)?)?
    };
    let exe = std::env::current_exe().map_err(LaunchError::NoExe)?;
    let plan = Plan {
        exe,
        args: args.to_vec(),
        config_file,
        user_style,
        os,
    };
    let log = dir.join(format!("{}.launch.log", term.id()));
    spawn_watched(term, &command(term, program, &plan), &log, EXIT_WATCH)?;
    Ok(Outcome::Spawned)
}

#[cfg(test)]
mod tests;
