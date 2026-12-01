//! External-editor round trip (checklist C4, build prompt §8).
//!
//! `Ctrl+E` (`editor.external`) in a focused, editable message editor:
//!
//! 1. **Plan** ([`commands`]): resolve `[editors]` for the editor's context
//!    via [`EditorsConfig::fallback_chain`] (context → `$EDITOR` →
//!    built-in). If that is the built-in editor, nothing launches; the app
//!    says so.
//! 2. **Temp file** ([`TempMessage`]): the editor's raw bytes go,
//!    unchanged (CRLF included), into `<stem>.http` inside a fresh private
//!    directory (`0700`, file `0600` on unix). Both are removed when the
//!    [`TempMessage`] drops, on every path, errors and panics included.
//! 3. **Hand over the terminal** ([`run`], on a blocking thread while the
//!    event loop is paused and its input reader dropped): suspend every
//!    terminal mode ([`Tty::suspend`]), spawn each command of the plan as an
//!    argv from [`command_argv`] (never through a shell) with inherited
//!    stdio until one starts, wait for it, then resume ([`Tty::resume`]).
//!    The engine keeps running meanwhile; its notices queue in the bounded
//!    UI channel (an overflow ends in a `Resync`).
//! 4. **Re-ingest** ([`Outcome`]): on exit 0 the file is read back exactly
//!    as saved. The app applies a change as one undoable edit
//!    ([`Action::ExternalEdited`](crate::action::Action::ExternalEdited)),
//!    which the host routes to the focused editor like any other edit.
//!    A non-zero exit, a signal, a deleted or oversized file discard the
//!    edit; the buffer is kept.
//!
//! Line endings are kept as the editor wrote them. Two exceptions, both
//! reported: a final newline the editor appended to a message that had none
//! (vim, nano and most editors add one on save; it would change the body
//! and break `Content-Length`) is dropped, and a head whose CRLFs came back
//! as LF is applied as saved but flagged in the toast (the status row also
//! shows `LF`/`mixed` in `warn`).

use std::ffi::OsString;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};

use crate::config::editors::{command_argv, EditorChoice, EditorContext, EditorsConfig};
use crate::toast::ToastLevel;
use crate::tools::tab::TabId;

/// Largest edited file read back; anything bigger is discarded (an editor
/// run amok must not exhaust memory).
pub const MAX_REINGEST: u64 = 32 * 1024 * 1024;

/// Bytes an external editor saved. `Debug` prints only the length, so
/// actions stay cheap to log.
#[derive(Clone, PartialEq, Eq)]
pub struct EditedBytes(pub Vec<u8>);

impl fmt::Debug for EditedBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "EditedBytes({} bytes)", self.0.len())
    }
}

/// One external command to try, from the fallback chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorCommand {
    /// Command template containing `{file}` (see [`command_argv`]).
    pub template: String,
}

impl EditorCommand {
    /// Short name for messages: the program word of the template.
    pub fn name(&self) -> String {
        let word = shlex::split(&self.template)
            .and_then(|w| w.into_iter().next())
            .or_else(|| self.template.split_whitespace().next().map(str::to_owned))
            .unwrap_or_default();
        let base = Path::new(&word)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or(word);
        clean(&base, 24)
    }
}

/// External commands to try for `ctx`, in fallback order; empty when the
/// configuration resolves to the built-in editor.
pub fn commands(
    cfg: &EditorsConfig,
    ctx: EditorContext,
    env_editor: Option<&str>,
) -> Vec<EditorCommand> {
    cfg.fallback_chain(ctx, env_editor)
        .into_iter()
        .map_while(|c| match c {
            EditorChoice::External { template, .. } => Some(EditorCommand { template }),
            EditorChoice::Builtin => None,
        })
        .collect()
}

/// A launch the app asks the event loop to carry out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    /// Tab of the tool whose focused editor is being edited.
    pub tool: TabId,
    /// The editor's bytes when the launch was requested (written to the
    /// temp file; also how the app checks nothing changed meanwhile).
    pub original: Vec<u8>,
    /// Commands to try, in order (never empty).
    pub commands: Vec<EditorCommand>,
    /// Temp file name without the `.http` suffix (`recast-request`).
    pub stem: &'static str,
    /// The editor holds plain text (a Findings Markdown field, Transmuter
    /// input), not an HTTP message: no head or body checks, and no HTTP
    /// wording in the toast (QA-133).
    pub text: bool,
}

/// What a round trip ended in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The editor saved different bytes.
    Changed {
        /// The bytes to apply (exactly as saved, see the module docs for
        /// the final-newline exception).
        bytes: Vec<u8>,
        /// The editor that ran.
        editor: String,
        /// Caveats for the toast.
        notes: Vec<Note>,
        /// Commands that could not be started first.
        skipped: Vec<String>,
    },
    /// Exit 0 with nothing changed.
    Unchanged {
        /// The editor that ran.
        editor: String,
        /// Commands that could not be started first.
        skipped: Vec<String>,
    },
    /// The editor ran but its result is not used.
    Discarded {
        /// Toast text.
        message: String,
    },
    /// No command could be started.
    NotStarted {
        /// Every command tried, with why it failed.
        skipped: Vec<String>,
    },
    /// The round trip failed before or after the editor (temp file I/O).
    Failed {
        /// Toast text.
        message: String,
    },
}

/// A caveat about what was applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Note {
    /// The editor's final newline after a body without one was dropped.
    FinalNewlineDropped,
    /// The head's line endings came back as (or with some) bare LF.
    LfHead,
}

impl Note {
    /// Toast text.
    pub fn text(self) -> &'static str {
        match self {
            Note::FinalNewlineDropped => "final newline dropped",
            Note::LfHead => "head now has LF line endings",
        }
    }
}

impl Outcome {
    /// The status-bar toast for this outcome (the app replaces it with the
    /// host's own message if applying a change is refused).
    pub fn toast(&self) -> (String, ToastLevel) {
        let with_skipped = |text: String, skipped: &[String]| match skipped.first() {
            Some(first) => format!("{text} · {first}"),
            None => text,
        };
        match self {
            Outcome::Changed {
                editor,
                notes,
                skipped,
                ..
            } => {
                let mut text = format!("Applied edit from {editor}");
                for n in notes {
                    text.push_str(" · ");
                    text.push_str(n.text());
                }
                let level = if notes.contains(&Note::LfHead) {
                    ToastLevel::Warn
                } else {
                    ToastLevel::Success
                };
                (with_skipped(text, skipped), level)
            }
            Outcome::Unchanged { skipped, .. } => (
                with_skipped("No changes".to_owned(), skipped),
                ToastLevel::Info,
            ),
            Outcome::Discarded { message } => (message.clone(), ToastLevel::Warn),
            Outcome::NotStarted { skipped } => {
                let tried = skipped.join(" · ");
                (
                    format!("{tried} · kept the built-in editor"),
                    ToastLevel::Error,
                )
            }
            Outcome::Failed { message } => (message.clone(), ToastLevel::Error),
        }
    }
}

/// The terminal as the round trip needs it: give it to the child, take it
/// back. Implemented by [`crate::terminal::Handover`]; tests record calls.
pub trait Tty {
    /// Leaves raw mode, the alternate screen, mouse capture, bracketed
    /// paste, focus reporting and the kitty keyboard flags.
    fn suspend(&mut self) -> io::Result<()>;
    /// Re-enters every mode [`Tty::suspend`] left.
    fn resume(&mut self) -> io::Result<()>;
}

/// The message in a private temp directory; both are removed on drop.
#[derive(Debug)]
pub struct TempMessage {
    dir: tempfile::TempDir,
    path: PathBuf,
}

impl TempMessage {
    /// Writes `bytes` to `<stem>.http` in a new private directory under
    /// `base` (`0700` directory, `0600` file on unix).
    pub fn create_in(base: &Path, stem: &str, bytes: &[u8]) -> io::Result<Self> {
        let mut builder = tempfile::Builder::new();
        builder.prefix("hexe-edit-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        let dir = builder.tempdir_in(base)?;
        let path = dir.path().join(format!("{stem}.http"));
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(Self { dir, path })
    }

    /// The file handed to the editor.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The private directory holding it.
    #[cfg(test)]
    pub fn dir(&self) -> &Path {
        self.dir.path()
    }

    /// Removes the file and its directory now, logging a failure (a plain
    /// drop does the same silently).
    pub fn remove(self) {
        if let Err(e) = self.dir.close() {
            tracing::warn!(error = %e, "external editor temp dir not removed");
        }
    }

    /// Reads the file back (at most [`MAX_REINGEST`] bytes; `Ok(None)` if
    /// it is larger).
    fn read_back(&self) -> io::Result<Option<Vec<u8>>> {
        let file = File::open(&self.path)?;
        let mut out = Vec::new();
        file.take(MAX_REINGEST + 1).read_to_end(&mut out)?;
        if u64::try_from(out.len()).unwrap_or(u64::MAX) > MAX_REINGEST {
            return Ok(None);
        }
        Ok(Some(out))
    }
}

/// Runs the whole round trip for `launch` (temp file in the system temp
/// directory). Blocks until the editor exits: call it on a blocking thread.
///
/// Returns `Err` only if the terminal could not be resumed (the caller
/// cannot draw any more); everything else is an [`Outcome`].
pub fn run(launch: &Launch, tty: &mut dyn Tty) -> io::Result<Outcome> {
    run_in(&std::env::temp_dir(), launch, tty)
}

/// [`run`] with the temp directory created under `base`.
pub fn run_in(base: &Path, launch: &Launch, tty: &mut dyn Tty) -> io::Result<Outcome> {
    let tmp = match TempMessage::create_in(base, launch.stem, &launch.original) {
        Ok(t) => t,
        Err(e) => {
            return Ok(Outcome::Failed {
                message: format!("Cannot write the temp file: {e}"),
            })
        }
    };
    if let Err(e) = tty.suspend() {
        // Whatever was left is switched back on before reporting.
        tty.resume()?;
        return Ok(Outcome::Failed {
            message: format!("Cannot hand over the terminal: {e}"),
        });
    }
    let mut skipped = Vec::new();
    let ran = launch_first(&launch.commands, tmp.path(), &mut skipped);
    tty.resume()?;
    let Some((editor, waited)) = ran else {
        return Ok(Outcome::NotStarted { skipped });
    };
    let status = match waited {
        Ok(s) => s,
        Err(e) => {
            return Ok(Outcome::Failed {
                message: format!("Lost track of {editor}: {e}"),
            })
        }
    };
    if let Some(message) = failure(&editor, status) {
        return Ok(Outcome::Discarded { message });
    }
    let saved = match tmp.read_back() {
        Ok(Some(b)) => b,
        Ok(None) => {
            return Ok(Outcome::Discarded {
                message: format!("Edited file over {} MiB · discarded", MAX_REINGEST >> 20),
            })
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Ok(Outcome::Discarded {
                message: "Temp file was deleted · changes discarded".to_owned(),
            })
        }
        Err(e) => {
            return Ok(Outcome::Failed {
                message: format!("Cannot read the edited file: {e}"),
            })
        }
    };
    tmp.remove();
    if launch.text {
        return Ok(compare_text(&launch.original, saved, editor, skipped));
    }
    Ok(compare(&launch.original, saved, editor, skipped))
}

/// [`compare`] for plain text: a final newline the editor appended to text
/// that had none is dropped silently (it is the editor's doing, not an
/// edit), and nothing is said about heads or bodies.
fn compare_text(
    original: &[u8],
    mut saved: Vec<u8>,
    editor: String,
    skipped: Vec<String>,
) -> Outcome {
    if !original.ends_with(b"\n") {
        let added = if saved.ends_with(b"\r\n") && !original.ends_with(b"\r") {
            2
        } else if saved.ends_with(b"\n") {
            1
        } else {
            0
        };
        saved.truncate(saved.len().saturating_sub(added));
    }
    if saved == original {
        return Outcome::Unchanged { editor, skipped };
    }
    Outcome::Changed {
        bytes: saved,
        editor,
        notes: Vec::new(),
        skipped,
    }
}

/// Starts the first command that can be started and waits for it:
/// `(name, exit)`. Commands that cannot start are noted in `skipped`.
fn launch_first(
    commands: &[EditorCommand],
    file: &Path,
    skipped: &mut Vec<String>,
) -> Option<(String, io::Result<ExitStatus>)> {
    for cmd in commands {
        let name = cmd.name();
        let argv = match command_argv(&cmd.template, file) {
            Ok(a) => a,
            Err(e) => {
                tracing::warn!(template = %cmd.template, error = %e, "editor command unusable");
                skipped.push(format!("{name}: bad command"));
                continue;
            }
        };
        let Some((program, args)) = argv.split_first() else {
            skipped.push(format!("{name}: bad command"));
            continue;
        };
        match spawn(program, args) {
            Ok(mut child) => {
                tracing::info!(editor = %name, "external editor started");
                return Some((name, child.wait()));
            }
            Err(e) => {
                tracing::warn!(editor = %name, error = %e, "external editor did not start");
                let why = if e.kind() == io::ErrorKind::NotFound {
                    "not found".to_owned()
                } else {
                    clean(&e.to_string(), 40)
                };
                skipped.push(format!("{name}: {why}"));
            }
        }
    }
    None
}

/// The editor's command: `program args…` on the inherited terminal, with
/// no `HEXE_*` variable in its environment (QA-1746).
fn editor_command(program: &OsString, args: &[OsString]) -> Command {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    hexe_core::childenv::scrub_own(&mut cmd);
    cmd
}

/// Spawns `program args…` directly (no shell) on the inherited terminal.
///
/// A child forked by another thread in the window between some other code
/// writing an executable and this `exec` can carry a writable copy of that
/// file's descriptor until it execs, so `exec` here fails with `ETXTBSY`
/// (`ExecutableFileBusy`) even though nothing means to write it
/// (rust-lang/rust#114554). The condition clears in microseconds, so retry
/// briefly before surfacing it. Hexe never writes the user's editor, so in
/// practice this only guards the fake editors the tests write and exec
/// under heavy parallelism (QA-521); the bound is small enough to be
/// invisible on the real "editor missing" path.
fn spawn(program: &OsString, args: &[OsString]) -> io::Result<std::process::Child> {
    let build = || editor_command(program, args).spawn();
    for _ in 0..SPAWN_ETXTBSY_RETRIES {
        match build() {
            Err(e) if e.kind() == io::ErrorKind::ExecutableFileBusy => {
                std::thread::sleep(SPAWN_ETXTBSY_BACKOFF);
            }
            other => return other,
        }
    }
    build()
}

/// How many times [`spawn`] retries a transient `ETXTBSY` before giving up.
const SPAWN_ETXTBSY_RETRIES: u32 = 50;
/// Pause between [`spawn`] `ETXTBSY` retries (≤ ~0.5 s total).
const SPAWN_ETXTBSY_BACKOFF: std::time::Duration = std::time::Duration::from_millis(10);

/// The discard message for an unsuccessful exit, or `None` on success.
fn failure(editor: &str, status: ExitStatus) -> Option<String> {
    if status.success() {
        return None;
    }
    if let Some(code) = status.code() {
        return Some(format!("{editor} exited with {code} · changes discarded"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(sig) = status.signal() {
            return Some(format!(
                "{editor} killed by signal {sig} · changes discarded"
            ));
        }
    }
    Some(format!("{editor} failed · changes discarded"))
}

/// Compares what the editor saved with what it was given.
fn compare(original: &[u8], mut saved: Vec<u8>, editor: String, skipped: Vec<String>) -> Outcome {
    let mut notes = Vec::new();
    // Only a newline after a body that had none is the editor's doing; in
    // a message without a complete head it may be what ends that head.
    if !original.ends_with(b"\n") && has_body(original) {
        // A body that already ended in `\r` gets only the `\n`: dropping
        // both would eat a byte the user never touched.
        let added = if saved.ends_with(b"\r\n") && !original.ends_with(b"\r") {
            2
        } else if saved.ends_with(b"\n") {
            1
        } else {
            0
        };
        let kept = saved.len() - added;
        if added > 0 && saved.get(..kept).is_some_and(has_body) {
            saved.truncate(kept);
            if saved != original {
                notes.push(Note::FinalNewlineDropped);
            }
        }
    }
    if saved == original {
        return Outcome::Unchanged { editor, skipped };
    }
    if head_endings(&saved) == Endings::Lf && head_endings(original) != Endings::Lf {
        notes.push(Note::LfHead);
    }
    Outcome::Changed {
        bytes: saved,
        editor,
        notes,
        skipped,
    }
}

/// True if `bytes` has a complete head followed by at least one body byte.
fn has_body(bytes: &[u8]) -> bool {
    let crlf = bytes
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|i| i + 4);
    let lf = bytes.windows(2).position(|w| w == b"\n\n").map(|i| i + 2);
    let end = match (crlf, lf) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    };
    end.is_some_and(|e| e < bytes.len())
}

/// Line endings found in a message head.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Endings {
    /// No line break at all.
    None,
    /// Only CRLF.
    Crlf,
    /// Some bare LF.
    Lf,
}

/// Line endings of the head of `bytes` (up to and including the first
/// empty line).
fn head_endings(bytes: &[u8]) -> Endings {
    let mut seen = Endings::None;
    let mut line_start = 0;
    for (i, b) in bytes.iter().enumerate() {
        if *b != b'\n' {
            continue;
        }
        let crlf = i > 0 && bytes.get(i - 1) == Some(&b'\r');
        if !crlf {
            return Endings::Lf;
        }
        seen = Endings::Crlf;
        let content = i.saturating_sub(1).saturating_sub(line_start);
        if content == 0 {
            break;
        }
        line_start = i + 1;
    }
    seen
}

/// `s` with control and formatting characters replaced and cut to `max`
/// characters (names come from config and OS errors).
fn clean(s: &str, max: usize) -> String {
    let mut out: String = s
        .chars()
        .map(|c| if c.is_control() { '·' } else { c })
        .take(max)
        .collect();
    if s.chars().count() > max {
        out.push('…');
    }
    out
}

/// The smallest line-aligned span of `old` to replace so it becomes `new`:
/// `(start, old_end, new_end)`. Line-aligned so the edit never splits a
/// UTF-8 sequence or a CRLF, and overlays on untouched lines survive.
pub fn changed_lines(old: &[u8], new: &[u8]) -> (usize, usize, usize) {
    let prefix = old
        .iter()
        .zip(new.iter())
        .take_while(|(a, b)| a == b)
        .count();
    let start = old
        .get(..prefix)
        .and_then(|p| p.iter().rposition(|b| *b == b'\n'))
        .map_or(0, |i| i + 1);
    let max_suffix = old.len().min(new.len()) - start;
    let suffix = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(max_suffix)
        .take_while(|(a, b)| a == b)
        .count();
    // Extend the kept tail back to a line start (just after a `\n`), so the
    // replaced region ends at a line boundary in both buffers.
    let mut keep = suffix;
    while keep > 0 {
        let at = old.len() - keep;
        if at == 0 || old.get(at - 1) == Some(&b'\n') {
            break;
        }
        keep -= 1;
    }
    (start, old.len() - keep, new.len() - keep)
}

#[cfg(test)]
mod tests;
