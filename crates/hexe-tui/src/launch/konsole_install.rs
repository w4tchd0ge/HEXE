//! `hexe konsole install` and `hexe konsole remove`: HEXE's profile, colour
//! scheme, key table and shortcut scheme in the user's Konsole data
//! directory (`~/.local/share/konsole`), on request only.
//!
//! Every written file starts with a line holding the SHA-256 of the rest,
//! so a file nobody changed since (whichever HEXE version wrote it) can be
//! told from one the user or Konsole edited. An edited file is replaced or
//! removed only after a yes, or with `--force`. A symlink is never
//! followed. `konsolerc` and the default profile are not touched.

use std::fs;
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use hexe_core::project::fsutil;
use hexe_core::project::trust::sha256_tag;

use super::konsole::{self, NAME};
use super::{find_on_path, LaunchError};
use crate::cli::{safe_path, safe_text, KonsoleCommand, KonsoleOptions};

/// What the first line of an installed file says, before the checksum.
const MARK: &str = "Written by `hexe konsole install` ";

/// The largest file compared; a bigger one counts as changed.
const MAX: u64 = 1024 * 1024;

/// One file of the set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// Its path under the Konsole data directory.
    pub path: PathBuf,
    /// What it is for, in one phrase.
    pub what: &'static str,
    /// Its content, marked line included.
    pub text: String,
}

/// What is at an [`Item`]'s path now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Nothing.
    Missing,
    /// Exactly what this HEXE writes.
    Same,
    /// Written by HEXE and unchanged since, with other content.
    Older,
    /// Changed, or not written by HEXE.
    Changed,
    /// A symlink, a directory or a device: left alone.
    NotAFile,
}

/// `body` with the marked first line, as an XML or a `#` comment.
fn marked(body: &str, xml: bool) -> String {
    let sum = sha256_tag(body.as_bytes());
    if xml {
        format!("<!-- {MARK}{sum} -->\n{body}")
    } else {
        format!("# {MARK}{sum}\n{body}")
    }
}

/// True if `text` is a marked file whose checksum still fits.
fn unchanged(text: &str) -> bool {
    let Some((first, body)) = text.split_once('\n') else {
        return false;
    };
    first
        .split_once(MARK)
        .is_some_and(|(_, sum)| sum.trim_end_matches(" -->") == sha256_tag(body.as_bytes()))
}

/// The set, with `command` as the profile's command line.
pub fn items(command: &str) -> Vec<Item> {
    let item = |path: String, what, body: String, xml| Item {
        path: PathBuf::from(path),
        what,
        text: marked(&body, xml),
    };
    vec![
        item(
            format!("{NAME}.colorscheme"),
            "HEXE's default colours",
            konsole::color_scheme(),
            false,
        ),
        item(
            format!("{NAME}.keytab"),
            "the key table",
            konsole::keytab(),
            false,
        ),
        item(
            format!("shortcuts/{NAME}"),
            "a shortcut scheme, unused until you select it",
            konsole::shortcuts(),
            true,
        ),
        // Last: the profile needs the others.
        item(
            format!("{NAME}.profile"),
            "the profile, which starts HEXE",
            konsole::profile(Some(command), &[]),
            false,
        ),
    ]
}

/// What is at `dir`/`item.path`.
pub fn state(dir: &Path, item: &Item) -> io::Result<State> {
    let path = dir.join(&item.path);
    match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(State::Missing),
        Err(e) => return Err(e),
        Ok(m) if !m.is_file() => return Ok(State::NotAFile),
        Ok(_) => {}
    }
    let bytes = match fsutil::read_bounded(&path, MAX) {
        Ok(b) => b,
        Err(fsutil::ReadError::TooLarge(_)) => return Ok(State::Changed),
        Err(e) => return Err(konsole::read_failed(e)),
    };
    Ok(match std::str::from_utf8(&bytes) {
        Ok(t) if t == item.text => State::Same,
        Ok(t) if unchanged(t) => State::Older,
        _ => State::Changed,
    })
}

/// A quoted path for the profile's `Command`, or why it cannot be written.
pub fn command_line(exe: &Path) -> Result<String, LaunchError> {
    let text = super::files::plain(exe)?;
    if text.contains(['"', '\'', '\\', '$', '%', '`']) {
        return Err(LaunchError::UnsafePath(
            exe.to_path_buf(),
            "Konsole would not read it back as one word",
        ));
    }
    Ok(if text.contains(char::is_whitespace) {
        format!("\"{text}\"")
    } else {
        text.to_owned()
    })
}

/// The path to start HEXE by: the `hexe` on `PATH` if it is this program
/// (it survives an upgrade), else this program.
fn exe() -> Result<PathBuf, LaunchError> {
    let me = std::env::current_exe().map_err(LaunchError::NoExe)?;
    let on_path = find_on_path("hexe", std::env::var_os("PATH").as_deref());
    Ok(on_path
        .filter(|p| p.canonicalize().ok() == me.canonicalize().ok())
        .unwrap_or(me))
}

/// How to treat changed files.
pub enum Ask<'a> {
    /// `--force`: replace or remove them.
    Force,
    /// Ask this question (yes: go on; no: keep the file).
    Prompt(&'a mut dyn FnMut(&str) -> io::Result<bool>),
    /// Nobody to ask: refuse before anything is written.
    Refuse,
}

/// What [`apply`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Done {
    /// Files written or removed.
    pub changed: usize,
    /// Changed files the user kept.
    pub kept: usize,
}

/// Installs or removes `items` in `dir`, saying each step on `out`.
/// `Err` holds the reason; when a file must not be touched, nothing is
/// written at all.
pub fn apply(
    command: KonsoleCommand,
    dir: &Path,
    items: &[Item],
    mut ask: Ask<'_>,
    out: &mut dyn Write,
) -> Result<Done, String> {
    let say = |e: io::Error| safe_text(&e.to_string());
    for d in [dir.to_path_buf(), dir.join("shortcuts")] {
        match fs::symlink_metadata(&d) {
            Ok(m) if !m.is_dir() => {
                return Err(format!(
                "{} is a symlink or not a directory; nothing was changed (--dir names another one)",
                safe_path(&d)
            ))
            }
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                return Err(format!("{}: {}", safe_path(&d), say(e)))
            }
            _ => {}
        }
    }
    let mut states = Vec::new();
    for item in items {
        let path = dir.join(&item.path);
        let s = state(dir, item).map_err(|e| format!("{}: {}", safe_path(&path), say(e)))?;
        match s {
            State::NotAFile => {
                return Err(format!(
                    "{} is a symlink or not a regular file; nothing was changed",
                    safe_path(&path)
                ))
            }
            State::Changed if matches!(ask, Ask::Refuse) => {
                return Err(format!(
                    "{} was changed or is not HEXE's; nothing was changed (--force goes ahead)",
                    safe_path(&path)
                ))
            }
            _ => states.push((item, path, s)),
        }
    }
    let mut count = Done::default();
    let install = command == KonsoleCommand::Install;
    for (item, path, state) in states {
        let shown = safe_path(&path);
        if state == State::Changed {
            if let Ask::Prompt(prompt) = &mut ask {
                let verb = if install { "Replace" } else { "Remove" };
                let q = format!("{shown} was changed or is not HEXE's. {verb} it? [y/N] ");
                if !prompt(&q).map_err(say)? {
                    writeln!(out, "kept     {shown}").map_err(say)?;
                    count.kept += 1;
                    continue;
                }
            }
        }
        let done = match (install, state) {
            (true, State::Same) => "same    ",
            (true, _) => {
                let parent = path.parent().unwrap_or(dir);
                fsutil::create_private_dir_all(parent)
                    .and_then(|()| fsutil::write_atomic(&path, item.text.as_bytes()))
                    .map_err(|e| format!("cannot write {shown}: {}", say(e)))?;
                "wrote   "
            }
            (false, State::Missing) => continue,
            (false, _) => {
                fs::remove_file(&path).map_err(|e| format!("cannot remove {shown}: {}", say(e)))?;
                "removed "
            }
        };
        if state != State::Same || !install {
            count.changed += 1;
        }
        if install {
            writeln!(out, "{done} {shown}  ({})", item.what).map_err(say)?;
        } else {
            writeln!(out, "{done} {shown}").map_err(say)?;
        }
    }
    if !install {
        // Only when nothing else is in them.
        let _ = fs::remove_dir(dir.join("shortcuts"));
        let _ = fs::remove_dir(dir);
    }
    Ok(count)
}

/// Asks on the terminal; anything but `y`/`yes` is a no.
fn prompt(question: &str) -> io::Result<bool> {
    let mut out = io::stdout();
    out.write_all(question.as_bytes())?;
    out.flush()?;
    let mut line = String::new();
    io::stdin().lock().read_line(&mut line)?;
    Ok(matches!(
        line.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

/// The whole of `hexe konsole install|remove`.
pub fn run(opts: &KonsoleOptions) -> ExitCode {
    let fail = |e: String| {
        eprintln!("hexe konsole: {e}");
        ExitCode::FAILURE
    };
    let dir = match &opts.dir {
        Some(d) => d.clone(),
        None if cfg!(target_os = "macos") => {
            return fail("Konsole's directory is not known on macOS; name it with --dir".into())
        }
        None => match directories::BaseDirs::new() {
            Some(b) => b.data_dir().join("konsole"),
            None => return fail(LaunchError::NoDirectory.to_string()),
        },
    };
    let command = match exe().and_then(|p| command_line(&p)) {
        Ok(c) => c,
        Err(e) => return fail(e.to_string()),
    };
    let mut asker = prompt;
    let ask = if opts.force {
        Ask::Force
    } else if io::stdin().is_terminal() && io::stdout().is_terminal() {
        Ask::Prompt(&mut asker)
    } else {
        Ask::Refuse
    };
    let mut out = io::stdout().lock();
    let done = match apply(opts.command, &dir, &items(&command), ask, &mut out) {
        Ok(d) => d,
        Err(e) => return fail(e),
    };
    let last = match opts.command {
        KonsoleCommand::Install => format!(
            "\nStart it: konsole --profile {NAME}\n\
             Konsole's own shortcuts still take some keys there; hexe launch --term konsole\n\
             opens a window where they do not. Undo: hexe konsole remove"
        ),
        KonsoleCommand::Remove if done == Done::default() => {
            format!("nothing of HEXE's in {}", safe_path(&dir))
        }
        KonsoleCommand::Remove => format!("{} removed, {} kept", done.changed, done.kept),
    };
    match writeln!(out, "{last}") {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

#[cfg(test)]
mod tests;
