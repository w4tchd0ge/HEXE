//! The v8 → v9 migration: whole-message `blobs` become recipes of pieces
//! (`docs/design/piece-store.md` §8).
//!
//! 1. [`backup`], before anything changes: a file that holds messages is
//!    copied to `<name>.pre-pieces` beside it (`VACUUM INTO`, a consistent
//!    snapshot including the WAL, mode 0600), fresh on every attempt. No
//!    copy, no migration.
//! 2. [`run`], inside the one migration transaction: every message is cut
//!    and stored as pieces, then **every** message is reassembled from its
//!    pieces and its SHA-256 compared with the `blobs.hash` it came from.
//!    One mismatch fails the step, so the transaction rolls back and the
//!    file is as it was.
//!
//! Both work one message at a time; nothing here holds a project's traffic
//! in memory. Progress is counts and sizes only. Every error on the way is
//! a [`MigrationFailure`], never a damaged file ([`upgrade_failed`]).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};

use crate::pieces::template::endpoint_key;

use super::piecestore::{
    apply_packed, opt_blob, pack_batch, pending_batch, read_recipe, PieceCache, PieceTx,
};
use super::{HistoryError, HistoryResult};

/// Why a migration to the piece store stopped
/// ([`HistoryError::Migration`]). Counts, file paths and error classes
/// only: nothing from the traffic.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum MigrationFailure {
    /// The copy of the file kept beside it could not be made, so nothing
    /// was migrated.
    #[error("the backup could not be written to {}: {reason}", path.display())]
    Backup {
        /// Where the copy was to go (`<name>.pre-pieces`).
        path: PathBuf,
        /// The file-system or SQLite reason (an error class, no content).
        reason: String,
        /// What the reason comes down to, for a short message.
        cause: FailureCause,
    },
    /// Messages rewritten as pieces did not read back as they were stored
    /// (bytes, SHA-256 or length), so the rewrite was rolled back.
    #[error("verification failed for {failed} of {total} messages")]
    Verification {
        /// Rows with a message that did not check out.
        failed: u64,
        /// Rows in the file.
        total: u64,
    },
    /// Any other error while the file was being upgraded (a SQLite error,
    /// a value of the old layout that is not what it should be): the
    /// upgrade's transaction rolled back and the file is as it was. It is
    /// never reported as a damaged file, so the file is never set aside
    /// for it (QA-PS3-1).
    #[error("the upgrade stopped: {source}")]
    Step {
        /// The error the upgrade stopped on.
        #[source]
        source: Box<HistoryError>,
    },
}

/// What a [`MigrationFailure`] comes down to, for a short message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FailureCause {
    /// The disk (or the file system's quota) is full.
    DiskFull,
    /// The file or its folder may not be written.
    NotPermitted,
    /// This many rows did not read back as they were stored.
    Mismatch {
        /// Rows that did not match their checksum.
        rows: u64,
    },
    /// Anything else (the log says what).
    Other,
}

impl FailureCause {
    /// The cause of a file-system error.
    fn of_io(e: &io::Error) -> Self {
        use io::ErrorKind as K;
        match e.kind() {
            K::StorageFull | K::QuotaExceeded => Self::DiskFull,
            K::PermissionDenied | K::ReadOnlyFilesystem => Self::NotPermitted,
            _ => Self::Other,
        }
    }

    /// The cause of a SQLite error (its primary code).
    fn of_sqlite(e: &rusqlite::Error) -> Self {
        use rusqlite::ErrorCode as C;
        match e.sqlite_error_code() {
            Some(C::DiskFull) => Self::DiskFull,
            Some(C::ReadOnly | C::PermissionDenied) => Self::NotPermitted,
            _ => Self::Other,
        }
    }

    /// The cause of a store error.
    fn of_history(e: &HistoryError) -> Self {
        match e {
            HistoryError::Open { source, .. }
            | HistoryError::Corrupt(source)
            | HistoryError::Locked(source)
            | HistoryError::Sqlite(source) => Self::of_sqlite(source),
            HistoryError::Migration(m) => m.cause(),
            _ => Self::Other,
        }
    }
}

impl MigrationFailure {
    /// What the failure comes down to.
    pub fn cause(&self) -> FailureCause {
        match self {
            Self::Backup { cause, .. } => *cause,
            Self::Verification { failed, .. } => FailureCause::Mismatch { rows: *failed },
            Self::Step { source } => FailureCause::of_history(source),
        }
    }
}

/// `e`, raised while a file was being upgraded, as an upgrade failure:
/// whatever it was (a damaged value, a full disk, a lock), the upgrade's
/// transaction rolled back, so it is never a damaged *file* (QA-PS3-1).
pub(crate) fn upgrade_failed(e: HistoryError) -> HistoryError {
    match e {
        e @ HistoryError::Migration(_) => e,
        e => HistoryError::Migration(MigrationFailure::Step {
            source: Box::new(e),
        }),
    }
}

/// What a v8 → v9 migration is doing, for a caller that shows progress
/// ([`HistoryStore::open_with_progress`](super::HistoryStore::open_with_progress)).
/// Counts, sizes and file paths only: nothing from the traffic.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum MigrationProgress {
    /// The copy of the file is being written to `path`.
    BackupStarted {
        /// Where the copy goes (`<name>.pre-pieces`).
        path: PathBuf,
    },
    /// The copy is written.
    BackupDone {
        /// The copy.
        path: PathBuf,
        /// Its size.
        bytes: u64,
        /// Always `false` now: every attempt writes a fresh copy, replacing
        /// one an earlier attempt left (QA-2930).
        kept: bool,
    },
    /// `done` of `total` rows have been rewritten as pieces.
    Rows {
        /// Rows rewritten.
        done: u64,
        /// Rows in the file.
        total: u64,
    },
    /// `done` of `total` body pieces have been packed (zstd where it pays).
    Packing {
        /// Pieces packed or settled raw.
        done: u64,
        /// Pieces to look at.
        total: u64,
    },
    /// `done` of `total` rows have been reassembled and compared with
    /// their old SHA-256.
    Verifying {
        /// Rows checked.
        done: u64,
        /// Rows in the file.
        total: u64,
    },
    /// The migration is committed; the file is being compacted.
    Compacting,
    /// Done.
    Finished {
        /// The database file's size before the migration.
        before_bytes: u64,
        /// Its size now.
        after_bytes: u64,
        /// The copy kept beside it, if one was made (file databases).
        backup: Option<PathBuf>,
    },
}

/// The progress callback as the migration passes it around.
pub(crate) type Progress<'a> = &'a mut dyn FnMut(MigrationProgress);

/// Appended to the database's file name for the copy kept beside it.
pub(crate) const BACKUP_SUFFIX: &str = ".pre-pieces";

/// Rows between two reference-count flushes of the rewrite.
const FLUSH_ROWS: u32 = 2048;

/// Shortest time between two progress reports that are less than 1 % apart.
const REPORT_EVERY: Duration = Duration::from_millis(250);

/// The tables of schema v9. `messages_v9` and `entries_fts_v9` take the
/// old tables' names at the end of the step.
const CREATE: &str = "
    CREATE TABLE head_pieces (
        id       INTEGER PRIMARY KEY AUTOINCREMENT,
        hash     BLOB    NOT NULL,
        refcount INTEGER NOT NULL,
        bytes    BLOB    NOT NULL
    );
    CREATE INDEX head_pieces_hash ON head_pieces(substr(hash, 1, 8));
    CREATE TABLE pieces (
        id       INTEGER PRIMARY KEY AUTOINCREMENT,
        hash     BLOB    NOT NULL,
        codec    INTEGER NOT NULL,
        len      INTEGER NOT NULL,
        refcount INTEGER NOT NULL,
        bytes    BLOB    NOT NULL
    );
    CREATE INDEX pieces_hash ON pieces(substr(hash, 1, 8));
    -- The to-do list of the packer: pieces stored raw and not tried yet.
    CREATE INDEX pieces_pending ON pieces(id) WHERE codec = 2;
    CREATE TABLE messages_v9 (
        id          INTEGER PRIMARY KEY REFERENCES entries(id) ON DELETE CASCADE,
        req_recipe  BLOB NOT NULL,
        resp_recipe BLOB
    );
    CREATE VIRTUAL TABLE head_fts USING fts5(
        line, tokenize = 'trigram', content = '', contentless_delete = 1);
    CREATE VIRTUAL TABLE entries_fts_v9 USING fts5(url, host, tokenize = 'trigram');";

/// Swaps the new tables in and drops the old layout.
const FINISH: &str = "
    INSERT INTO entries_fts_v9 (rowid, url, host) SELECT rowid, url, host FROM entries_fts;
    DROP TABLE entries_fts;
    ALTER TABLE entries_fts_v9 RENAME TO entries_fts;
    DROP TABLE messages;
    DROP TABLE blobs;
    ALTER TABLE messages_v9 RENAME TO messages;";

/// Where the copy of `db` goes: `<name>.pre-pieces` beside it.
pub(crate) fn backup_path(db: &Path) -> PathBuf {
    let mut name = db.as_os_str().to_owned();
    name.push(BACKUP_SUFFIX);
    PathBuf::from(name)
}

/// The copy could not be made: [`MigrationFailure::Backup`] with the
/// copy's path and the SQLite error's class. Whatever SQLite says (a
/// source it calls corrupt or locked too), it is a failed backup, never a
/// damaged file (QA-PS3-1).
fn backup_failed(path: &Path, e: &rusqlite::Error) -> HistoryError {
    HistoryError::Migration(MigrationFailure::Backup {
        path: path.to_path_buf(),
        reason: match e.sqlite_error_code() {
            Some(code) => format!("SQLite error {code:?}"),
            None => "SQLite error".to_owned(),
        },
        cause: FailureCause::of_sqlite(e),
    })
}

/// [`backup_failed`] for a file-system error.
fn backup_io(path: &Path, e: &io::Error) -> HistoryError {
    HistoryError::Migration(MigrationFailure::Backup {
        path: path.to_path_buf(),
        reason: crate::project::fsutil::io_reason(e).to_string(),
        cause: FailureCause::of_io(e),
    })
}

/// Writes a consistent copy of the database behind `conn` to `target`
/// (`VACUUM INTO`). On unix the path goes to SQLite as its bytes, so a
/// project folder whose name is not UTF-8 works too.
fn vacuum_into(conn: &Connection, target: &Path) -> rusqlite::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        // SQLite hands the text to the VFS as bytes; `CAST` keeps them as
        // they are.
        conn.execute(
            "VACUUM INTO CAST(?1 AS TEXT)",
            [target.as_os_str().as_bytes()],
        )
        .map(drop)
    }
    #[cfg(not(unix))]
    {
        let Some(target) = target.to_str() else {
            return Err(rusqlite::Error::InvalidPath(target.to_path_buf()));
        };
        conn.execute("VACUUM INTO ?1", [target]).map(drop)
    }
}

/// Creates `path` empty and owner-only (0600 on unix), failing if it
/// exists.
fn create_private_new(path: &Path) -> io::Result<()> {
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    drop(opts.open(path)?);
    Ok(())
}

/// Tightens `path` to 0600 (unix; elsewhere the profile directory's ACL
/// is what protects it, as for the database itself).
fn restrict(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// Copies the database behind `conn` (the file `db`) to
/// [`backup_path`]`(db)` before it is migrated.
///
/// **Every attempt writes a fresh copy** (decision "PS3 review
/// decisions", QA-2930): the copy is written under a temporary name and
/// renamed into place only when complete, replacing a copy an earlier
/// attempt left. That one is never newer: an attempt that failed rolled
/// back, so the file is what it was then, or what was written to it since
/// (by an older build). A file of the final name is therefore always a
/// whole copy of what is being migrated. Anything but a regular file in
/// the way (a directory, a symlink) fails the open and is left alone.
pub(crate) fn backup(
    conn: &Connection,
    db: &Path,
    progress: Progress<'_>,
) -> HistoryResult<PathBuf> {
    let path = backup_path(db);
    match fs::symlink_metadata(&path) {
        Ok(m) if m.file_type().is_file() => {}
        Ok(_) => {
            let e = io::Error::new(io::ErrorKind::AlreadyExists, "not a regular file");
            return Err(backup_io(&path, &e));
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(backup_io(&path, &e)),
    }
    progress(MigrationProgress::BackupStarted { path: path.clone() });
    let tmp = {
        let mut name = path.as_os_str().to_owned();
        name.push(".tmp");
        PathBuf::from(name)
    };
    match fs::remove_file(&tmp) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(backup_io(&path, &e)),
    }
    // Created owner-only first: `VACUUM INTO` fills an empty file and
    // keeps its mode, so the copy is never readable by others.
    create_private_new(&tmp).map_err(|e| backup_io(&path, &e))?;
    let written = (|| -> HistoryResult<u64> {
        vacuum_into(conn, &tmp).map_err(|e| backup_failed(&path, &e))?;
        restrict(&tmp).map_err(|e| backup_io(&path, &e))?;
        let file = fs::File::open(&tmp).map_err(|e| backup_io(&path, &e))?;
        file.sync_all().map_err(|e| backup_io(&path, &e))?;
        let bytes = file.metadata().map_err(|e| backup_io(&path, &e))?.len();
        if bytes == 0 {
            return Err(backup_io(&path, &io::Error::other("the copy is empty")));
        }
        fs::rename(&tmp, &path).map_err(|e| backup_io(&path, &e))?;
        Ok(bytes)
    })();
    let bytes = match written {
        Ok(bytes) => bytes,
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
    };
    // The rename is durable once the directory is; best effort.
    if let Some(dir) = path.parent() {
        if let Ok(dir) = fs::File::open(dir) {
            let _ = dir.sync_all();
        }
    }
    tracing::info!(bytes, "history copied before the piece-store migration");
    progress(MigrationProgress::BackupDone {
        path: path.clone(),
        bytes,
        kept: false,
    });
    Ok(path)
}

/// Reports `done` of `total` at most every [`REPORT_EVERY`] or 1 %.
struct Throttle {
    last: Instant,
    last_done: u64,
    step: u64,
}

impl Throttle {
    fn new(total: u64) -> Self {
        Self {
            last: Instant::now(),
            last_done: 0,
            step: (total / 100).max(1),
        }
    }

    /// True when `done` is worth reporting now.
    fn due(&mut self, done: u64, total: u64) -> bool {
        let due = done == total
            || done.saturating_sub(self.last_done) >= self.step
                && self.last.elapsed() >= Duration::from_millis(20)
            || self.last.elapsed() >= REPORT_EVERY;
        if due {
            self.last = Instant::now();
            self.last_done = done;
        }
        due
    }
}

/// The v9 step, inside the migration transaction `tx`: creates the piece
/// tables, rewrites every message, checks every message, and drops the old
/// layout. Returns how many rows it rewrote.
pub(crate) fn run(tx: &Connection, progress: Progress<'_>) -> HistoryResult<u64> {
    tx.execute_batch(CREATE)?;
    let total: i64 = tx.query_row("SELECT count(*) FROM messages", [], |r| r.get(0))?;
    let total = u64::try_from(total).unwrap_or(0);
    let mut written = 0u64;
    if total > 0 {
        written = rewrite(tx, total, progress)?;
        pack(tx, progress)?;
        verify(tx, written, total, progress)?;
    }
    tx.execute_batch(FINISH)?;
    Ok(written)
}

/// Cuts every message into pieces and writes its recipes to `messages_v9`.
/// A row whose request has no `blobs` row had no bytes before (no read
/// returned it) and gets no recipe; a response without one stays absent.
fn rewrite(tx: &Connection, total: u64, progress: Progress<'_>) -> HistoryResult<u64> {
    let mut select = tx.prepare(
        "SELECT m.id, rb.bytes, sb.bytes FROM messages m \
         LEFT JOIN blobs rb ON rb.hash = m.req_hash \
         LEFT JOIN blobs sb ON sb.hash = m.resp_hash \
         ORDER BY m.id",
    )?;
    let mut insert =
        tx.prepare("INSERT INTO messages_v9 (id, req_recipe, resp_recipe) VALUES (?, ?, ?)")?;
    let mut rows = select.query([])?;
    // The migration's own cache: it may learn from this transaction before
    // the commit, because it is thrown away with it.
    let mut cache = PieceCache::default();
    let mut throttle = Throttle::new(total);
    let (mut done, mut written, mut bare) = (0u64, 0u64, 0u64);
    let mut more = true;
    while more {
        let mut pieces = PieceTx::new(tx, &cache);
        for _ in 0..FLUSH_ROWS {
            let Some(row) = rows.next()? else {
                more = false;
                break;
            };
            done += 1;
            let id: i64 = row.get(0)?;
            match opt_blob(row, 1)? {
                Some(request) => {
                    // Rows go in id order, so a response is refined against
                    // its endpoint's previous one, as an insert does (PS4).
                    let endpoint = endpoint_key(request);
                    let request = pieces.store_message(request)?;
                    let response = match opt_blob(row, 2)? {
                        Some(response) => Some(pieces.store_planned(response, None, endpoint)?),
                        None => None,
                    };
                    insert.execute(params![id, request, response])?;
                    written += 1;
                }
                None => bare += 1,
            }
            if throttle.due(done, total) {
                progress(MigrationProgress::Rows { done, total });
            }
        }
        pieces.flush()?;
        let learned = pieces.finish();
        cache.apply(learned);
    }
    if bare > 0 {
        tracing::warn!(
            rows = bare,
            "history rows without stored bytes carried over as they were"
        );
    }
    Ok(written)
}

/// Packs the body pieces the rewrite left pending, here and now (worker
/// threads; a migration is not latency-critical), so a migrated file has
/// nothing left for the background packer.
fn pack(tx: &Connection, progress: Progress<'_>) -> HistoryResult<()> {
    let total: i64 = tx.query_row("SELECT count(*) FROM pieces WHERE codec = 2", [], |r| {
        r.get(0)
    })?;
    let total = u64::try_from(total).unwrap_or(0);
    let mut throttle = Throttle::new(total);
    let mut done = 0u64;
    loop {
        let batch = pending_batch(tx)?;
        if batch.is_empty() {
            break;
        }
        let packed = pack_batch(&batch, &|| false);
        let (_, settled) = apply_packed(tx, &packed)?;
        if settled == 0 {
            // Cannot happen (every piece of a batch is settled); never spin.
            break;
        }
        done = done.saturating_add(settled).min(total);
        if throttle.due(done, total) {
            progress(MigrationProgress::Packing { done, total });
        }
    }
    Ok(())
}

/// Reassembles every message from its pieces and compares its SHA-256
/// with the `blobs.hash` it was stored under, and its length with the
/// row's (reads are checked against that length from now on). Every row
/// is checked; any that fails stops the migration
/// ([`MigrationFailure::Verification`], with the count).
fn verify(tx: &Connection, written: u64, total: u64, progress: Progress<'_>) -> HistoryResult<()> {
    let mut select = tx.prepare(
        "SELECT o.req_hash, o.resp_hash, n.req_recipe, n.resp_recipe, e.req_len, e.resp_len, \
         length(rb.bytes), length(sb.bytes) \
         FROM messages o JOIN messages_v9 n ON n.id = o.id \
         JOIN blobs rb ON rb.hash = o.req_hash \
         LEFT JOIN blobs sb ON sb.hash = o.resp_hash \
         LEFT JOIN entries e ON e.id = o.id ORDER BY o.id",
    )?;
    let mut rows = select.query([])?;
    let mut throttle = Throttle::new(total);
    let (mut done, mut failed) = (0u64, 0u64);
    // One message: it has a length, reads back, and hashes as before.
    let same = |recipe: &[u8], len: Option<i64>, hash: &[u8]| -> bool {
        let Some(len) = len.and_then(|l| u64::try_from(l).ok()) else {
            return false;
        };
        read_recipe(tx, recipe, len).is_ok_and(|bytes| Sha256::digest(&bytes).as_slice() == hash)
    };
    while let Some(row) = rows.next()? {
        let blob = |at: usize| opt_blob(row, at);
        let req_stored: Option<i64> = row.get(6)?;
        let resp_stored: Option<i64> = row.get(7)?;
        // The row's recorded lengths must be its bytes' lengths.
        let request = row.get::<_, Option<i64>>(4)? == req_stored
            && blob(2)?.is_some_and(|recipe| {
                same(
                    recipe,
                    req_stored,
                    blob(0).ok().flatten().unwrap_or_default(),
                )
            });
        let response = match (blob(3)?, resp_stored) {
            (Some(recipe), Some(_)) => {
                row.get::<_, Option<i64>>(5)? == resp_stored
                    && same(recipe, resp_stored, blob(1)?.unwrap_or_default())
            }
            (None, None) => true,
            _ => false,
        };
        if !(request && response) {
            failed += 1;
        }
        done += 1;
        if throttle.due(done, total) {
            progress(MigrationProgress::Verifying { done, total });
        }
    }
    // A row that was not rewritten at all counts too.
    let failed = failed.saturating_add(written.abs_diff(done));
    if failed > 0 {
        tracing::warn!(failed, total, "piece-store migration stopped by its check");
        return Err(HistoryError::Migration(MigrationFailure::Verification {
            failed,
            total,
        }));
    }
    if done != total {
        progress(MigrationProgress::Verifying { done: total, total });
    }
    Ok(())
}
