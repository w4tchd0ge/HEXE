//! Store part of [`crate::oast::planted`]: the `planted` table (schema v3),
//! its caps and its reads, and the read of interactions for the Signals view.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension as _, Row, Transaction, TransactionBehavior};

use super::{
    decode_row, from_micros, lock, raw_row, run_blocking, to_micros, OastSeq, OastStore,
    StoreResult, StoredInteraction,
};
use crate::history::{HistoryId, ToolSource};
use crate::oast::planted::{PlantedTotals, Planting, MAX_LINKS, MAX_PER_PAYLOAD};
use crate::oast::PayloadId;

/// Schema v3. One row per payload and request; `path` has no query values.
pub(super) const MIGRATION: &str = "CREATE TABLE planted (
        seq         INTEGER PRIMARY KEY AUTOINCREMENT,
        payload_id  TEXT    NOT NULL,
        entry_id    INTEGER NOT NULL,
        source      TEXT    NOT NULL,
        method      TEXT    NOT NULL,
        host        TEXT    NOT NULL,
        path        TEXT    NOT NULL,
        at_us       INTEGER NOT NULL,
        start       INTEGER NOT NULL,
        len         INTEGER NOT NULL,
        refused     INTEGER NOT NULL DEFAULT 0,
        UNIQUE (payload_id, entry_id)
    );
    CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
    INSERT OR REPLACE INTO settings (key, value)
        VALUES ('planted.since', strftime('%s','now'));";

/// Unix seconds since when links are recorded (written by the migration).
const SINCE_KEY: &str = "planted.since";
/// How many links the caps dropped.
const DROPPED_KEY: &str = "planted.dropped";

/// How far past [`MAX_LINKS`] the table may grow before it is pruned (a prune
/// scans the table; one per batch would be slow).
const SLACK: usize = 2_000;

/// What [`OastStore::ends_per_payload`] read.
#[derive(Debug, Clone, Default)]
pub struct Ends {
    /// The interactions, in no particular order.
    pub rows: Vec<StoredInteraction>,
    /// Payloads with stored interactions that are not in `rows`: how many,
    /// and the read one they follow on.
    pub unread: HashMap<PayloadId, (OastSeq, usize)>,
    /// Interactions asked about that are not in `rows`, of any payload.
    pub hidden: usize,
}

impl OastStore {
    /// The first `first` and the newest `newest` interactions of every payload
    /// but the Scanner's own (or of `payload` alone, whoever made it), at most
    /// `limit` in all, without those of `except`. Each payload's
    /// first and last come before anyone's middle ones, so one that is called
    /// all the time does not push the others out.
    pub async fn ends_per_payload(
        &self,
        payload: Option<PayloadId>,
        except: Option<PayloadId>,
        first: usize,
        newest: usize,
        limit: usize,
    ) -> StoreResult<Ends> {
        let inner = std::sync::Arc::clone(&self.inner);
        run_blocking(move || {
            let int = |n: usize| i64::try_from(n).unwrap_or(i64::MAX);
            let conn = lock(&inner.conn);
            let of = match &payload {
                Some(_) => "FROM interactions WHERE payload_id = ?1 AND payload_id IS NOT ?2",
                // The GLOB is `signals::is_scan_note`.
                None => {
                    "FROM interactions WHERE ?1 IS NULL AND payload_id IS NOT ?2 \
                     AND payload_id NOT IN \
                     (SELECT id FROM payloads WHERE note GLOB 'Scan * · payload *')"
                }
            };
            let mut stmt = conn.prepare_cached(&format!(
                "WITH ranked AS (SELECT seq, \
                   ROW_NUMBER() OVER (PARTITION BY payload_id ORDER BY seq) AS up, \
                   COUNT(*) OVER (PARTITION BY payload_id) AS total \
                   {of}) \
                 SELECT i.seq, i.received_us, i.body, r.up, r.total \
                 FROM ranked r JOIN interactions i ON i.seq = r.seq \
                 WHERE r.up <= ?3 OR r.total - r.up < ?4 \
                 ORDER BY MIN(r.up, r.total - r.up + 1), r.seq DESC LIMIT ?5"
            ))?;
            let id = payload.as_ref().map(PayloadId::as_str);
            let not = except.as_ref().map(PayloadId::as_str);
            let caps = (int(first), int(newest), int(limit));
            let rows = stmt.query_map(params![id, not, caps.0, caps.1, caps.2], |r| {
                Ok((raw_row(r)?, r.get::<_, i64>(3)?, r.get::<_, i64>(4)?))
            })?;
            let mut read: HashMap<PayloadId, (i64, Vec<(i64, OastSeq)>)> = HashMap::new();
            let total: i64 =
                conn.query_row(&format!("SELECT COUNT(*) {of}"), params![id, not], |r| {
                    r.get(0)
                })?;
            let mut out = Ends::default();
            for row in rows {
                let (raw, up, total) = row?;
                if let Some(s) = decode_row(raw) {
                    let of = read
                        .entry(s.interaction.payload_id.clone())
                        .or_insert_with(|| (total, Vec::new()));
                    of.1.push((up, s.seq));
                    out.rows.push(s);
                }
            }
            for (id, (total, mut ranks)) in read {
                let unread = usize::try_from(total)
                    .unwrap_or(0)
                    .saturating_sub(ranks.len());
                if unread > 0 {
                    ranks.sort_unstable();
                    // The last of those that follow the first without a gap.
                    let after = ranks
                        .iter()
                        .zip(1..)
                        .take_while(|((up, _), n)| up == n)
                        .last()
                        .map_or(OastSeq(0), |((_, seq), _)| *seq);
                    out.unread.insert(id, (after, unread));
                }
            }
            out.hidden = usize::try_from(total)
                .unwrap_or(usize::MAX)
                .saturating_sub(out.rows.len());
            Ok(out)
        })
        .await
    }

    /// Records `rows` in one transaction (a link recorded before stays as it
    /// was), prunes what the caps say and adds what it dropped, and `lost`,
    /// to the dropped count.
    pub async fn record_plantings(&self, rows: Vec<Planting>, lost: u64) -> StoreResult<()> {
        self.record_plantings_capped(rows, lost, MAX_LINKS, SLACK)
            .await
    }

    /// [`Self::record_plantings`] with the project cap given (tests).
    pub(crate) async fn record_plantings_capped(
        &self,
        rows: Vec<Planting>,
        lost: u64,
        max: usize,
        slack: usize,
    ) -> StoreResult<()> {
        let inner = std::sync::Arc::clone(&self.inner);
        run_blocking(move || {
            let mut conn = lock(&inner.conn);
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            ensure_settings(&tx)?;
            let mut touched = HashSet::new();
            {
                let mut insert = tx.prepare_cached(
                    "INSERT OR IGNORE INTO planted \
                     (payload_id, entry_id, source, method, host, path, at_us, start, len, \
                      refused) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                )?;
                let mut known =
                    tx.prepare_cached("SELECT 1 FROM planted WHERE payload_id = ? LIMIT 1")?;
                for r in &rows {
                    // A probe counts only for a payload that was sent before.
                    if r.source == ToolSource::Scanner && !known.exists([r.payload.as_str()])? {
                        continue;
                    }
                    insert.execute(params![
                        r.payload.as_str(),
                        r.entry.0,
                        r.source.as_db(),
                        r.method,
                        r.host,
                        r.path,
                        to_micros(r.at),
                        i64::try_from(r.span.start).unwrap_or(i64::MAX),
                        i64::try_from(r.span.len()).unwrap_or(0),
                        r.refused,
                    ])?;
                    touched.insert(r.payload.as_str());
                }
            }
            let mut dropped = usize::try_from(lost).unwrap_or(usize::MAX);
            for id in touched {
                dropped = dropped.saturating_add(prune_payload(&tx, id)?);
            }
            dropped = dropped.saturating_add(prune_all(&tx, max, slack)?);
            if dropped > 0 {
                let before = number(&tx, DROPPED_KEY)?.unwrap_or(0);
                let now = before.saturating_add(u64::try_from(dropped).unwrap_or(u64::MAX));
                tx.execute(
                    "INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)",
                    params![DROPPED_KEY, now.to_string()],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
        .await
    }

    /// The requests `rows` were refused ([`Planting::refused`]).
    pub async fn refuse_plantings(&self, rows: Vec<HistoryId>) -> StoreResult<()> {
        let inner = std::sync::Arc::clone(&self.inner);
        run_blocking(move || {
            let mut conn = lock(&inner.conn);
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            {
                let mut mark =
                    tx.prepare_cached("UPDATE planted SET refused = 1 WHERE entry_id = ?")?;
                for row in rows {
                    mark.execute([row.0])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
        .await
    }

    /// The recorded links of every payload, oldest first per payload.
    pub async fn plantings(&self) -> StoreResult<HashMap<PayloadId, Vec<Planting>>> {
        let inner = std::sync::Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = lock(&inner.conn);
            let mut stmt = conn.prepare_cached(
                "SELECT payload_id, entry_id, source, method, host, path, at_us, start, len, \
                 refused FROM planted ORDER BY at_us, seq",
            )?;
            let rows = stmt.query_map([], planting_row)?;
            let mut out: HashMap<PayloadId, Vec<Planting>> = HashMap::new();
            for row in rows {
                if let Some(p) = row? {
                    out.entry(p.payload.clone()).or_default().push(p);
                }
            }
            Ok(out)
        })
        .await
    }

    /// What was dropped, and since when links are recorded.
    pub async fn planted_totals(&self) -> StoreResult<PlantedTotals> {
        let inner = std::sync::Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = lock(&inner.conn);
            ensure_settings(&conn)?;
            Ok(PlantedTotals {
                dropped: number(&conn, DROPPED_KEY)?.unwrap_or(0),
                since: number(&conn, SINCE_KEY)?
                    .and_then(|s| UNIX_EPOCH.checked_add(Duration::from_secs(s))),
            })
        })
        .await
    }
}

/// Creates the `settings` table if this database has none yet.
fn ensure_settings(conn: &Connection) -> StoreResult<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
    )?;
    Ok(())
}

/// The correlation ids of every recorded payload.
pub(super) fn correlations(conn: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT DISTINCT substr(id, 1, 20) FROM payloads")?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    rows.collect()
}

/// The number stored under `key`; anything else there counts as absent.
fn number(conn: &Connection, key: &str) -> rusqlite::Result<Option<u64>> {
    let value: Option<rusqlite::types::Value> = conn
        .query_row("SELECT value FROM settings WHERE key = ?", [key], |r| {
            r.get(0)
        })
        .optional()?;
    Ok(match value {
        Some(rusqlite::types::Value::Text(s)) => s.parse().ok(),
        _ => None,
    })
}

/// Keeps the newest [`MAX_PER_PAYLOAD`] links of one payload.
fn prune_payload(tx: &Transaction<'_>, id: &str) -> rusqlite::Result<usize> {
    tx.prepare_cached(
        "DELETE FROM planted WHERE payload_id = ?1 AND seq NOT IN \
         (SELECT seq FROM planted WHERE payload_id = ?1 ORDER BY seq DESC LIMIT ?2)",
    )?
    .execute(params![id, i64::try_from(MAX_PER_PAYLOAD).unwrap_or(64)])
}

/// Brings the table back to `max` links once it is `slack` over: the oldest
/// links of payloads that never called back go first.
fn prune_all(tx: &Transaction<'_>, max: usize, slack: usize) -> rusqlite::Result<usize> {
    let count: i64 = tx.query_row("SELECT COUNT(*) FROM planted", [], |r| r.get(0))?;
    let count = usize::try_from(count).unwrap_or(0);
    if count <= max.saturating_add(slack) {
        return Ok(0);
    }
    tx.execute(
        "DELETE FROM planted WHERE seq IN (SELECT p.seq FROM planted p \
         ORDER BY EXISTS (SELECT 1 FROM interactions i WHERE i.payload_id = p.payload_id), \
         p.seq LIMIT ?)",
        [i64::try_from(count - max).unwrap_or(i64::MAX)],
    )
}

/// One link; a row that does not decode is left out, never guessed at.
fn planting_row(r: &Row<'_>) -> rusqlite::Result<Option<Planting>> {
    let id: String = r.get(0)?;
    let Ok(payload) = PayloadId::parse(&id) else {
        return Ok(None);
    };
    let start = usize::try_from(r.get::<_, i64>(7)?).unwrap_or(0);
    let len = usize::try_from(r.get::<_, i64>(8)?).unwrap_or(0);
    Ok(Some(Planting {
        payload,
        entry: HistoryId(r.get(1)?),
        source: ToolSource::from_db(&r.get::<_, String>(2)?),
        method: r.get(3)?,
        host: r.get(4)?,
        path: r.get(5)?,
        at: from_micros(r.get(6)?),
        span: start..start.saturating_add(len),
        refused: r.get(9)?,
    }))
}
