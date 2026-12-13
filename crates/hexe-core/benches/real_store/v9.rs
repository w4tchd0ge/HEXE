//! The measurements only the piece store has: the v8 → v9 migration of a
//! real file, and what a capture burst leaves on disk before and after the
//! packer ran.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use hexe_core::history::{
    HistoryOutcome, HistoryStore, MigrationProgress, NewEntry, StoreOptions, ToolSource,
};
use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};

use super::common::{file_bytes, load_average, median, ms, runtime, schema_version, Session};
use super::corpus::{Exchange, Source};
use super::Res;

/// `path` with `suffix` appended to its file name.
fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Removes `db` and everything SQLite and the migration put beside it.
fn remove_db(db: &Path) {
    for suffix in ["", "-wal", "-shm", ".pre-pieces", ".pre-pieces.tmp"] {
        let _ = std::fs::remove_file(beside(db, suffix));
    }
}

/// MB with one decimal (decimal units, like the app's toast).
fn mb(n: u64) -> String {
    format!("{:.1} MB", n as f64 / 1e6)
}

/// Migrates a copy of the v8 file `v8` at `work/history.sqlite`, `runs`
/// times, and prints the time of each phase and the sizes. The last copy
/// stays (migrated) for a search run.
pub fn migrate(v8: &Path, work: &Path, runs: usize) -> Res<PathBuf> {
    let version = schema_version(v8)?;
    if version >= 9 {
        return Err(format!("{} is schema v{version}, not v8", v8.display()));
    }
    std::fs::create_dir_all(work).map_err(|e| format!("cannot create {}: {e}", work.display()))?;
    let db = work.join("history.sqlite");
    let rt = runtime()?;
    let before = file_bytes(v8);
    println!(
        "migrate · {} (schema v{version}, {}) · runs {runs} (median)",
        v8.display(),
        mb(before)
    );
    println!(
        "run\ttotal_s\tbackup_s\trows_s\tpack_s\tverify_s\tcompact_s\tbefore\tafter\tbackup\tload"
    );
    let mut totals = Vec::new();
    for run in 1..=runs.max(1) {
        remove_db(&db);
        std::fs::copy(v8, &db).map_err(|e| format!("cannot copy the v8 file: {e}"))?;
        let events: Arc<Mutex<Vec<(Instant, MigrationProgress)>>> = Arc::default();
        let sink = Arc::clone(&events);
        let load = load_average();
        let start = Instant::now();
        let store = rt.block_on(HistoryStore::open_with_progress(
            db.clone(),
            StoreOptions::default(),
            move |p| {
                sink.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push((Instant::now(), p));
            },
        ));
        let total = start.elapsed();
        let store = store.map_err(|e| format!("the migration failed: {e}"))?;
        drop(store);
        let events = std::mem::take(&mut *events.lock().unwrap_or_else(PoisonError::into_inner));
        // When each phase ended: the time of its last report.
        let last = |pick: &dyn Fn(&MigrationProgress) -> bool| -> Duration {
            events
                .iter()
                .filter(|(_, p)| pick(p))
                .map(|(t, _)| t.saturating_duration_since(start))
                .next_back()
                .unwrap_or_default()
        };
        let backup_end = last(&|p| matches!(p, MigrationProgress::BackupDone { .. }));
        let rows_end = last(&|p| matches!(p, MigrationProgress::Rows { .. })).max(backup_end);
        let pack_end = last(&|p| matches!(p, MigrationProgress::Packing { .. })).max(rows_end);
        let verify_end = last(&|p| matches!(p, MigrationProgress::Verifying { .. })).max(pack_end);
        let compact_start = last(&|p| matches!(p, MigrationProgress::Compacting));
        let (after, backup) = events
            .iter()
            .find_map(|(_, p)| match p {
                MigrationProgress::Finished {
                    after_bytes,
                    backup,
                    ..
                } => Some((*after_bytes, backup.clone())),
                _ => None,
            })
            .ok_or("the migration did not report its end")?;
        let backup_bytes = backup.as_deref().map_or(0, file_bytes);
        let s = |d: Duration| format!("{:.2}", d.as_secs_f64());
        println!(
            "{run}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{load}",
            s(total),
            s(backup_end),
            s(rows_end.saturating_sub(backup_end)),
            s(pack_end.saturating_sub(rows_end)),
            s(verify_end.saturating_sub(pack_end)),
            s(total.saturating_sub(compact_start)),
            mb(before),
            mb(after),
            mb(backup_bytes),
        );
        totals.push(total);
    }
    println!("median total\t{:.2} s", median(totals).as_secs_f64());
    Ok(db)
}

/// The store's insert payload for a generated exchange (the corpus writer's
/// mapping).
fn entry(x: Exchange) -> NewEntry {
    let scheme = if x.https { Scheme::Https } else { Scheme::Http };
    let failed = x.response.is_none();
    let mut e = NewEntry::new(
        match x.source {
            Source::Proxy => ToolSource::Proxy,
            Source::Ritual => ToolSource::Ritual,
            Source::Scanner => ToolSource::Scanner,
        },
        Target::new(scheme, x.host, x.port),
        HttpMessage::request(x.request),
        x.response.map(HttpMessage::response),
    );
    e.started = SystemTime::UNIX_EPOCH + Duration::from_secs(x.started);
    if failed {
        e.outcome = HistoryOutcome::Failed;
        e.error = Some("connect: connection refused".to_owned());
    }
    e
}

/// Pieces by codec in the file at `db`: (raw, zstd, pending).
fn codecs(db: &Path) -> Res<(i64, i64, i64)> {
    let conn = rusqlite::Connection::open(db).map_err(|e| format!("cannot open: {e}"))?;
    let n = |codec: i64| -> Res<i64> {
        conn.query_row(
            "SELECT count(*) FROM pieces WHERE codec = ?",
            [codec],
            |r| r.get(0),
        )
        .map_err(|e| format!("cannot count pieces: {e}"))
    };
    Ok((n(0)?, n(1)?, n(2)?))
}

/// Writes `session` into a new store at `db` as a capture burst does
/// (batches of 256, the packer held back), then measures the file:
/// right after the burst, after `pack_pending`, and after a `VACUUM`.
pub fn burst(db: &Path, session: &Session) -> Res<()> {
    remove_db(db);
    let rt = runtime()?;
    let load = load_average();
    let (insert_time, pack_time, packed, after_burst, after_pack, pending_before) =
        rt.block_on(async {
            let store = HistoryStore::open(db.to_path_buf(), StoreOptions::default())
                .await
                .map_err(|e| format!("cannot create the store: {e}"))?;
            store.set_background_packing(false);
            let start = Instant::now();
            let mut batch = Vec::with_capacity(256);
            let mut exchanges = session.generate().peekable();
            while exchanges.peek().is_some() {
                batch.extend(exchanges.by_ref().take(256).map(entry));
                store
                    .insert(std::mem::take(&mut batch))
                    .await
                    .map_err(|e| format!("insert failed: {e}"))?;
            }
            let insert_time = start.elapsed();
            let after_burst = file_bytes(db);
            let pending_before = codecs(db)?.2;
            let start = Instant::now();
            let packed = store
                .pack_pending()
                .await
                .map_err(|e| format!("packing failed: {e}"))?;
            let pack_time = start.elapsed();
            let after_pack = file_bytes(db);
            drop(store);
            Ok::<_, String>((
                insert_time,
                pack_time,
                packed,
                after_burst,
                after_pack,
                pending_before,
            ))
        })?;
    drop(rt);
    let conn = rusqlite::Connection::open(db).map_err(|e| format!("cannot reopen: {e}"))?;
    conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
        .map_err(|e| format!("cannot checkpoint: {e}"))?;
    let checkpointed = file_bytes(db);
    conn.execute_batch("VACUUM")
        .map_err(|e| format!("cannot vacuum: {e}"))?;
    drop(conn);
    let vacuumed = file_bytes(db);
    let (raw, zstd, pending) = codecs(db)?;
    println!(
        "burst · {} exchanges · {} · load {load}",
        session.exchanges,
        crate::sharing_name(session.sharing)
    );
    println!(
        "inserts {} ms · pending pieces {pending_before} · pack_pending {} ms, {packed} became zstd",
        ms(insert_time),
        ms(pack_time)
    );
    println!(
        "file+wal: after the burst {} · after pack_pending {} · checkpointed {} · after VACUUM {}",
        mb(after_burst),
        mb(after_pack),
        mb(checkpointed),
        mb(vacuumed)
    );
    println!("pieces now: raw {raw} · zstd {zstd} · pending {pending}");
    Ok(())
}
