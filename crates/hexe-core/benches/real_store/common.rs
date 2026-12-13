//! The parts of the real-store measurements that use only the history API
//! the store had before the piece store (PS3) too: writing the synthetic
//! session through the store, and timing `HistoryStore::query` text
//! searches. So the same file, built on the commit before PS3, times the
//! old layout with the old code (design doc §10.2 says how).

use std::path::Path;
use std::time::{Duration, Instant};

use hexe_core::history::{HistoryQuery, HistoryStore, StoreOptions};

use super::corpus::{Sharing, Synthetic};
use super::Res;

/// Which synthetic session.
#[derive(Debug, Clone, Copy)]
pub struct Session {
    /// The generator's seed.
    pub seed: u64,
    /// Exchanges in the session.
    pub exchanges: usize,
    /// How much it repeats itself.
    pub sharing: Sharing,
}

impl Session {
    /// The session's exchanges.
    pub fn generate(&self) -> Synthetic {
        Synthetic::with_sharing(self.seed, self.exchanges, self.sharing)
    }

    /// The tool's needles for this session (`Synthetic::needles`), which
    /// some take from what the session served, so it is played through
    /// once first (nothing kept).
    pub fn needles(&self) -> Vec<(String, Vec<u8>)> {
        let mut s = self.generate();
        for _ in s.by_ref() {}
        s.needles()
    }
}

/// A multi-threaded runtime like the app's (two workers).
pub fn runtime() -> Res<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|e| format!("cannot start the async runtime: {e}"))
}

/// The size of `path` plus its `-wal`, 0 for what is not there.
pub fn file_bytes(path: &Path) -> u64 {
    let size = |p: &Path| std::fs::metadata(p).map_or(0, |m| m.len());
    let mut wal = path.as_os_str().to_owned();
    wal.push("-wal");
    size(path) + size(Path::new(&wal))
}

/// `PRAGMA user_version` of `path`, opened read-only.
pub fn schema_version(path: &Path) -> Res<i64> {
    let conn = rusqlite::Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    conn.query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|e| format!("cannot read the schema version: {e}"))
}

/// The 1-minute load average, for the noise column.
pub fn load_average() -> String {
    std::fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|s| s.split_whitespace().next().map(str::to_owned))
        .unwrap_or_else(|| "?".to_owned())
}

/// The median of `times` (the upper one of an even count).
pub fn median(mut times: Vec<Duration>) -> Duration {
    times.sort_unstable();
    times.get(times.len() / 2).copied().unwrap_or_default()
}

/// Milliseconds with one decimal.
pub fn ms(d: Duration) -> String {
    format!("{:.1}", d.as_secs_f64() * 1000.0)
}

/// A short checksum of a list of row ids, to compare two runs' hits.
pub fn id_sum(ids: &[i64]) -> u64 {
    ids.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &id| {
        (h ^ id as u64).wrapping_mul(0x0100_0000_01b3)
    })
}

/// One timed search: the hits of the last run and every timed run.
pub struct Timed {
    /// Matching row ids, newest first as the store returns them.
    pub ids: Vec<i64>,
    /// Each timed run.
    pub times: Vec<Duration>,
}

/// Times `HistoryStore::query` for `needle` on the store at `path`,
/// `runs` times after one untimed warm-up. Each run opens the store anew,
/// so nothing a store keeps between queries (hit sets) is reused; the
/// operating system's page cache is warm. Only the query is timed.
/// `warm`: each run first makes one head-only query for a needle no case
/// uses (what a store builds once, the head map, is then built).
pub fn time_query(
    rt: &tokio::runtime::Runtime,
    path: &Path,
    needle: &str,
    bodies: bool,
    limit: u32,
    runs: usize,
    warm: bool,
) -> Res<Timed> {
    let mut times = Vec::new();
    let mut ids = Vec::new();
    for run in 0..=runs.max(1) {
        let (took, got) = rt.block_on(async {
            let store = HistoryStore::open(path.to_path_buf(), StoreOptions::default())
                .await
                .map_err(|e| format!("cannot open {}: {e}", path.display()))?;
            if warm {
                // A head-only search for a needle no case uses: whatever a
                // store builds once (the head map) is built, no hit set of a
                // timed needle is kept.
                let q = HistoryQuery {
                    text: Some(WARM_UP.to_owned()),
                    limit: 1,
                    ..HistoryQuery::default()
                };
                store
                    .query(q)
                    .await
                    .map_err(|e| format!("warm-up query failed: {e}"))?;
            }
            let q = HistoryQuery {
                text: Some(needle.to_owned()),
                search_bodies: bodies,
                limit,
                ..HistoryQuery::default()
            };
            let start = Instant::now();
            let rows = store
                .query(q)
                .await
                .map_err(|e| format!("query failed: {e}"))?;
            let took = start.elapsed();
            drop(store);
            Ok::<_, String>((took, rows.into_iter().map(|r| r.id.0).collect::<Vec<_>>()))
        })?;
        if run > 0 {
            times.push(took);
        }
        if run > 1 && got != ids {
            return Err("two runs of one query returned different rows".to_owned());
        }
        ids = got;
    }
    Ok(Timed { ids, times })
}

/// The page size the history views ask for.
pub fn page_limit() -> u32 {
    HistoryQuery::default().limit
}

/// The warm-up needle of `--warm` (in no corpus).
const WARM_UP: &str = "zq-warm-up-qz";

/// Times every needle of `session` on the store at `path`: body search
/// and head-only search, all matches and one page. Prints one line per
/// case and the totals. Needles that are not UTF-8 (the query takes text)
/// are skipped and said so.
pub fn search_report(path: &Path, session: &Session, runs: usize, warm: bool) -> Res<()> {
    let rt = runtime()?;
    let version = schema_version(path)?;
    println!(
        "search · {} · schema v{version} · {} · runs {runs} (median){} · load {}",
        path.display(),
        crate::sharing_name(session.sharing),
        if warm { " · warm" } else { "" },
        load_average()
    );
    println!("needle\tsearch\tlimit\thits\tids\tmedian_ms\truns_ms\tload");
    let mut totals = std::collections::BTreeMap::<(bool, bool), Duration>::new();
    for (label, bytes) in session.needles() {
        let Ok(needle) = String::from_utf8(bytes) else {
            println!("{label}\t(skipped: not UTF-8)");
            continue;
        };
        for bodies in [true, false] {
            for all in [true, false] {
                let limit = if all { u32::MAX } else { page_limit() };
                let t = time_query(&rt, path, &needle, bodies, limit, runs, warm)?;
                let m = median(t.times.clone());
                *totals.entry((bodies, all)).or_default() += m;
                println!(
                    "{label}\t{}\t{}\t{}\t{:016x}\t{}\t{}\t{}",
                    if bodies { "bodies" } else { "heads" },
                    if all {
                        "all".to_owned()
                    } else {
                        limit.to_string()
                    },
                    t.ids.len(),
                    id_sum(&t.ids),
                    ms(m),
                    t.times.iter().map(|d| ms(*d)).collect::<Vec<_>>().join("/"),
                    load_average()
                );
            }
        }
    }
    for ((bodies, all), total) in totals {
        println!(
            "total\t{}\t{}\t\t\t{}",
            if bodies { "bodies" } else { "heads" },
            if all { "all" } else { "page" },
            ms(total)
        );
    }
    Ok(())
}
