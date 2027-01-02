//! The tags of exchanges (TAGS, `docs/ux/proxy-history.md` §20): the user's
//! names for history rows, set in two seconds and found again an hour later.
//!
//! Two side tables beside `entries`: `tags` holds each name once with the
//! time it was last used (the project's list of names, the Map's included,
//! which is what a tag field suggests from), `entry_tags` says which rows
//! carry it. They have no schema version of their own, as `rewrites` has
//! none: a build from before them opens the project and never looks at
//! them, and a row deleted there takes its links along (foreign keys are
//! on). The bytes of a message are never touched.
//!
//! A name outlives its last row, so it is still suggested; beyond
//! [`MAX_NAMES`] the longest unused names without a row make room.
//!
//! The grammar is [`crate::tag`]'s, shared with the tags of Map entities.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::SystemTime;

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};

use super::query::HistoryQuery;
use super::store::{from_micros, lock, run_blocking, to_micros, Inner};
use super::{HistoryError, HistoryEvent, HistoryId, HistoryResult, HistoryStore};
use crate::tag::{normalise, TagError};

/// Most tags one exchange carries.
pub const MAX_PER_ENTRY: usize = 32;

/// Most different names a project keeps.
pub const MAX_NAMES: usize = 4096;

/// Most rows one [`HistoryEvent::Tagged`] names; past it the listener
/// reads what it shows again.
pub const EVENT_ROWS: usize = 1024;

/// The two tables, created on open when missing (no version step).
pub(crate) const TAGS: &str = "CREATE TABLE IF NOT EXISTS tags (
        id      INTEGER PRIMARY KEY,
        name    TEXT NOT NULL UNIQUE,
        used_us INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS entry_tags (
        entry_id INTEGER NOT NULL REFERENCES entries(id) ON DELETE CASCADE,
        tag_id   INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
        PRIMARY KEY (entry_id, tag_id)
    ) WITHOUT ROWID;
    CREATE INDEX IF NOT EXISTS entry_tags_tag ON entry_tags(tag_id);";

/// SQL: the names of row `e`, one per line (no name holds a line break);
/// NULL without any.
pub(crate) const ROW_TAGS: &str = "(SELECT group_concat(t.name, char(10)) FROM entry_tags x \
     JOIN tags t ON t.id = x.tag_id WHERE x.entry_id = e.id)";

/// The names in a [`ROW_TAGS`] value, sorted.
pub(crate) fn parse_row_tags(text: Option<&str>) -> Vec<String> {
    let mut tags: Vec<String> = text
        .unwrap_or_default()
        .split('\n')
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .collect();
    tags.sort_unstable();
    tags
}

/// One name of the project's list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagName {
    /// The tag.
    pub name: String,
    /// When it was last set.
    pub used: SystemTime,
    /// Exchanges that carry it.
    pub rows: u64,
}

/// A row and the tags it carries now.
pub type RowTags = (HistoryId, Vec<String>);

impl From<TagError> for HistoryError {
    fn from(e: TagError) -> Self {
        Self::Tag(e)
    }
}

impl HistoryStore {
    /// Adds `names` (as typed) to every row of `ids`, all or none. A row
    /// that has one already keeps it; one that is gone is skipped. Returns
    /// the rows with their tags now.
    pub async fn tag(
        &self,
        ids: Vec<HistoryId>,
        names: Vec<String>,
    ) -> HistoryResult<Vec<RowTags>> {
        let names: Vec<String> = names
            .iter()
            .map(|n| normalise(n))
            .collect::<Result<_, _>>()?;
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let rows = write(&inner, |tx| {
                for name in &names {
                    let tag = use_name(tx, name)?;
                    let mut add = tx.prepare_cached(
                        "INSERT OR IGNORE INTO entry_tags (entry_id, tag_id) \
                         SELECT id, ?2 FROM entries WHERE id = ?1",
                    )?;
                    for id in &ids {
                        add.execute(params![id.0, tag])?;
                    }
                }
                let rows = tags_of(tx, &ids)?;
                if rows.iter().any(|(_, t)| t.len() > MAX_PER_ENTRY) {
                    return Err(TagError::EntryFull.into());
                }
                Ok(rows)
            })?;
            announce(&inner, &rows);
            Ok(rows)
        })
        .await
    }

    /// Takes `name` (as stored) off every row of `ids`; the name stays in
    /// the list. Returns the rows with their tags now.
    pub async fn untag(&self, ids: Vec<HistoryId>, name: String) -> HistoryResult<Vec<RowTags>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let rows = write(&inner, |tx| {
                let mut del = tx.prepare_cached(
                    "DELETE FROM entry_tags WHERE entry_id = ? \
                     AND tag_id = (SELECT id FROM tags WHERE name = ?)",
                )?;
                for id in &ids {
                    del.execute(params![id.0, name])?;
                }
                tags_of(tx, &ids)
            })?;
            announce(&inner, &rows);
            Ok(rows)
        })
        .await
    }

    /// The tags of those rows of `ids` that exist.
    pub async fn tags_of(&self, ids: Vec<HistoryId>) -> HistoryResult<Vec<RowTags>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || tags_of(&inner.read(), &ids)).await
    }

    /// Every name of the project, the most recently used first.
    pub async fn tag_names(&self) -> HistoryResult<Vec<TagName>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = inner.read();
            let mut stmt = conn.prepare_cached(
                "SELECT t.name, t.used_us, \
                 (SELECT count(*) FROM entry_tags x WHERE x.tag_id = t.id) \
                 FROM tags t ORDER BY t.used_us DESC, t.name",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(TagName {
                    name: r.get(0)?,
                    used: from_micros(r.get(1)?),
                    rows: u64::try_from(r.get::<_, i64>(2)?).unwrap_or(0),
                })
            })?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
        .await
    }

    /// Puts `name` (as typed) at the top of the list without tagging a row:
    /// it was set on a Map entity.
    pub async fn use_tag_name(&self, name: String) -> HistoryResult<()> {
        let name = normalise(&name)?;
        let inner = Arc::clone(&self.inner);
        run_blocking(move || write(&inner, |tx| use_name(tx, &name).map(drop))).await
    }

    /// Renames `from` (as stored) to `to` (as typed) on every row; where
    /// `to` exists the two become one. Returns how many rows carried `from`.
    pub async fn rename_tag(&self, from: String, to: String) -> HistoryResult<usize> {
        let to = normalise(&to)?;
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let ids = write(&inner, |tx| {
                let ids = rows_with(tx, &from)?;
                if from == to {
                    return Ok(ids);
                }
                let Some(old) = id_of(tx, &from)? else {
                    return Ok(ids);
                };
                if let Some(new) = id_of(tx, &to)? {
                    tx.execute(
                        "INSERT OR IGNORE INTO entry_tags (entry_id, tag_id) \
                         SELECT entry_id, ? FROM entry_tags WHERE tag_id = ?",
                        params![new, old],
                    )?;
                    tx.execute("DELETE FROM tags WHERE id = ?", [old])?;
                } else {
                    tx.execute("UPDATE tags SET name = ? WHERE id = ?", params![to, old])?;
                }
                Ok(ids)
            })?;
            announce_ids(&inner, &ids)?;
            Ok(ids.len())
        })
        .await
    }

    /// Takes `name` (as stored) off every row and out of the list. The rows
    /// stay. Returns how many carried it.
    pub async fn delete_tag(&self, name: String) -> HistoryResult<usize> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let ids = write(&inner, |tx| {
                let ids = rows_with(tx, &name)?;
                tx.execute("DELETE FROM tags WHERE name = ?", [&name])?;
                Ok(ids)
            })?;
            announce_ids(&inner, &ids)?;
            Ok(ids.len())
        })
        .await
    }
}

/// Runs `work` in one write transaction; an error leaves nothing changed.
fn write<T>(inner: &Inner, work: impl FnOnce(&Connection) -> HistoryResult<T>) -> HistoryResult<T> {
    let mut conn = lock(&inner.writer);
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let out = work(&tx)?;
    tx.commit()?;
    Ok(out)
}

/// The id of `name`, made if new, marked as used now.
fn use_name(tx: &Connection, name: &str) -> HistoryResult<i64> {
    // Always after the last one, so two in one microsecond keep their order.
    let last: Option<i64> = tx.query_row("SELECT max(used_us) FROM tags", [], |r| r.get(0))?;
    let now = to_micros(SystemTime::now()).max(last.map_or(i64::MIN, |l| l.saturating_add(1)));
    if let Some(id) = id_of(tx, name)? {
        tx.execute("UPDATE tags SET used_us = ? WHERE id = ?", [now, id])?;
        return Ok(id);
    }
    let n: i64 = tx.query_row("SELECT count(*) FROM tags", [], |r| r.get(0))?;
    if usize::try_from(n).unwrap_or(usize::MAX) >= MAX_NAMES {
        let freed = tx.execute(
            "DELETE FROM tags WHERE id = (SELECT t.id FROM tags t WHERE NOT EXISTS \
             (SELECT 1 FROM entry_tags x WHERE x.tag_id = t.id) ORDER BY t.used_us LIMIT 1)",
            [],
        )?;
        if freed == 0 {
            return Err(TagError::TooMany.into());
        }
    }
    tx.execute(
        "INSERT INTO tags (name, used_us) VALUES (?, ?)",
        params![name, now],
    )?;
    Ok(tx.last_insert_rowid())
}

fn id_of(tx: &Connection, name: &str) -> HistoryResult<Option<i64>> {
    Ok(tx
        .prepare_cached("SELECT id FROM tags WHERE name = ?")?
        .query_row([name], |r| r.get(0))
        .optional()?)
}

fn rows_with(tx: &Connection, name: &str) -> HistoryResult<Vec<HistoryId>> {
    let mut stmt = tx.prepare_cached(
        "SELECT entry_id FROM entry_tags WHERE tag_id = (SELECT id FROM tags WHERE name = ?)",
    )?;
    let rows = stmt.query_map([name], |r| r.get(0).map(HistoryId))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn tags_of(conn: &Connection, ids: &[HistoryId]) -> HistoryResult<Vec<RowTags>> {
    let mut stmt =
        conn.prepare_cached(&format!("SELECT {ROW_TAGS} FROM entries e WHERE e.id = ?"))?;
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        let row = stmt
            .query_row([id.0], |r| r.get::<_, Option<String>>(0))
            .optional()?;
        if let Some(text) = row {
            out.push((*id, parse_row_tags(text.as_deref())));
        }
    }
    Ok(out)
}

fn announce(inner: &Inner, rows: &[RowTags]) {
    if rows.is_empty() {
        return;
    }
    let listed = rows.len() <= EVENT_ROWS;
    inner.notify(HistoryEvent::Tagged(if listed {
        rows.to_vec()
    } else {
        Vec::new()
    }));
}

/// [`announce`] for rows whose tags were not read.
fn announce_ids(inner: &Inner, ids: &[HistoryId]) -> HistoryResult<()> {
    if ids.is_empty() {
        return Ok(());
    }
    if ids.len() > EVENT_ROWS {
        inner.notify(HistoryEvent::Tagged(Vec::new()));
        return Ok(());
    }
    let rows = tags_of(&inner.read(), ids)?;
    announce(inner, &rows);
    Ok(())
}

/// Rows per tag among those matching `q` (with ids in `window`, the
/// in-memory pass's batch), added to `into`. It starts from the tagged
/// rows, so a history of 100 000 rows with ten tagged costs ten lookups.
pub(crate) fn count_tags(
    conn: &Connection,
    q: &HistoryQuery,
    window: Option<(i64, i64)>,
    into: &mut BTreeMap<String, u64>,
) -> HistoryResult<()> {
    let filter = q.compile_filter_window(window);
    let sql = format!(
        "SELECT t.name, count(*) FROM entry_tags x CROSS JOIN entries e ON e.id = x.entry_id \
         CROSS JOIN tags t ON t.id = x.tag_id{} GROUP BY t.id",
        filter.where_sql
    );
    let mut stmt = conn.prepare_cached(&sql)?;
    let mut rows = stmt.query(rusqlite::params_from_iter(filter.params))?;
    while let Some(r) = rows.next()? {
        let n = u64::try_from(r.get::<_, i64>(1)?).unwrap_or(0);
        *into.entry(r.get(0)?).or_default() += n;
    }
    Ok(())
}

/// True once any row is tagged (a pass over none is skipped).
pub(crate) fn any_tagged(conn: &Connection) -> HistoryResult<bool> {
    Ok(conn.query_row("SELECT EXISTS (SELECT 1 FROM entry_tags)", [], |r| r.get(0))?)
}

#[cfg(test)]
#[path = "tests/tags.rs"]
mod tests;
