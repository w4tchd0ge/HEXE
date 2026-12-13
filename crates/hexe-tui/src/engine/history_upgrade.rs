//! The one-time upgrade of a project history to the piece store (PS3):
//! [`HistoryStore::open_with_progress`]'s progress turned into the
//! engine's existing notices (info toasts, the "History in memory only"
//! warning). Counts, sizes and file names only, never traffic.
//!
//! The progress callback runs on the store's blocking thread, so it only
//! offers each report to a bounded channel ([`open`]); the engine's open
//! task maps reports to notices with [`Upgrade::notice`], a pure function
//! of the report and the time, throttled to one progress toast per
//! [`PROGRESS_EVERY`].

use std::path::Path;
use std::time::{Duration, Instant};

use hexe_core::history::{FailureCause, MigrationFailure, MigrationProgress};
use hexe_core::history::{HistoryError, HistoryResult, HistoryStore, StoreOptions};
use tokio::sync::mpsc;

use super::notice::{EngineNotice, NoticeTx};

/// Shortest time between two progress toasts.
pub(super) const PROGRESS_EVERY: Duration = Duration::from_secs(2);

/// Reports waiting for the open task. The core sends a few per second
/// at most; a report that finds the channel full is dropped (a later one
/// says more), and the end of the upgrade does not depend on any of them.
const REPORTS: usize = 256;

/// Appended to the history file's name for the copy kept beside it (the
/// core's name for it; only used in texts when no report named it).
const BACKUP_SUFFIX: &str = ".pre-pieces";

/// What the user has been told about one open's upgrade.
#[derive(Debug)]
pub(super) struct Upgrade {
    /// The history file's name (`history.sqlite`), for the texts.
    file: String,
    /// The copy's file name, once a report named it.
    backup: Option<String>,
    /// The "upgrading" toast went out.
    started: bool,
    /// The upgrade committed (the core said so).
    finished: bool,
    /// The "compacting" toast went out (an earlier upgrade's compaction
    /// is finished at this open, QA-PS3-4).
    compacting: bool,
    /// When the last progress toast went out.
    last_progress: Option<Instant>,
}

impl Upgrade {
    /// Nothing reported yet, for the history file `db`.
    pub(super) fn new(db: &Path) -> Self {
        Self {
            file: file_name(db),
            backup: None,
            started: false,
            finished: false,
            compacting: false,
            last_progress: None,
        }
    }

    /// The copy's file name as the texts say it.
    fn backup_name(&self) -> String {
        self.backup
            .clone()
            .unwrap_or_else(|| format!("{}{BACKUP_SUFFIX}", self.file))
    }

    /// The notice for `report` at `now`, if one is due.
    pub(super) fn notice(
        &mut self,
        report: &MigrationProgress,
        now: Instant,
    ) -> Option<EngineNotice> {
        match report {
            MigrationProgress::BackupStarted { path }
            | MigrationProgress::BackupDone { path, .. } => {
                self.backup = Some(file_name(path));
                self.start(now)
            }
            MigrationProgress::Rows { done, total } => {
                self.progress(now, format!("Upgrading history · {done} of {total} rows"))
            }
            MigrationProgress::Packing { done, total } => self.progress(
                now,
                format!("Upgrading history · compressing {done} of {total} pieces"),
            ),
            MigrationProgress::Verifying { done, total } => self.progress(
                now,
                format!("Upgrading history · checking {done} of {total} rows"),
            ),
            // Inside an upgrade the end toast follows; alone, it is the
            // compaction an earlier, stopped upgrade left undone.
            MigrationProgress::Compacting if self.started || self.compacting => None,
            MigrationProgress::Compacting => {
                self.compacting = true;
                Some(EngineNotice::Message(
                    "Compacting history (one time)".to_owned(),
                ))
            }
            MigrationProgress::Finished {
                before_bytes,
                after_bytes,
                backup,
            } => {
                self.finished = true;
                if let Some(b) = backup {
                    self.backup = Some(file_name(b));
                }
                // Short enough that the copy's name shows at 80 to 120
                // columns; where it lives is in docs/CONFIG.md.
                Some(EngineNotice::Message(format!(
                    "History upgraded · {} · backup: {}",
                    sizes(*before_bytes, *after_bytes),
                    self.backup_name()
                )))
            }
            // A report this build does not know says nothing to the user.
            _ => None,
        }
    }

    /// The "upgrading" toast, once. The progress clock starts with it, so
    /// it is read before the first progress toast replaces it (QA-PS3-3).
    fn start(&mut self, now: Instant) -> Option<EngineNotice> {
        if self.started {
            return None;
        }
        self.started = true;
        self.last_progress = Some(now);
        Some(EngineNotice::Message(format!(
            "Upgrading history (one time) · backup: {}",
            self.backup_name()
        )))
    }

    /// A progress toast, at most one per [`PROGRESS_EVERY`].
    fn progress(&mut self, now: Instant, text: String) -> Option<EngineNotice> {
        let start = self.start(now);
        if start.is_some() {
            // The start toast stands for this report.
            return start;
        }
        if self
            .last_progress
            .is_some_and(|t| now.saturating_duration_since(t) < PROGRESS_EVERY)
        {
            return None;
        }
        self.last_progress = Some(now);
        Some(EngineNotice::Message(text))
    }

    /// The last word after the open returned: an upgrade that committed
    /// but whose final report was dropped still gets its toast.
    pub(super) fn closing(&self, opened: bool) -> Option<EngineNotice> {
        (opened && self.started && !self.finished).then(|| {
            EngineNotice::Message(format!("History upgraded · backup: {}", self.backup_name()))
        })
    }

    /// The warning when the open failed because of the upgrade; `None`
    /// when the upgrade is not why. The core reports every error of the
    /// upgrade as [`HistoryError::Migration`] (never as a damaged file:
    /// the upgrade runs in one transaction, so the file is as it was), and
    /// the history then runs in memory for the session. The level is the
    /// app's `Warning`, the weightiest one that is a toast: the app has no
    /// toast that stays (it fades after 6 s; the log keeps the reason), so
    /// the engine sends it after its other start-up warnings (QA-PS3-2)
    /// and it leads with what a cut at 80 columns must still say.
    pub(super) fn failure(&self, e: &HistoryError) -> Option<String> {
        let HistoryError::Migration(failure) = e else {
            return None;
        };
        let what = match failure {
            MigrationFailure::Backup { .. } => "could not write a backup",
            _ => "upgrade failed",
        };
        let cause = match failure.cause() {
            FailureCause::DiskFull => " · disk full".to_owned(),
            FailureCause::NotPermitted => " · not allowed to write".to_owned(),
            FailureCause::Mismatch { rows: 1 } => " · 1 row did not match its checksum".to_owned(),
            FailureCause::Mismatch { rows } => {
                format!(" · {rows} rows did not match their checksum")
            }
            _ => String::new(),
        };
        Some(format!(
            "History in memory only · {what} · {} unchanged{cause} · see log",
            self.file
        ))
    }
}

/// Opens the history file at `db`, telling the user about an upgrade on
/// the way. Returns the open's result and what was told (for the failure
/// text). The open itself runs on a blocking thread; this task only maps
/// reports to notices while it waits.
pub(super) async fn open(db: &Path, ui: &NoticeTx) -> (HistoryResult<HistoryStore>, Upgrade) {
    let (tx, mut rx) = mpsc::channel::<MigrationProgress>(REPORTS);
    // Called on the blocking thread: never waits, never fails loudly.
    let report = move |p: MigrationProgress| {
        let _ = tx.try_send(p);
    };
    let mut upgrade = Upgrade::new(db);
    let opening = HistoryStore::open_with_progress(db, StoreOptions::default(), report);
    tokio::pin!(opening);
    let result = loop {
        tokio::select! {
            r = &mut opening => break r,
            Some(p) = rx.recv() => {
                if let Some(n) = upgrade.notice(&p, Instant::now()) {
                    ui.deliver(n).await;
                }
            }
        }
    };
    // What arrived after the last turn (the sender is gone with the open).
    while let Ok(p) = rx.try_recv() {
        if let Some(n) = upgrade.notice(&p, Instant::now()) {
            ui.deliver(n).await;
        }
    }
    if let Some(n) = upgrade.closing(result.is_ok()) {
        ui.deliver(n).await;
    }
    (result, upgrade)
}

/// The last part of `path`, lossily, or the whole path when it has none.
fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// Two sizes, the unit said once when they share it: `135.8 → 14.2 MB`,
/// `1.9 MB → 774.1 kB`.
fn sizes(before: u64, after: u64) -> String {
    let (b, a) = (size(before), size(after));
    match (b.split_once(' '), a.split_once(' ')) {
        (Some((bn, bu)), Some((an, au))) if bu == au => format!("{bn} → {an} {au}"),
        _ => format!("{b} → {a}"),
    }
}

/// `n` bytes in decimal units with one decimal: `135.8 MB`, `812 B`.
pub(super) fn size(n: u64) -> String {
    const UNITS: [(u64, &str); 4] = [
        (1_000_000_000_000, "TB"),
        (1_000_000_000, "GB"),
        (1_000_000, "MB"),
        (1_000, "kB"),
    ];
    for (scale, unit) in UNITS {
        if n >= scale {
            // Display only: the f64 rounding does not matter here.
            return format!("{:.1} {unit}", n as f64 / scale as f64);
        }
    }
    format!("{n} B")
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn text(n: Option<EngineNotice>) -> Option<String> {
        match n {
            Some(EngineNotice::Message(t)) => Some(t),
            Some(other) => panic!("{other:?}"),
            None => None,
        }
    }

    fn db() -> PathBuf {
        PathBuf::from("/p/proj/history.sqlite")
    }

    fn backup() -> PathBuf {
        PathBuf::from("/p/proj/history.sqlite.pre-pieces")
    }

    #[test]
    fn a_whole_upgrade_reads_as_three_kinds_of_toast() {
        let mut u = Upgrade::new(&db());
        let t0 = Instant::now();
        assert_eq!(
            text(u.notice(&MigrationProgress::BackupStarted { path: backup() }, t0)),
            Some("Upgrading history (one time) · backup: history.sqlite.pre-pieces".into())
        );
        let done = MigrationProgress::BackupDone {
            path: backup(),
            bytes: 9,
            kept: false,
        };
        assert_eq!(text(u.notice(&done, t0)), None, "said once");
        let rows = |done| MigrationProgress::Rows { done, total: 5000 };
        // QA-PS3-3: the start toast is read before progress replaces it:
        // nothing within two seconds of it, nor of the last toast.
        assert_eq!(text(u.notice(&rows(10), t0)), None);
        assert_eq!(
            text(u.notice(&rows(20), t0 + Duration::from_millis(1999))),
            None
        );
        assert_eq!(
            text(u.notice(&rows(900), t0 + Duration::from_secs(2))),
            Some("Upgrading history · 900 of 5000 rows".into())
        );
        let t = t0 + Duration::from_secs(5);
        assert_eq!(
            text(u.notice(&MigrationProgress::Packing { done: 3, total: 7 }, t)),
            Some("Upgrading history · compressing 3 of 7 pieces".into())
        );
        let t = t + Duration::from_secs(3);
        assert_eq!(
            text(u.notice(
                &MigrationProgress::Verifying {
                    done: 4,
                    total: 5000
                },
                t
            )),
            Some("Upgrading history · checking 4 of 5000 rows".into())
        );
        assert_eq!(text(u.notice(&MigrationProgress::Compacting, t)), None);
        let fin = MigrationProgress::Finished {
            before_bytes: 135_812_345,
            after_bytes: 14_200_000,
            backup: Some(backup()),
        };
        assert_eq!(
            text(u.notice(&fin, t)),
            Some("History upgraded · 135.8 → 14.2 MB · backup: history.sqlite.pre-pieces".into()),
            "not throttled"
        );
        assert!(u.closing(true).is_none(), "already said");
        assert_eq!(u.failure(&HistoryError::InvalidQuery("x")), None);
    }

    /// The start toast comes once: a progress report that arrives first
    /// stands in for it, and the copy's report later says nothing.
    #[test]
    fn the_start_toast_comes_once_whatever_arrives_first() {
        let mut u = Upgrade::new(&db());
        let t0 = Instant::now();
        let first = text(u.notice(&MigrationProgress::Rows { done: 1, total: 2 }, t0));
        assert_eq!(
            first.as_deref(),
            Some("Upgrading history (one time) · backup: history.sqlite.pre-pieces")
        );
        let kept = MigrationProgress::BackupDone {
            path: backup(),
            bytes: 1,
            kept: true,
        };
        assert_eq!(text(u.notice(&kept, t0)), None);
        assert_eq!(
            text(u.notice(
                &MigrationProgress::Rows { done: 2, total: 2 },
                t0 + PROGRESS_EVERY
            )),
            Some("Upgrading history · 2 of 2 rows".into())
        );
    }

    #[test]
    fn an_upgrade_whose_last_report_was_lost_still_ends_with_a_toast() {
        let mut u = Upgrade::new(&db());
        let _ = u.notice(
            &MigrationProgress::BackupStarted { path: backup() },
            Instant::now(),
        );
        assert_eq!(
            text(u.closing(true)),
            Some("History upgraded · backup: history.sqlite.pre-pieces".into())
        );
        assert!(
            u.closing(false).is_none(),
            "a failed open says so elsewhere"
        );
        assert!(
            Upgrade::new(&db()).closing(true).is_none(),
            "no upgrade, no toast"
        );
    }

    /// A SQLite error with primary code `code`.
    fn sqlite(code: i32) -> rusqlite::Error {
        rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(code), None)
    }

    #[test]
    fn failures_say_the_upgrade_failed_the_file_is_unchanged_and_why() {
        let u = Upgrade::new(&db());
        let step = |e: HistoryError| {
            HistoryError::Migration(MigrationFailure::Step {
                source: Box::new(e),
            })
        };
        let cases = [
            (
                HistoryError::Migration(MigrationFailure::Verification {
                    failed: 3,
                    total: 9,
                }),
                "History in memory only · upgrade failed · history.sqlite unchanged \
                 · 3 rows did not match their checksum · see log",
            ),
            (
                HistoryError::Migration(MigrationFailure::Verification {
                    failed: 1,
                    total: 9,
                }),
                "History in memory only · upgrade failed · history.sqlite unchanged \
                 · 1 row did not match its checksum · see log",
            ),
            (
                // QA-PS3-1: a damaged value inside the upgrade.
                step(HistoryError::Corrupt(sqlite(rusqlite::ffi::SQLITE_CORRUPT))),
                "History in memory only · upgrade failed · history.sqlite unchanged \
                 · see log",
            ),
            (
                step(HistoryError::Sqlite(sqlite(rusqlite::ffi::SQLITE_FULL))),
                "History in memory only · upgrade failed · history.sqlite unchanged \
                 · disk full · see log",
            ),
            (
                step(HistoryError::Sqlite(sqlite(rusqlite::ffi::SQLITE_READONLY))),
                "History in memory only · upgrade failed · history.sqlite unchanged \
                 · not allowed to write · see log",
            ),
            (
                HistoryError::Migration(MigrationFailure::Backup {
                    path: backup(),
                    reason: "SQLite error Unknown".into(),
                    cause: FailureCause::Other,
                }),
                "History in memory only · could not write a backup · history.sqlite \
                 unchanged · see log",
            ),
            (
                HistoryError::Migration(MigrationFailure::Backup {
                    path: backup(),
                    reason: "disk full".into(),
                    cause: FailureCause::DiskFull,
                }),
                "History in memory only · could not write a backup · history.sqlite \
                 unchanged · disk full · see log",
            ),
        ];
        for (e, want) in cases {
            assert_eq!(u.failure(&e).as_deref(), Some(want), "{e}");
            assert!(want.chars().count() <= 160, "fits the app's notice cut");
            // QA-PS3-2: what a cut at 80 columns leaves says it.
            assert!(want.starts_with("History in memory only · "), "{want}");
        }
        // Anything else is not the upgrade's: a damaged file at an open
        // that upgraded nothing is set aside as before.
        assert_eq!(u.failure(&HistoryError::InvalidQuery("x")), None);
        let corrupt = HistoryError::Corrupt(sqlite(rusqlite::ffi::SQLITE_CORRUPT));
        assert_eq!(u.failure(&corrupt), None);
    }

    /// QA-PS3-3: the end toast says the unit once when both sizes share
    /// it, so the copy's name fits at 80 to 120 columns.
    #[test]
    fn the_end_toast_is_short_enough_to_name_the_copy() {
        assert_eq!(sizes(135_812_345, 14_200_000), "135.8 → 14.2 MB");
        assert_eq!(sizes(1_867_776, 774_144), "1.9 MB → 774.1 kB");
        assert_eq!(sizes(999, 10), "999 → 10 B");
        let mut u = Upgrade::new(&db());
        let fin = MigrationProgress::Finished {
            before_bytes: 251_428_864,
            after_bytes: 130_800_000,
            backup: Some(backup()),
        };
        let t = text(u.notice(&fin, Instant::now())).unwrap_or_default();
        assert_eq!(
            t,
            "History upgraded · 251.4 → 130.8 MB · backup: history.sqlite.pre-pieces"
        );
        assert!(t.chars().count() <= 76, "{} chars", t.chars().count());
    }

    /// QA-PS3-4: the compaction a stopped upgrade left undone, finished at
    /// the next open, says so once; inside an upgrade it says nothing.
    #[test]
    fn a_compaction_alone_says_so_once() {
        let mut u = Upgrade::new(&db());
        let t = Instant::now();
        assert_eq!(
            text(u.notice(&MigrationProgress::Compacting, t)).as_deref(),
            Some("Compacting history (one time)")
        );
        assert_eq!(text(u.notice(&MigrationProgress::Compacting, t)), None);
        assert!(u.closing(true).is_none(), "not an upgrade");
        let mut u = Upgrade::new(&db());
        let _ = u.notice(&MigrationProgress::BackupStarted { path: backup() }, t);
        assert_eq!(text(u.notice(&MigrationProgress::Compacting, t)), None);
    }

    #[test]
    fn sizes_read_in_decimal_units() {
        assert_eq!(size(0), "0 B");
        assert_eq!(size(999), "999 B");
        assert_eq!(size(1_000), "1.0 kB");
        assert_eq!(size(135_812_345), "135.8 MB");
        assert_eq!(size(14_249_999), "14.2 MB");
        assert_eq!(size(2_500_000_000), "2.5 GB");
        assert_eq!(size(u64::MAX), "18446744.1 TB");
    }

    /// A file that needs no upgrade opens without a word; a second
    /// open of the same file neither.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn opening_a_current_file_says_nothing() {
        let dir = match tempfile::tempdir() {
            Ok(d) => d,
            Err(e) => panic!("{e}"),
        };
        let db = dir.path().join("history.sqlite");
        let (tx, mut rx) = super::super::notice::channel(64);
        for _ in 0..2 {
            let (opened, said) = open(&db, &tx).await;
            assert!(opened.is_ok(), "{:?}", opened.err());
            assert!(!said.started);
            assert!(rx.try_recv().is_err());
        }
        assert!(!db.with_file_name("history.sqlite.pre-pieces").exists());
    }
}
