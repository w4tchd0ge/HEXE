//! Save to file (playtest E7, `docs/ux/message-views.md` §2): the request
//! or response of the shown exchange, whole, its headers, its body as
//! received or its body decoded, written to a path the user types.
//!
//! The prompt is the one-line field above the status line
//! ([`PromptKind::SaveFile`]) holding the working directory and a default
//! name built from the URL ([`hexe_core::http::save::default_file_name`]:
//! no separators, no leading dots, bounded). Its field is a `Field(Path)`,
//! so `Tab` completes it (rule 12: the role's completion, the kit's
//! [`crate::ui::kit::form::PathComplete`]). `Enter` writes on the engine's blocking pool
//! ([`crate::engine::EngineHandle::save_part`]); a file that exists is not
//! replaced until a second `Enter` on the same path. Nothing here touches
//! the disk on the UI thread.

use std::path::{Path, PathBuf};

use hexe_core::http::save::{default_file_name, part_bytes, SavePart};
use hexe_core::http::HttpMessage;

use super::{AppState, Overlay};
use crate::action::SaveCmd;
use crate::engine::RequestId;
use crate::shell::quick_menu::{GoToPrompt, PromptKind};
use crate::toast::ToastLevel;
use crate::tools::proxy::filter::LineInput;

/// What a tool offers to save: the shown exchange's messages as stored
/// (never a pane's cut or decoded view) and its URL for the default name.
#[derive(Debug, Clone, Default)]
pub struct SaveSource {
    /// The request.
    pub request: Option<HttpMessage>,
    /// The response.
    pub response: Option<HttpMessage>,
    /// The request's URL or path (target-controlled: only a sanitised last
    /// segment of it is ever used).
    pub url: Option<String>,
    /// The request goes to an https target; its bytes do not say so.
    pub https: bool,
}

/// What a request file sent to an https target needs, in the prompt.
pub const HTTPS_NOTE: &str = "https · sqlmap needs --force-ssl";
/// The same after the saved toast.
const HTTPS_TOAST: &str = " · https: sqlmap --force-ssl";
/// The prompt's note when the saved length is not the body's (a request
/// whose length HEXE leaves as written).
pub const LENGTH_NOTE: &str = "Content-Length does not match the body";

/// True when `msg` names another length than its body has. HTTP/2 and
/// HTTP/3 frame the body themselves.
fn length_off(msg: &HttpMessage) -> bool {
    use hexe_core::http::HttpVersion;
    !matches!(msg.version(), Some(HttpVersion::Http2 | HttpVersion::Http3))
        && msg.content_length_mismatch().is_some()
}

/// The prompt's note under a path whose file exists.
pub const EXISTS: &str = "File exists · Enter overwrites · Esc cancels";
/// The note when the field changed while an earlier path was checked.
pub const EXISTS_EDITED: &str = "The earlier path exists · nothing written · Enter checks this one";
/// The toast when there is nothing to save.
pub const NO_MESSAGE: &str = "Nothing to save · open an exchange first";

/// The most a decoded body may be to be saved (a decompression bomb is
/// refused, never written cut).
pub const SAVE_DECODE_LIMIT: u64 = 64 * 1024 * 1024;

/// Why a save wrote nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveError {
    /// The path names an existing file and overwriting was not confirmed.
    Exists,
    /// Anything else, in words.
    Failed(String),
}

/// What a finished save reports.
pub type SaveResult = Result<(String, u64), SaveError>;

/// The save the open prompt is for.
#[derive(Debug, Clone)]
pub struct SaveJob {
    message: HttpMessage,
    part: SavePart,
    /// The default file name (used when the typed path is a directory).
    name: String,
    /// A whole request to an https target: the toast names what `sqlmap
    /// -r` needs then.
    https: bool,
    /// The write in flight.
    run: Option<RequestId>,
    /// The path field's Tab completion (the role's, rule 12).
    complete: crate::ui::kit::form::PathComplete,
    /// The path whose file exists and the next `Enter` replaces.
    confirm: Option<String>,
    /// The path the write in flight was sent for (what an "exists" answer
    /// is about, whatever the field says by then).
    checked: Option<String>,
}

#[cfg(test)]
impl SaveJob {
    /// The message it will write.
    pub(crate) fn message(&self) -> &HttpMessage {
        &self.message
    }
}

/// `Saved 1.2 KiB to …/dir/name.json`: the path cut from the left so the
/// file name stays, the whole toast within [`TOAST_CELLS`] (the status
/// line would cut a longer one from the right, name first; QA E7).
fn saved_toast(path: &str, bytes: u64) -> String {
    use unicode_width::UnicodeWidthChar as _;
    let size = if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
    };
    let head = format!("Saved {size} to ");
    let room = TOAST_CELLS.saturating_sub(usize::from(crate::ui::width(&head)));
    let shown = crate::ui::escape::escaped_text(path);
    if usize::from(crate::ui::width(&shown)) <= room {
        return format!("{head}{shown}");
    }
    // From the right, one cell kept for `…`.
    let mut used = 0;
    let mut tail: Vec<char> = Vec::new();
    for c in shown.chars().rev() {
        let w = c.width().unwrap_or(0);
        if used + w + 1 > room {
            break;
        }
        used += w;
        tail.push(c);
    }
    let tail: String = tail.into_iter().rev().collect();
    format!("{head}…{tail}")
}

/// The most cells the saved toast takes.
const TOAST_CELLS: usize = 48;

/// The note when the destination is a symbolic link (never followed).
pub const SYMLINK: &str = "the path is a symbolic link · it is not followed";

/// Writes `part` of `message` to `typed` (`~` expanded; a directory gets
/// `name` inside it). Blocking: the engine runs it on the blocking pool.
///
/// The bytes always go to a new temp file in the destination's folder,
/// created for the user only (mode 0600 on Unix: it may hold credentials),
/// which is then published under the final name: without `overwrite` by a
/// hard link that fails if the name exists (`O_EXCL` semantics, no window
/// between the check and the write); with `overwrite` by a rename over the
/// old file, so an existing file never keeps its old mode and nothing is
/// ever written through a link. A destination that is a symbolic link is
/// refused either way.
pub fn write(
    typed: &str,
    name: &str,
    message: &HttpMessage,
    part: SavePart,
    overwrite: bool,
) -> SaveResult {
    let typed = typed.trim();
    if typed.is_empty() {
        return Err(SaveError::Failed("type a path".to_owned()));
    }
    let mut path: PathBuf = crate::engine::scope_file::expand_home(typed);
    if path.is_dir() {
        path = path.join(name);
    }
    let limits = hexe_core::http::decode::DecodeLimits {
        max_output: SAVE_DECODE_LIMIT,
    };
    let bytes = part_bytes(message, part, &limits).map_err(|e| SaveError::Failed(e.to_string()))?;
    let Some(file_name) = path.file_name().map(|n| n.to_os_string()) else {
        return Err(SaveError::Failed("type a file name".to_owned()));
    };
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    match std::fs::symlink_metadata(&path) {
        Ok(m) if m.file_type().is_symlink() => return Err(SaveError::Failed(SYMLINK.to_owned())),
        Ok(m) if m.is_dir() => return Err(SaveError::Failed("that is a folder".to_owned())),
        Ok(_) if !overwrite => return Err(SaveError::Exists),
        _ => {}
    }
    let temp = write_temp(&parent, &file_name, &bytes)?;
    let published = if overwrite {
        // A symbolic link that appeared since the check is replaced, not
        // followed: rename swaps the name, never writes through it.
        std::fs::rename(&temp, &path).map_err(io_error)
    } else {
        publish_new(&temp, &path)
    };
    // The temp name goes either way (after a hard link it is the second
    // name of the saved file; after a rename it is gone already).
    let _ = std::fs::remove_file(&temp);
    published?;
    Ok((shown_path(&path), bytes.len() as u64))
}

/// Publishes `temp` as `path` only if nothing is there yet.
fn publish_new(temp: &Path, path: &Path) -> Result<(), SaveError> {
    match std::fs::hard_link(temp, path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(SaveError::Exists),
        // A file system without hard links (FAT, some network mounts):
        // the last check and a rename, the narrowest window there is.
        Err(_) => match std::fs::symlink_metadata(path) {
            Ok(m) if m.file_type().is_symlink() => Err(SaveError::Failed(SYMLINK.to_owned())),
            Ok(_) => Err(SaveError::Exists),
            Err(_) => std::fs::rename(temp, path).map_err(io_error),
        },
    }
}

/// A new temp file beside the destination holding `bytes`, mode 0600.
fn write_temp(dir: &Path, name: &std::ffi::OsStr, bytes: &[u8]) -> Result<PathBuf, SaveError> {
    use std::io::Write as _;
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    for _ in 0..16 {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let mut temp_name = std::ffi::OsString::from(".");
        temp_name.push(name);
        temp_name.push(format!(".hexe-{}-{n}.tmp", std::process::id()));
        let temp = dir.join(temp_name);
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let mut file = match options.open(&temp) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io_error(e)),
        };
        let written = file
            .write_all(bytes)
            .and_then(|()| file.flush())
            .and_then(|()| file.sync_all());
        if let Err(e) = written {
            let _ = std::fs::remove_file(&temp);
            return Err(SaveError::Failed(e.to_string()));
        }
        return Ok(temp);
    }
    Err(SaveError::Failed(
        "no free temp name in the folder".to_owned(),
    ))
}

/// An I/O error in words.
fn io_error(e: std::io::Error) -> SaveError {
    match e.kind() {
        std::io::ErrorKind::AlreadyExists => SaveError::Exists,
        std::io::ErrorKind::NotFound => SaveError::Failed("no such folder".to_owned()),
        std::io::ErrorKind::PermissionDenied => SaveError::Failed("not permitted".to_owned()),
        _ => SaveError::Failed(e.to_string()),
    }
}

/// `path` as text for the toast.
fn shown_path(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

impl AppState {
    /// `save.*`: opens the path prompt for a part of the shown exchange,
    /// or says why there is nothing to save. Writes nothing.
    pub(crate) fn save_open(&mut self, cmd: SaveCmd) {
        // What the screen says is what is saved.
        if !self.settle_field() {
            return;
        }
        let source = self
            .active_tool()
            .and_then(|t| crate::tools::sources_of(t).save_source());
        let Some(source) = source else {
            self.toast(NO_MESSAGE, ToastLevel::Info);
            return;
        };
        let https = source.https && !cmd.response && cmd.part == SavePart::Whole;
        let message = if cmd.response {
            source.response
        } else {
            source.request
        };
        let Some(message) = message.filter(|m| !m.is_empty()) else {
            let why = if cmd.response {
                "No response to save"
            } else {
                "No request to save"
            };
            self.toast(why, ToastLevel::Info);
            return;
        };
        if matches!(cmd.part, SavePart::Body | SavePart::BodyDecoded) && message.body().is_empty() {
            self.toast(
                "Nothing to save · the message has no body",
                ToastLevel::Info,
            );
            return;
        }
        let name = default_file_name(source.url.as_deref(), &message, cmd.response, cmd.part);
        // The working directory as the shell gave it (`$PWD`): reading it
        // is no disk access. Without it the bare name (the same folder).
        let dir = std::env::var("PWD").unwrap_or_default();
        let text = if dir.is_empty() {
            name.clone()
        } else {
            format!("{}/{name}", dir.trim_end_matches('/'))
        };
        let mut note = format!(
            "{} · {}",
            if cmd.response { "response" } else { "request" },
            cmd.part.label()
        );
        if https {
            note.push_str(&format!(" · {HTTPS_NOTE}"));
        }
        if !cmd.response && cmd.part == SavePart::Whole && length_off(&message) {
            note.push_str(&format!(" · {LENGTH_NOTE}"));
        }
        note.push_str(" · Tab completes");
        self.save = Some(SaveJob {
            message,
            part: cmd.part,
            name,
            https,
            run: None,
            complete: Default::default(),
            confirm: None,
            checked: None,
        });
        self.overlay = Some(Overlay::GoToId(GoToPrompt {
            input: LineInput::with_text(&text),
            error: Some(note),
            kind: PromptKind::SaveFile,
            busy: false,
            quiet: true,
        }));
        self.dirty = true;
    }

    /// The field changed: a pending overwrite question no longer applies,
    /// and an "exists" answer still on its way confirms nothing.
    pub(crate) fn save_edited(&mut self) {
        if let Some(job) = self.save.as_mut() {
            job.confirm = None;
            job.checked = None;
        }
    }

    /// `Enter` in the save prompt: writes off the UI thread; the prompt
    /// stays until the answer lands.
    pub(crate) fn submit_save(&mut self) {
        let Some(Overlay::GoToId(p)) = &mut self.overlay else {
            return;
        };
        let typed = p.input.text().trim().to_owned();
        let Some(job) = self.save.as_mut() else {
            self.overlay = None;
            return;
        };
        if job.run.is_some() {
            return;
        }
        if typed.is_empty() {
            p.error = Some("type a path".to_owned());
            p.quiet = false;
            return;
        }
        let Some(engine) = self.engine.as_ref() else {
            p.error = Some("the engine is still starting".to_owned());
            p.quiet = false;
            return;
        };
        let overwrite = job.confirm.as_deref() == Some(typed.as_str());
        job.confirm = None;
        job.checked = Some(typed.clone());
        job.run = Some(engine.save_part(
            typed,
            job.name.clone(),
            job.message.clone(),
            job.part,
            overwrite,
        ));
        p.error = Some("saving…".to_owned());
        p.quiet = true;
    }

    /// `Tab` in the save prompt (rule 12: its field is a `Field(Path)`):
    /// completes the typed path off the UI thread through the kit.
    pub(crate) fn save_complete(&mut self) {
        let Some(Overlay::GoToId(p)) = &self.overlay else {
            return;
        };
        let typed = p.input.text().to_owned();
        let (engine, Some(job)) = (self.engine.as_ref(), self.save.as_mut()) else {
            return;
        };
        job.complete
            .ask(&typed, |t| engine.map(|e| e.assets().complete(t)));
    }

    /// The completion's answer: the field takes the completed text; several
    /// matches are listed in the note. A stale answer (the field changed
    /// since) is dropped by the kit.
    pub(crate) fn save_completed(
        &mut self,
        request: RequestId,
        typed: &str,
        completion: &hexe_core::assets::Completion,
    ) {
        let Some(job) = self.save.as_mut().filter(|j| j.complete.waits_for(request)) else {
            return;
        };
        let Some(Overlay::GoToId(p)) = self
            .overlay
            .as_mut()
            .filter(|o| matches!(o, Overlay::GoToId(p) if p.kind == PromptKind::SaveFile))
        else {
            // Closed meanwhile: only the wait ends.
            job.complete
                .answer(request, typed, completion, &mut LineInput::default());
            return;
        };
        let Some(changed) = job
            .complete
            .answer(request, typed, completion, &mut p.input)
        else {
            return;
        };
        if changed {
            job.confirm = None;
        }
        p.quiet = true;
        p.error = Some(match completion.matches.len() {
            0 => "no match".to_owned(),
            1 => "one match".to_owned(),
            n => {
                let mut names: Vec<String> = completion
                    .matches
                    .iter()
                    .take(6)
                    .map(|m| crate::ui::escape::escaped_text(m))
                    .collect();
                if n > names.len() || completion.more {
                    names.push("…".to_owned());
                }
                names.join("  ")
            }
        });
        self.dirty = true;
    }

    /// The write's answer: a toast with the path and the prompt closes; a
    /// file that exists asks once; anything else stays in the prompt with
    /// its reason. An answer to an abandoned save is dropped.
    pub(crate) fn on_file_saved(&mut self, request: RequestId, result: &SaveResult) {
        let Some(job) = self.save.as_mut().filter(|j| j.run == Some(request)) else {
            return;
        };
        job.run = None;
        let open =
            matches!(&self.overlay, Some(Overlay::GoToId(p)) if p.kind == PromptKind::SaveFile);
        match result {
            Ok((path, bytes)) => {
                let mut text = saved_toast(path, *bytes);
                if job.https {
                    text.push_str(HTTPS_TOAST);
                }
                self.save = None;
                if open {
                    self.overlay = None;
                }
                self.toast(text, ToastLevel::Info);
            }
            Err(e) => {
                let Some(Overlay::GoToId(p)) = self.overlay.as_mut().filter(|_| open) else {
                    self.save = None;
                    return;
                };
                p.quiet = false;
                match e {
                    // The question is about the path that was checked, and
                    // only while the field still holds it unedited.
                    SaveError::Exists => match job.checked.take() {
                        Some(checked) if p.input.text().trim() == checked => {
                            job.confirm = Some(checked);
                            p.error = Some(EXISTS.to_owned());
                        }
                        _ => {
                            job.confirm = None;
                            p.error = Some(EXISTS_EDITED.to_owned());
                        }
                    },
                    SaveError::Failed(why) => {
                        p.error = Some(format!("Not saved · {why}"));
                    }
                }
            }
        }
        self.dirty = true;
    }

    /// The save prompt was closed: an answer still on its way is dropped
    /// (a write already started finishes; nothing is half-shown).
    pub(crate) fn save_abandon(&mut self) {
        self.save = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn response() -> HttpMessage {
        HttpMessage::response(
            b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\"ok\":true}".to_vec(),
        )
    }

    #[test]
    fn a_save_writes_the_part_and_never_replaces_a_file_unasked() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.json");
        let typed = path.to_string_lossy().into_owned();
        let msg = response();
        let saved = write(&typed, "x.json", &msg, SavePart::Body, false).unwrap();
        assert_eq!(saved, (typed.clone(), 11));
        assert_eq!(std::fs::read(&path).unwrap(), b"{\"ok\":true}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        // Again: refused, the file is what it was.
        assert_eq!(
            write(&typed, "x.json", &msg, SavePart::Headers, false),
            Err(SaveError::Exists)
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"{\"ok\":true}");
        // Confirmed: replaced, not appended to.
        let saved = write(&typed, "x.json", &msg, SavePart::Headers, true).unwrap();
        assert_eq!(saved.1, 51);
        assert!(std::fs::read(&path).unwrap().ends_with(b"\r\n\r\n"));
    }

    /// Playtest E7 (QA): a symbolic link at the destination is refused and
    /// what it points at is untouched, confirmed or not.
    #[cfg(unix)]
    #[test]
    fn a_symlink_at_the_destination_is_refused_and_its_target_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let victim = dir.path().join("victim");
        std::fs::write(&victim, b"precious").unwrap();
        let link = dir.path().join("out.json");
        std::os::unix::fs::symlink(&victim, &link).unwrap();
        let typed = link.to_string_lossy().into_owned();
        let msg = response();
        for overwrite in [false, true] {
            assert_eq!(
                write(&typed, "x", &msg, SavePart::Body, overwrite),
                Err(SaveError::Failed(SYMLINK.to_owned()))
            );
        }
        assert_eq!(std::fs::read(&victim).unwrap(), b"precious");
        assert!(std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        // A dangling link is refused too (no file is created where it points).
        let ghost = dir.path().join("ghost");
        let dangling = dir.path().join("dangling.json");
        std::os::unix::fs::symlink(&ghost, &dangling).unwrap();
        let typed = dangling.to_string_lossy().into_owned();
        assert!(write(&typed, "x", &msg, SavePart::Body, false).is_err());
        assert!(!ghost.exists());
        // No temp file is left behind.
        let left: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(left.is_empty());
    }

    /// Playtest E7 (QA): an overwritten file ends 0600 even if it was 0644
    /// (it is replaced, not truncated in place).
    #[cfg(unix)]
    #[test]
    fn an_overwritten_0644_file_ends_0600() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shared.txt");
        std::fs::write(&path, b"old old old old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let typed = path.to_string_lossy().into_owned();
        let msg = response();
        write(&typed, "x", &msg, SavePart::Body, true).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"{\"ok\":true}");
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["shared.txt"]);
    }

    fn state_with_answer_pending(checked: &str) -> AppState {
        let mut state = AppState::new(crate::keymap::Keymap::defaults().unwrap());
        state.save = Some(SaveJob {
            message: response(),
            part: SavePart::Body,
            name: "x".to_owned(),
            https: false,
            run: Some(7),
            complete: Default::default(),
            confirm: None,
            checked: Some(checked.to_owned()),
        });
        state.overlay = Some(Overlay::GoToId(GoToPrompt {
            input: LineInput::with_text(checked),
            error: Some("saving…".to_owned()),
            kind: PromptKind::SaveFile,
            busy: false,
            quiet: true,
        }));
        state
    }

    fn set_field(state: &mut AppState, text: &str) {
        if let Some(Overlay::GoToId(p)) = &mut state.overlay {
            p.input = LineInput::with_text(text);
        }
        state.save_edited();
    }

    /// Playtest E7 (QA): Enter on A, the field changed to B before the
    /// "exists" answer: B is not confirmed (nor is A).
    #[test]
    fn an_exists_answer_confirms_only_the_path_that_was_checked() {
        let mut state = state_with_answer_pending("/tmp/a.json");
        set_field(&mut state, "/tmp/b.json");
        state.on_file_saved(7, &Err(SaveError::Exists));
        let job = state.save.as_ref().unwrap();
        assert_eq!(job.confirm, None);
        let Some(Overlay::GoToId(p)) = &state.overlay else {
            panic!("prompt closed");
        };
        assert_eq!(p.error.as_deref(), Some(EXISTS_EDITED));
        // Edited back to A: still not confirmed (editing withdrew it).
        let mut state = state_with_answer_pending("/tmp/a.json");
        set_field(&mut state, "/tmp/b.json");
        set_field(&mut state, "/tmp/a.json");
        state.on_file_saved(7, &Err(SaveError::Exists));
        assert_eq!(state.save.as_ref().unwrap().confirm, None);
        // Untouched: A is the one the next Enter replaces.
        let mut state = state_with_answer_pending("/tmp/a.json");
        state.on_file_saved(7, &Err(SaveError::Exists));
        assert_eq!(
            state.save.as_ref().unwrap().confirm.as_deref(),
            Some("/tmp/a.json")
        );
    }

    #[test]
    fn a_folder_takes_the_default_name_and_errors_are_words() {
        let dir = tempfile::tempdir().unwrap();
        let typed = dir.path().to_string_lossy().into_owned();
        let msg = response();
        let (path, n) = write(&typed, "orders.json", &msg, SavePart::Whole, false).unwrap();
        assert!(path.ends_with("/orders.json"), "{path}");
        assert_eq!(n, msg.len() as u64);
        let missing = format!("{typed}/no/such/dir/x");
        assert_eq!(
            write(&missing, "x", &msg, SavePart::Whole, false),
            Err(SaveError::Failed("no such folder".to_owned()))
        );
        assert_eq!(
            write("  ", "x", &msg, SavePart::Whole, false),
            Err(SaveError::Failed("type a path".to_owned()))
        );
        // A body that is not there is refused before anything is created.
        let bare = HttpMessage::response(b"HTTP/1.1 204 No Content\r\n\r\n".to_vec());
        let p = format!("{typed}/empty");
        assert!(matches!(
            write(&p, "x", &bare, SavePart::Body, false),
            Err(SaveError::Failed(_))
        ));
        assert!(!Path::new(&p).exists());
    }

    #[test]
    fn the_toast_keeps_the_file_name_of_a_long_path() {
        let t = saved_toast("/home/u/x.json", 11);
        assert_eq!(t, "Saved 11 B to /home/u/x.json");
        let long = format!("/{}/report.json", "d".repeat(200));
        let t = saved_toast(&long, 2048);
        assert!(t.starts_with("Saved 2.0 KiB to …"), "{t}");
        assert!(t.ends_with("/report.json"), "{t}");
        assert!(crate::ui::width(&t) <= 48, "{t}");
        // A hostile name cannot put a control in the toast.
        assert!(!saved_toast("/tmp/a\u{1b}[2J", 1).contains('\u{1b}'));
    }
}
