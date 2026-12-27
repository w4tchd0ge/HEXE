//! Store part of [`crate::oast::responses`]: the `responses` table (schema
//! v4), one row per link that has or had a response of its own.
//!
//! The rows are read once, when the store opens, into the
//! [`ResponseBook`](crate::oast::responses::ResponseBook) and written from it.
//! They come from a project folder that somebody else may have made: a row
//! that does not hold a valid response is left out.

use std::sync::Arc;

use rusqlite::{params, Connection, TransactionBehavior};

use super::{from_micros, lock, run_blocking, to_micros, OastStore, StoreResult};
use crate::oast::responses::{fingerprint, LinkResponse, Row, MAX_LINKS};
use crate::oast::PayloadId;

/// Schema v4. `wanted` and `confirmed` are a rule's `response` as JSON
/// (`NULL`: the default response).
pub(super) const MIGRATION: &str = "CREATE TABLE responses (
        payload_id  TEXT    PRIMARY KEY,
        wanted      TEXT,
        confirmed   TEXT,
        version     INTEGER NOT NULL,
        since_us    INTEGER
    );";

/// Longest `wanted` or `confirmed` read: a body of 1 MiB and 32 headers.
const MAX_JSON: usize = 2 << 20;
/// Most bytes read in all.
const MAX_BYTES: usize = 64 << 20;

/// The stored rows.
pub(super) fn rows(conn: &Connection) -> rusqlite::Result<Vec<Row>> {
    let mut stmt = conn.prepare(
        "SELECT payload_id, wanted, confirmed, version, since_us FROM responses \
         WHERE length(coalesce(wanted, '')) <= ?1 AND length(coalesce(confirmed, '')) <= ?1 \
         ORDER BY rowid DESC LIMIT ?2",
    )?;
    let int = |n: usize| i64::try_from(n).unwrap_or(i64::MAX);
    let rows = stmt.query_map(params![int(MAX_JSON), int(MAX_LINKS)], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, Option<i64>>(4)?,
        ))
    })?;
    let mut out = Vec::new();
    let (mut bytes, mut bad) = (0usize, 0usize);
    for row in rows {
        let Ok((id, wanted, confirmed, version, since)) = row else {
            bad += 1;
            continue;
        };
        bytes = [&wanted, &confirmed]
            .into_iter()
            .flatten()
            .fold(bytes, |n, json| n.saturating_add(json.len()));
        if bytes > MAX_BYTES {
            tracing::warn!(target: "hexe::oast", "more saved responses than hexe reads; the oldest are left out");
            break;
        }
        let row = PayloadId::parse(&id).ok().and_then(|id| {
            Some(Row {
                id,
                wanted: response(wanted)?,
                confirmed: response(confirmed)?,
                version: u64::try_from(version).ok()?,
                since: since.map(from_micros),
                vouched: false,
            })
        });
        match row {
            Some(row) => out.push(row),
            None => bad += 1,
        }
    }
    if bad > 0 {
        tracing::warn!(target: "hexe::oast", bad, "saved responses that are not valid left out");
    }
    Ok(out)
}

/// `None`: not a valid response. `Some(None)`: the default one.
fn response(json: Option<String>) -> Option<Option<Arc<LinkResponse>>> {
    match json {
        None => Some(None),
        Some(json) => serde_json::from_str(&json).ok().map(|r| Some(Arc::new(r))),
    }
}

impl OastStore {
    /// Writes what changed in the book to the project. A failure is logged
    /// and shown ([`ResponsesView::unsaved`](crate::oast::responses::ResponsesView));
    /// the next write tries again.
    pub async fn write_responses(&self) {
        let book = self.responses();
        let _turn = book.writing.lock().await;
        let rows = book.take_dirty();
        if rows.is_empty() {
            return;
        }
        let ids: Vec<PayloadId> = rows.iter().map(|(id, _)| id.clone()).collect();
        let saved = book.saved();
        let inner = Arc::clone(&self.inner);
        let result = run_blocking(move || {
            write(&mut lock(&inner.conn), &rows)?;
            let prints: Vec<(PayloadId, String)> = rows
                .into_iter()
                .filter_map(|(id, row)| {
                    let row = row.filter(|r| r.vouched)?;
                    let print = fingerprint(&id, row.wanted.as_deref());
                    Some((id, print))
                })
                .collect();
            if let Some(saved) = saved.filter(|_| !prints.is_empty()) {
                saved(&prints);
            }
            Ok(())
        })
        .await;
        if let Err(e) = &result {
            tracing::error!(target: "hexe::oast", error = %e, "responses not saved in the project");
        }
        book.written(ids, result.is_ok());
    }
}

fn write(conn: &mut Connection, rows: &[(PayloadId, Option<Row>)]) -> StoreResult<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let json = |r: &Option<Arc<LinkResponse>>| {
        r.as_deref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| super::OastStoreError::Db(format!("encoding a response: {e}")))
    };
    for (id, row) in rows {
        match row {
            Some(row) => tx.execute(
                "INSERT OR REPLACE INTO responses \
                 (payload_id, wanted, confirmed, version, since_us) VALUES (?, ?, ?, ?, ?)",
                params![
                    id.as_str(),
                    json(&row.wanted)?,
                    json(&row.confirmed)?,
                    i64::try_from(row.version).unwrap_or(i64::MAX),
                    row.since.map(to_micros),
                ],
            )?,
            None => tx.execute("DELETE FROM responses WHERE payload_id = ?", [id.as_str()])?,
        };
    }
    tx.commit()?;
    Ok(())
}
