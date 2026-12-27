//! What the tutorial remembers (`tour.md` §16): `<state dir>/tutorial.toml`,
//! machine-local, never `config.toml`. Read tolerantly (a hostile or broken
//! file never panics: it is set aside as `tutorial.toml.bad` and read as
//! empty), written atomically off the UI thread through one writer thread
//! that keeps only the newest text.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The file's name in the state directory.
pub const FILE: &str = "tutorial.toml";
/// Largest file read (anything bigger is not ours).
const MAX_BYTES: u64 = 64 * 1024;
/// Most entries kept in any list or table (a hostile file stays bounded).
const MAX_ENTRIES: usize = 256;
/// Longest id kept.
const MAX_ID: usize = 64;

/// One tip's memory (Q8 fills it).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TipMemory {
    /// Times shown.
    pub shown: u8,
    /// `Don't show again` was chosen.
    pub dismissed: bool,
}

/// The remembered progress.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Progress {
    /// Format version.
    pub version: u32,
    /// The first-start question was answered (Q8).
    pub answered: bool,
    /// The first-start question was put off with `Esc` (or the statement
    /// was acknowledged and the question not answered yet): it returns at
    /// the next start (Q8). An existing user never has this set, so is
    /// never asked.
    pub question_pending: bool,
    /// Chapters finished, by id.
    pub chapters_done: Vec<String>,
    /// The chapter left unfinished, by id.
    pub current: Option<String>,
    /// The leads found (1–3).
    pub leads: Vec<u8>,
    /// Lenses whose first-visit tour was seen (Q8).
    pub tours_seen: Vec<String>,
    /// Tip counts and dismissals (Q8).
    pub tips: BTreeMap<String, TipMemory>,
    /// Practice tasks done (Q8).
    pub practice_done: Vec<String>,
    /// The "New · Your setup" toast was shown (FIRSTRUN): a user who had
    /// HEXE before the card existed gets it once.
    pub setup_hint: bool,
}

/// How the file read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Loaded {
    /// No file yet.
    Missing,
    /// Read.
    Read(Progress),
    /// Not readable as ours: treated as empty, kept aside as `.bad`.
    Bad(String),
}

impl Progress {
    /// Parses `text`, bounded: over-long lists are cut, bad ids dropped,
    /// leads outside 1–3 dropped.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut p: Progress = toml::from_str(text).map_err(|e| {
            e.to_string()
                .lines()
                .next()
                .unwrap_or("not TOML")
                .to_owned()
        })?;
        let ok =
            |s: &String| !s.is_empty() && s.len() <= MAX_ID && !s.chars().any(char::is_control);
        p.chapters_done.retain(ok);
        p.chapters_done.truncate(MAX_ENTRIES);
        p.tours_seen.retain(ok);
        p.tours_seen.truncate(MAX_ENTRIES);
        p.practice_done.retain(ok);
        p.practice_done.truncate(MAX_ENTRIES);
        p.current = p.current.filter(ok);
        p.leads.retain(|l| (1..=3).contains(l));
        p.leads.sort_unstable();
        p.leads.dedup();
        p.tips.retain(|k, _| ok(k));
        while p.tips.len() > MAX_ENTRIES {
            p.tips.pop_last();
        }
        Ok(p)
    }

    /// The file's text.
    pub fn to_toml(&self) -> String {
        let mut p = self.clone();
        p.version = 1;
        toml::to_string(&p).unwrap_or_default()
    }

    /// Forgets everything (`tutorial.reset`): the question's answer,
    /// chapters, tours, tips and practice. The mode itself is the user's
    /// `[tutorial] mode` in `config.toml` and stays, so the question does
    /// not return.
    pub fn reset(&mut self) {
        *self = Progress::default();
    }

    /// True if tip `id` may show once more: not dismissed and shown fewer
    /// than `max` times.
    pub fn tip_may_show(&self, id: &str, max: u8) -> bool {
        self.tips
            .get(id)
            .is_none_or(|m| !m.dismissed && m.shown < max)
    }

    /// Counts a showing of tip `id`.
    pub fn tip_shown(&mut self, id: &str) {
        if self.tips.len() >= MAX_ENTRIES && !self.tips.contains_key(id) {
            return;
        }
        let m = self.tips.entry(id.to_owned()).or_default();
        m.shown = m.shown.saturating_add(1);
    }

    /// `Don't show again` for tip `id` (or its box unticked in Settings).
    pub fn tip_dismiss(&mut self, id: &str) {
        if self.tips.len() >= MAX_ENTRIES && !self.tips.contains_key(id) {
            return;
        }
        self.tips.entry(id.to_owned()).or_default().dismissed = true;
    }

    /// Settings ticked tip `id`'s box again: it may show, three more times.
    pub fn tip_restore(&mut self, id: &str) {
        self.tips.remove(id);
    }

    /// True if tour `id` was seen (or skipped, or turned off).
    pub fn toured(&self, id: &str) -> bool {
        self.tours_seen.iter().any(|t| t == id)
    }

    /// Marks tour `id` seen.
    pub fn tour_seen(&mut self, id: &str) {
        if !self.toured(id) && self.tours_seen.len() < MAX_ENTRIES {
            self.tours_seen.push(id.to_owned());
        }
    }

    /// True if practice task `id` is done.
    pub fn practiced(&self, id: &str) -> bool {
        self.practice_done.iter().any(|t| t == id)
    }

    /// Marks practice task `id` done.
    pub fn practice(&mut self, id: &str) {
        if !self.practiced(id) && self.practice_done.len() < MAX_ENTRIES {
            self.practice_done.push(id.to_owned());
        }
    }
}

/// Reads `path` (never panics; a bad file is renamed to `.bad`).
pub fn load(path: &Path) -> Loaded {
    // A link is never followed (QA-1932): `symlink_metadata` sees the link
    // itself, which is not a file.
    let bytes = match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Loaded::Missing,
        Err(e) => return Loaded::Bad(e.to_string()),
        Ok(m) if !m.is_file() => return Loaded::Bad("not a file".into()),
        Ok(m) if m.len() > MAX_BYTES => return set_aside(path, "too large"),
        Ok(_) => match std::fs::read(path) {
            Ok(b) => b,
            Err(e) => return Loaded::Bad(e.to_string()),
        },
    };
    let Ok(text) = String::from_utf8(bytes) else {
        return set_aside(path, "not UTF-8");
    };
    match Progress::parse(&text) {
        Ok(p) => Loaded::Read(p),
        Err(e) => set_aside(path, &e),
    }
}

fn set_aside(path: &Path, why: &str) -> Loaded {
    let mut bad = path.as_os_str().to_owned();
    bad.push(".bad");
    let _ = std::fs::rename(path, PathBuf::from(bad));
    Loaded::Bad(why.to_owned())
}

/// Where the progress lives: `tutorial.toml` in `state_dir`, the directory
/// hexe keeps its machine-local state in. That is the platform state
/// directory unless `--data-dir` names another (QA-2563): a run that is
/// given its own data directory keeps its tutorial progress there too, so
/// a throwaway or scripted run never changes the user's own. `None` (no
/// directory at all) keeps the progress in memory.
pub fn path_in(state_dir: Option<&Path>) -> Option<PathBuf> {
    state_dir.map(|d| d.join(FILE))
}

/// The one writer thread: newest text wins, written atomically.
#[derive(Debug, Default)]
pub struct Writer {
    tx: Option<std::sync::mpsc::Sender<(PathBuf, String)>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Writer {
    /// Ends the writer: the queued text is still written, then the thread
    /// ends. The returned handle is joined by the shutdown (QA-1867: the
    /// last write was lost when the process ended first); `None` when the
    /// writer never ran.
    pub fn finish(&mut self) -> Option<std::thread::JoinHandle<()>> {
        // Dropping the sender ends the thread's `recv` loop once it has
        // written what was queued.
        self.tx = None;
        self.thread.take()
    }

    /// Queues `text` for `path`; the thread starts on first use.
    pub fn save(&mut self, path: &Path, text: String) {
        if self.tx.is_none() {
            let (tx, rx) = std::sync::mpsc::channel::<(PathBuf, String)>();
            let spawned = std::thread::Builder::new()
                .name("hexe-tutorial".into())
                .spawn(move || {
                    while let Ok(mut job) = rx.recv() {
                        // Coalesce: only the newest text matters.
                        while let Ok(newer) = rx.try_recv() {
                            job = newer;
                        }
                        let (path, text) = job;
                        if let Some(dir) = path.parent() {
                            let _ = std::fs::create_dir_all(dir);
                        }
                        if let Err(e) = hexe_core::project::fsutil::write_bounded(
                            &path,
                            text.as_bytes(),
                            MAX_BYTES,
                        ) {
                            tracing::warn!("tutorial progress not saved: {e}");
                        }
                    }
                });
            let Ok(thread) = spawned else {
                return;
            };
            self.tx = Some(tx);
            self.thread = Some(thread);
        }
        if let Some(tx) = &self.tx {
            let _ = tx.send((path.to_path_buf(), text));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// QA-2563: the file follows the directory it is given (the data
    /// directory, so `--data-dir`), and with none there is no file.
    #[test]
    fn the_file_lives_in_the_directory_it_is_given() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            path_in(Some(dir.path())),
            Some(dir.path().join("tutorial.toml"))
        );
        assert_eq!(path_in(None), None);
    }

    /// ST0 review: a state file written before ST0 carries the removed
    /// `shell_default_noted` key (the U7 note); it still reads, with the
    /// rest of the progress kept, and is not set aside as `.bad`.
    #[test]
    fn a_state_file_with_the_removed_shell_note_key_still_reads() {
        let text = "version = 1\nanswered = true\nshell_default_noted = true\n\
                    chapters_done = [\"traffic\"]\n";
        let p = Progress::parse(text).unwrap();
        assert!(p.answered);
        assert_eq!(p.chapters_done, vec!["traffic".to_owned()]);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tutorial.toml");
        std::fs::write(&path, text).unwrap();
        assert!(
            matches!(load(&path), Loaded::Read(r) if r.answered),
            "read, not .bad"
        );
        assert!(!p.to_toml().contains("shell_default_noted"));
    }

    #[test]
    fn round_trip() {
        let p = Progress {
            answered: true,
            chapters_done: vec!["look-around".into(), "traffic".into()],
            current: Some("getting-around".into()),
            leads: vec![1],
            ..Progress::default()
        };
        let text = p.to_toml();
        let back = Progress::parse(&text).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(back.chapters_done, p.chapters_done);
        assert_eq!(back.current, p.current);
        assert_eq!(back.leads, vec![1]);
        assert_eq!(back.version, 1);
    }

    #[test]
    fn a_hostile_file_never_panics_and_is_set_aside() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let path = dir.path().join(FILE);
        assert_eq!(load(&path), Loaded::Missing);
        for bad in [
            &b"\xff\xfe not utf8"[..],
            b"leads = \"x\"",
            b"[[[",
            b"chapters_done = [1, 2]",
        ] {
            std::fs::write(&path, bad).unwrap_or_else(|e| panic!("{e}"));
            assert!(matches!(load(&path), Loaded::Bad(_)), "{bad:?}");
            assert!(dir.path().join("tutorial.toml.bad").exists());
            assert!(!path.exists());
        }
        let huge = format!("current = \"{}\"\n", "x".repeat(70 * 1024));
        std::fs::write(&path, huge).unwrap_or_else(|e| panic!("{e}"));
        assert!(matches!(load(&path), Loaded::Bad(_)));
        // Out-of-range values are dropped, not trusted.
        let text = "leads = [0, 2, 9, 2]\ncurrent = \"\\u0007\"\nchapters_done = [\"ok\", \"\"]\n";
        let p = Progress::parse(text).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(p.leads, vec![2]);
        assert_eq!(p.current, None);
        assert_eq!(p.chapters_done, vec!["ok"]);
    }

    #[test]
    fn finishing_the_writer_writes_the_last_text_before_the_join_returns() {
        // QA-1867: the last write could be lost on quit.
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let path = dir.path().join(FILE);
        let mut w = Writer::default();
        assert!(w.finish().is_none(), "never ran: nothing to join");
        for i in 0..50u8 {
            w.save(&path, format!("leads = [{}]\n", i % 3 + 1));
        }
        w.save(&path, "leads = [1, 2, 3]\n".into());
        let thread = w.finish().unwrap_or_else(|| panic!("a writer thread"));
        assert!(thread.join().is_ok());
        assert!(matches!(load(&path), Loaded::Read(p) if p.leads == vec![1, 2, 3]));
        // A save after the finish starts a new writer (never lost silently).
        w.save(&path, "leads = [2]\n".into());
        assert!(w.finish().is_some_and(|t| t.join().is_ok()));
        assert!(matches!(load(&path), Loaded::Read(p) if p.leads == vec![2]));
    }

    #[test]
    fn the_writer_writes_atomically_off_thread() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let path = dir.path().join("sub").join(FILE);
        let mut w = Writer::default();
        w.save(&path, "leads = [1]\n".into());
        w.save(&path, "leads = [1, 2]\n".into());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if let Loaded::Read(p) = load(&path) {
                if p.leads == vec![1, 2] {
                    break;
                }
            }
            assert!(std::time::Instant::now() < deadline, "never written");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}
