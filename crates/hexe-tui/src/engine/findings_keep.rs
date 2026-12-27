//! What the Findings tab still held when HEXE closes: a note whose save
//! failed or met another text, and edits queued behind a save in flight.
//!
//! [`FindingsApi::keep`] hands them over on quit; [`super::Engine::shutdown`]
//! waits for them. Each is put onto the finding as it is stored now: a field
//! nobody else changed takes the user's value, two different texts are
//! joined, theirs first. What the store does not take (locked, deleted
//! finding, too long) goes to a file in the project's folder, and where not
//! even that works the text itself comes back, so the app can print it once
//! the terminal is restored ([`Unsaved`]).

use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hexe_core::findings::{
    FindingDraft, FindingId, FindingsError, FindingsResult, FindingsStore, ValidationError,
};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use super::findings::FindingsApi;

/// How long the store may take for all of it. A store locked by another
/// HEXE waits longer than a shutdown can.
const STORE_BOUND: Duration = Duration::from_millis(1500);
/// How long [`KeepSlot::close`] waits: the store, then the file.
const CLOSE_BOUND: Duration = Duration::from_millis(2500);
/// Tries for a finding that others keep changing.
const TRIES: usize = 4;

/// The edits of one finding that no reply has confirmed.
#[derive(Debug, Clone, PartialEq)]
pub struct LeftEdit {
    /// The finding.
    pub id: FindingId,
    /// Its number (`F-n`).
    pub seq: u32,
    /// What the edits started from.
    pub base: FindingDraft,
    /// What an update still in flight carries: it may be stored or not.
    pub sent: Option<FindingDraft>,
    /// What the user left.
    pub mine: FindingDraft,
}

/// Both texts, `theirs` first; one alone when it holds the other as whole
/// lines (`ok` is not in `the token`).
fn join(theirs: &str, mine: &str) -> String {
    let holds = |all: &str, part: &str| {
        let part = part.trim_end();
        part.is_empty() || format!("\n{all}\n").contains(&format!("\n{part}\n"))
    };
    if holds(theirs, mine) {
        theirs.to_owned()
    } else if holds(mine, theirs) {
        mine.to_owned()
    } else {
        format!("{}\n\n{mine}", theirs.trim_end())
    }
}

impl LeftEdit {
    /// The edits on top of `now`, the finding as stored; `None` when there
    /// is nothing left to save.
    pub fn onto(&self, now: &FindingDraft) -> Result<Option<FindingDraft>, ValidationError> {
        let mine = self.mine.clone().normalise()?;
        let mut next = now.clone();
        // Nobody else changed the field: it is as the edit found it, or as
        // this side's own update left it.
        macro_rules! ours {
            ($f:ident) => {
                now.$f == self.base.$f || self.sent.as_ref().is_some_and(|s| s.$f == now.$f)
            };
        }
        macro_rules! values {
            ($($f:ident),*) => {$(
                if ours!($f) {
                    next.$f.clone_from(&mine.$f);
                }
            )*};
        }
        macro_rules! texts {
            ($($f:ident),*) => {$(
                if ours!($f) {
                    next.$f.clone_from(&mine.$f);
                } else if mine.$f != self.base.$f {
                    next.$f = join(&now.$f, &mine.$f);
                }
            )*};
        }
        values!(title, status, severity, cvss, assets, references, tags, author);
        texts!(description, note, risk, remediation);
        let next = next.normalise()?;
        Ok((next != *now).then_some(next))
    }

    /// The texts the user changed, as Markdown for the file.
    fn markdown(&self) -> String {
        let mut out = format!("# F-{}\n", self.seq);
        let mut texts = 0;
        for (name, mine, base) in [
            ("Note", &self.mine.note, &self.base.note),
            (
                "Description",
                &self.mine.description,
                &self.base.description,
            ),
            ("Risk", &self.mine.risk, &self.base.risk),
            (
                "Remediation",
                &self.mine.remediation,
                &self.base.remediation,
            ),
            ("Title", &self.mine.title, &self.base.title),
        ] {
            if mine != base {
                texts += 1;
                out.push_str(&format!("\n## {name}\n\n{mine}\n"));
            }
        }
        if texts == 0 {
            out.push_str("\nAn edit of its status or another field was not saved.\n");
        }
        out
    }
}

/// Edits that did not reach the project's findings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsaved {
    /// The findings they belong to (`F-n`).
    pub findings: Vec<u32>,
    /// The file they are in; `None` when it could not be written.
    pub file: Option<PathBuf>,
    /// Their text.
    pub text: String,
}

impl Unsaved {
    fn of(left: &[LeftEdit], file: Option<PathBuf>) -> Self {
        let mut findings: Vec<u32> = left.iter().map(|l| l.seq).collect();
        findings.dedup();
        Self {
            findings,
            file,
            text: text_of(left),
        }
    }

    /// What the terminal says after HEXE closed: where the text is, or the
    /// text itself. Control characters are replaced.
    pub fn message(&self) -> String {
        let clean = crate::tools::proxy::columns::clean;
        let names: Vec<String> = self.findings.iter().map(|n| format!("F-{n}")).collect();
        let names = names.join(", ");
        match &self.file {
            Some(p) => format!(
                "HEXE could not save the last text of {names} in the project. It is in\n  {}",
                clean(&p.display().to_string())
            ),
            None => {
                let text: Vec<String> = self.text.lines().map(clean).collect();
                format!(
                    "HEXE could not save the last text of {names}. Copy it from here:\n\n{}",
                    text.join("\n")
                )
            }
        }
    }
}

fn text_of(left: &[LeftEdit]) -> String {
    let parts: Vec<String> = left.iter().map(LeftEdit::markdown).collect();
    parts.join("\n")
}

/// Edits being kept: a copy to fall back on, and the task saving them.
type Keeping = (Arc<Vec<LeftEdit>>, JoinHandle<Option<Unsaved>>);

/// The one hand-over of a session.
#[derive(Debug)]
pub(super) struct KeepSlot {
    /// Where a file may go (`None`: no project folder).
    dir: StdMutex<Option<PathBuf>>,
    running: StdMutex<Option<Keeping>>,
}

impl KeepSlot {
    pub(super) fn new(dir: Option<PathBuf>) -> Self {
        Self {
            dir: StdMutex::new(dir),
            running: StdMutex::new(None),
        }
    }

    /// Waits for what [`FindingsApi::keep`] took, with a bound of its own:
    /// it is the only copy of the user's text.
    pub(super) async fn close(&self) -> Option<Unsaved> {
        let taken = self
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let (left, task) = taken?;
        match tokio::time::timeout(CLOSE_BOUND, task).await {
            Ok(Ok(unsaved)) => unsaved,
            Ok(Err(_)) | Err(_) => Some(Unsaved::of(&left, None)),
        }
    }
}

impl FindingsApi<'_> {
    /// The project's folder goes when HEXE closes (a temporary project is
    /// deleted, or moved by Save as): no file there, the text is printed.
    pub fn no_rescue_file(&self) {
        *self.rescue_dir() = None;
    }

    /// Where [`Self::keep`] may put a file.
    pub(crate) fn rescue_dir(&self) -> std::sync::MutexGuard<'_, Option<PathBuf>> {
        self.handle
            .inner
            .findings_keep
            .dir
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// HEXE closes with these edits unconfirmed: saves them, or writes them
    /// to a file. Nothing answers; [`super::Engine::shutdown`] waits and
    /// reports what is not in the store.
    pub fn keep(&self, left: Vec<LeftEdit>) {
        if left.is_empty() {
            return;
        }
        let inner = &self.handle.inner;
        let left = Arc::new(left);
        let dir = self.rescue_dir().clone();
        let task = tokio::spawn(keep(inner.findings.clone(), dir, Arc::clone(&left)));
        *inner
            .findings_keep
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some((left, task));
    }
}

async fn keep(
    store: Option<FindingsStore>,
    dir: Option<PathBuf>,
    left: Arc<Vec<LeftEdit>>,
) -> Option<Unsaved> {
    let deadline = Instant::now() + STORE_BOUND;
    let mut lost = Vec::new();
    for edit in left.iter() {
        let why = match &store {
            Some(s) => match tokio::time::timeout_at(deadline, save(s, edit)).await {
                Ok(Ok(())) => continue,
                Ok(Err(e)) => e.to_string(),
                Err(_) => "the database took too long".to_owned(),
            },
            None => "findings are not available".to_owned(),
        };
        tracing::warn!(finding = edit.seq, %why, "last edit not saved on quit");
        lost.push(edit.clone());
    }
    if lost.is_empty() {
        return None;
    }
    let file = match dir {
        Some(dir) => write(dir, text_of(&lost)).await,
        None => None,
    };
    Some(Unsaved::of(&lost, file))
}

/// Puts `edit` onto the finding as stored now, again when it changes
/// between the read and the write.
async fn save(store: &FindingsStore, edit: &LeftEdit) -> FindingsResult<()> {
    let mut tries = 0;
    loop {
        tries += 1;
        let now = store
            .get(edit.id)
            .await?
            .ok_or(FindingsError::NotFound(edit.id))?;
        let Some(next) = edit.onto(&now.draft)? else {
            return Ok(());
        };
        match store.update(now.id, now.version, next).await {
            Err(FindingsError::Conflict { .. }) if tries < TRIES => {}
            done => return done.map(|_| ()),
        }
    }
}

/// Writes `text` to a new file in `dir`; `None` if it fails.
async fn write(dir: PathBuf, text: String) -> Option<PathBuf> {
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    write_to(
        dir.join(format!("unsaved-findings-{at}-{}.md", std::process::id())),
        text,
    )
    .await
}

/// Creates `path` with mode 0600 from its first byte. Whatever is there
/// already, a link included, is neither followed nor replaced: the write
/// fails, and the text is printed instead.
async fn write_to(path: PathBuf, text: String) -> Option<PathBuf> {
    let to = path.clone();
    let done = tokio::task::spawn_blocking(move || {
        hexe_core::project::fsutil::write_new_atomic(&to, text.as_bytes())
    })
    .await;
    match done {
        Ok(Ok(())) => Some(path),
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "unsaved findings text: no file either");
            None
        }
        Err(e) => {
            tracing::warn!(error = %e, "unsaved findings text: the write failed");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hexe_core::findings::Status;

    fn draft(note: &str) -> FindingDraft {
        let mut d = FindingDraft::titled("t");
        d.note = note.into();
        d
    }

    fn left(base: &str, sent: Option<&str>, mine: &str) -> LeftEdit {
        LeftEdit {
            id: FindingId::from_bytes([1; 16]),
            seq: 3,
            base: draft(base),
            sent: sent.map(draft),
            mine: draft(mine),
        }
    }

    fn note(e: &LeftEdit, now: &str) -> Option<String> {
        match e.onto(&draft(now)) {
            Ok(next) => next.map(|d| d.note),
            Err(e) => panic!("{e}"),
        }
    }

    #[test]
    fn a_text_lands_on_whatever_is_stored() {
        let e = left("old", Some("old one"), "old one two");
        assert_eq!(note(&e, "old").as_deref(), Some("old one two"));
        assert_eq!(note(&e, "old one").as_deref(), Some("old one two"));
        assert_eq!(note(&e, "old one two"), None, "already there");
        assert_eq!(
            note(&e, "theirs").as_deref(),
            Some("theirs\n\nold one two"),
            "both, theirs first"
        );
        // Inside a word is not there: both. As a line of its own it is.
        let short = left("", None, "ok");
        assert_eq!(
            note(&short, "the token is invalid").as_deref(),
            Some("the token is invalid\n\nok")
        );
        assert_eq!(note(&short, "first\nok\nlast"), None);
        // Untouched here: theirs stays as it is.
        assert_eq!(note(&left("old", None, "old"), "theirs"), None);
        // Emptied here, rewritten there.
        assert_eq!(note(&left("old", None, ""), "theirs"), None);
    }

    #[test]
    fn a_value_changed_elsewhere_stays() {
        let mut e = left("", None, "mine");
        e.mine.status = Status::Confirmed;
        let mut now = draft("");
        now.risk = "written elsewhere".into();
        let Ok(Some(next)) = e.onto(&now) else {
            panic!("nothing to save")
        };
        assert_eq!(next.status, Status::Confirmed);
        assert_eq!(next.risk, "written elsewhere");
        now.status = Status::Fixed;
        let Ok(Some(next)) = e.onto(&now) else {
            panic!("nothing to save")
        };
        assert_eq!((next.status, next.note.as_str()), (Status::Fixed, "mine"));
    }

    #[test]
    fn the_last_resort_prints_the_text_without_controls() {
        let u = Unsaved::of(&[left("", None, "a\x1b[2Jb\nsecond")], None);
        let text = u.message();
        assert!(text.contains("F-3") && text.contains("second"), "{text}");
        assert!(!text.contains('\x1b'), "{text:?}");
        let file = Unsaved {
            file: Some(PathBuf::from("/p/unsaved.md")),
            ..u
        };
        assert!(file.message().contains("/p/unsaved.md"));
        assert!(!file.message().contains("second"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_file_is_the_users_alone_and_follows_no_link() -> std::io::Result<()> {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let dir = tempfile::tempdir()?;
        let made = write_to(dir.path().join("new.md"), "note".into()).await;
        let Some(made) = made else {
            panic!("not written")
        };
        assert_eq!(std::fs::read_to_string(&made)?, "note");
        assert_eq!(
            std::fs::metadata(&made)?.permissions().mode() & 0o777,
            0o600
        );

        // A link to a file, and one to a place where none is yet.
        let target = dir.path().join("target");
        std::fs::write(&target, "untouched")?;
        let missing = dir.path().join("missing");
        for (name, to) in [("a.md", &target), ("b.md", &missing)] {
            let link = dir.path().join(name);
            symlink(to, &link)?;
            assert_eq!(write_to(link.clone(), "note".into()).await, None, "{name}");
            assert!(std::fs::symlink_metadata(&link)?.is_symlink());
        }
        assert_eq!(std::fs::read_to_string(&target)?, "untouched");
        assert!(!missing.exists());
        Ok(())
    }
}
