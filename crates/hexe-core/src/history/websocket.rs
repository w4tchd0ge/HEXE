//! WebSocket history (B5): the messages of every recorded WebSocket
//! connection, linked to the row of its upgrade request.
//!
//! Two tables (schema v2): `ws_connections` (one row per upgrade row:
//! URL, open/close times, how many messages are kept and how many were
//! dropped for the per-connection cap) and `websocket` (one row per
//! message: direction, time, opcode, lengths, the raw frames as relayed,
//! the decoded payload, the original payload of an edited message, and
//! flags). Deleting the upgrade row deletes its connection and messages
//! (foreign keys cascade). [`StoreOptions::ws_max_messages`] bounds a
//! connection: inserting past it deletes the oldest messages and adds them
//! to the connection's `dropped` count.
//!
//! [`StoreOptions::ws_max_messages`]: super::StoreOptions::ws_max_messages

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use std::time::SystemTime;

use bytes::Bytes;
use rusqlite::types::Value;
use rusqlite::{params, params_from_iter, Row, TransactionBehavior};

use super::schema::ICONTAINS;
use super::store::{from_micros, lock, run_blocking, to_micros, Inner};
use super::{HistoryEvent, HistoryId, HistoryResult, HistoryStore};
use crate::websocket::{Opcode, WsDirection, WsMessage};

/// Id of one stored WebSocket message (never reused).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WsMessageId(pub i64);

impl fmt::Display for WsMessageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}", self.0)
    }
}

/// One message without its bytes: what the WebSockets table shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WsSummary {
    /// Message id.
    pub id: WsMessageId,
    /// The upgrade request's history row (the connection).
    pub entry: HistoryId,
    /// Per-connection sequence number.
    pub seq: u64,
    /// Which way it went.
    pub direction: WsDirection,
    /// When it was relayed.
    pub time: SystemTime,
    /// First frame's opcode.
    pub opcode: Opcode,
    /// Payload length (decoded when compressed; the wire length when the
    /// message was truncated).
    pub length: u64,
    /// Payload bytes on the wire.
    pub wire_len: u64,
    /// The connection's `ws://` / `wss://` URL.
    pub url: String,
    /// Sent compressed (`permessage-deflate`).
    pub compressed: bool,
    /// The stored payload is decompressed.
    pub decoded: bool,
    /// Only the first part was stored.
    pub truncated: bool,
    /// Edited in the intercept queue.
    pub edited: bool,
    /// Dropped in the intercept queue.
    pub dropped: bool,
    /// Protocol or decode notes.
    pub note: Option<String>,
}

/// A message with its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WsRecord {
    /// The metadata.
    pub summary: WsSummary,
    /// Frames as relayed.
    pub raw: Bytes,
    /// The application data (decoded view).
    pub payload: Bytes,
    /// The payload before an intercept edit.
    pub original: Option<Bytes>,
}

/// One recorded connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WsConnection {
    /// The upgrade request's row.
    pub entry: HistoryId,
    /// `ws://` / `wss://` URL.
    pub url: String,
    /// First message stored.
    pub opened: SystemTime,
    /// When the relay ended, if it has.
    pub closed: Option<SystemTime>,
    /// Why it ended abnormally.
    pub error: Option<String>,
    /// Messages stored now.
    pub kept: u64,
    /// Messages deleted for the per-connection cap.
    pub dropped: u64,
}

/// Which opcodes a query keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WsKinds {
    /// Everything.
    #[default]
    All,
    /// Text and binary messages (and orphan continuations).
    Data,
    /// Close, ping, pong.
    Control,
}

/// A WebSocket history query: newest first, keyset-paged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WsQuery {
    /// Only this direction.
    pub direction: Option<WsDirection>,
    /// Only these opcodes.
    pub kinds: WsKinds,
    /// Only this connection.
    pub entry: Option<HistoryId>,
    /// ASCII case-insensitive substring of the payload or URL.
    pub text: Option<String>,
    /// Only edited or dropped messages.
    pub edited_only: bool,
    /// Only ids below this one (the next page).
    pub before: Option<WsMessageId>,
    /// Most rows returned.
    pub limit: usize,
}

impl Default for WsQuery {
    fn default() -> Self {
        Self {
            direction: None,
            kinds: WsKinds::All,
            entry: None,
            text: None,
            edited_only: false,
            before: None,
            limit: 1000,
        }
    }
}

impl WsQuery {
    /// `WHERE …` (possibly empty) and its parameters, without paging.
    fn filter(&self) -> (String, Vec<Value>) {
        let mut clauses: Vec<String> = Vec::new();
        let mut params: Vec<Value> = Vec::new();
        if let Some(d) = self.direction {
            clauses.push("w.direction = ?".into());
            params.push(Value::Text(d.as_str().into()));
        }
        match self.kinds {
            WsKinds::All => {}
            WsKinds::Data => clauses.push("w.opcode < 8".into()),
            WsKinds::Control => clauses.push("w.opcode >= 8".into()),
        }
        if let Some(e) = self.entry {
            clauses.push("w.entry_id = ?".into());
            params.push(Value::Integer(e.0));
        }
        if let Some(t) = self.text.as_ref().filter(|t| !t.is_empty()) {
            clauses.push(format!(
                "({ICONTAINS}(w.payload, ?) OR {ICONTAINS}(c.url, ?))"
            ));
            params.push(Value::Blob(t.as_bytes().to_vec()));
            params.push(Value::Blob(t.as_bytes().to_vec()));
        }
        if self.edited_only {
            clauses.push("(w.edited OR w.dropped)".into());
        }
        let sql = if clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", clauses.join(" AND "))
        };
        (sql, params)
    }
}

/// Columns of a [`WsSummary`], in [`summary_from_row`] order.
const COLS: &str = "w.id, w.entry_id, w.seq, w.direction, w.time_us, w.opcode, w.length, \
     w.wire_len, c.url, w.compressed, w.decoded, w.truncated, w.edited, w.dropped, w.note";
const COL_COUNT: usize = 15;
const FROM: &str = "FROM websocket w JOIN ws_connections c ON c.entry_id = w.entry_id";

fn summary_from_row(r: &Row<'_>) -> rusqlite::Result<WsSummary> {
    let u =
        |i: usize| -> rusqlite::Result<u64> { Ok(u64::try_from(r.get::<_, i64>(i)?).unwrap_or(0)) };
    let direction: String = r.get(3)?;
    let opcode: i64 = r.get(5)?;
    Ok(WsSummary {
        id: WsMessageId(r.get(0)?),
        entry: HistoryId(r.get(1)?),
        seq: u(2)?,
        direction: WsDirection::from_db(&direction).unwrap_or(WsDirection::ToServer),
        time: from_micros(r.get(4)?),
        opcode: Opcode::from_u8(u8::try_from(opcode).unwrap_or(0x0f)),
        length: u(6)?,
        wire_len: u(7)?,
        url: r.get(8)?,
        compressed: r.get(9)?,
        decoded: r.get(10)?,
        truncated: r.get(11)?,
        edited: r.get(12)?,
        dropped: r.get(13)?,
        note: r.get(14)?,
    })
}

/// A message to store, with the row of its upgrade request.
#[derive(Debug, Clone)]
pub struct NewWsMessage {
    /// The upgrade request's row.
    pub entry: HistoryId,
    /// The connection URL (stored once per connection).
    pub url: String,
    /// The message.
    pub message: WsMessage,
}

/// Display length of a message: the payload's, or the wire length when
/// only part of it was kept.
fn length_of(m: &WsMessage) -> u64 {
    if m.truncated {
        m.wire_len.max(m.payload.len() as u64)
    } else {
        m.payload.len() as u64
    }
}

fn i64_of(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

impl HistoryStore {
    /// Stores messages in one transaction and announces each as
    /// [`HistoryEvent::WsAdded`]. Messages whose upgrade row no longer
    /// exists (deleted while the connection was open) are skipped. Returns
    /// the stored summaries in input order.
    pub async fn ws_insert(&self, rows: Vec<NewWsMessage>) -> HistoryResult<Vec<WsSummary>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || ws_insert(&inner, rows)).await
    }

    /// Marks a connection closed.
    pub async fn ws_closed(
        &self,
        entry: HistoryId,
        at: SystemTime,
        error: Option<String>,
    ) -> HistoryResult<()> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = lock(&inner.writer);
            conn.execute(
                "UPDATE ws_connections SET closed_us = ?, error = ? WHERE entry_id = ?",
                params![to_micros(at), error, entry.0],
            )?;
            Ok(())
        })
        .await
    }

    /// Messages matching `query`, newest first.
    pub async fn ws_query(&self, query: WsQuery) -> HistoryResult<Vec<WsSummary>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let (where_sql, mut params) = query.filter();
            let mut sql = format!("SELECT {COLS} {FROM}{where_sql}");
            if let Some(b) = query.before {
                sql.push_str(if where_sql.is_empty() {
                    " WHERE w.id < ?"
                } else {
                    " AND w.id < ?"
                });
                params.push(Value::Integer(b.0));
            }
            sql.push_str(" ORDER BY w.id DESC LIMIT ?");
            params.push(Value::Integer(
                i64::try_from(query.limit).unwrap_or(i64::MAX),
            ));
            let conn = inner.read();
            let mut stmt = conn.prepare_cached(&sql)?;
            let rows = stmt.query_map(params_from_iter(params), summary_from_row)?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .await
    }

    /// Number of messages matching `query`'s filters.
    pub async fn ws_count(&self, query: WsQuery) -> HistoryResult<u64> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let (where_sql, params) = query.filter();
            let sql = format!("SELECT count(*) {FROM}{where_sql}");
            let conn = inner.read();
            let n: i64 = conn
                .prepare_cached(&sql)?
                .query_row(params_from_iter(params), |r| r.get(0))?;
            Ok(u64::try_from(n).unwrap_or(0))
        })
        .await
    }

    /// One message with its bytes.
    pub async fn ws_get(&self, id: WsMessageId) -> HistoryResult<Option<WsRecord>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let sql = format!("SELECT {COLS}, w.raw, w.payload, w.original {FROM} WHERE w.id = ?");
            let conn = inner.read();
            let mut stmt = conn.prepare_cached(&sql)?;
            let mut rows = stmt.query([id.0])?;
            let Some(row) = rows.next()? else {
                return Ok(None);
            };
            let summary = summary_from_row(row)?;
            let raw: Vec<u8> = row.get(COL_COUNT)?;
            let payload: Vec<u8> = row.get(COL_COUNT + 1)?;
            let original: Option<Vec<u8>> = row.get(COL_COUNT + 2)?;
            Ok(Some(WsRecord {
                summary,
                raw: Bytes::from(raw),
                payload: Bytes::from(payload),
                original: original.map(Bytes::from),
            }))
        })
        .await
    }

    /// The connection recorded for upgrade row `entry`.
    pub async fn ws_connection(&self, entry: HistoryId) -> HistoryResult<Option<WsConnection>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = inner.read();
            let mut stmt = conn.prepare_cached(
                "SELECT entry_id, url, opened_us, closed_us, error, kept, dropped \
                 FROM ws_connections WHERE entry_id = ?",
            )?;
            let mut rows = stmt.query([entry.0])?;
            let Some(r) = rows.next()? else {
                return Ok(None);
            };
            let u = |i: usize| -> rusqlite::Result<u64> {
                Ok(u64::try_from(r.get::<_, i64>(i)?).unwrap_or(0))
            };
            Ok(Some(WsConnection {
                entry: HistoryId(r.get(0)?),
                url: r.get(1)?,
                opened: from_micros(r.get(2)?),
                closed: r.get::<_, Option<i64>>(3)?.map(from_micros),
                error: r.get(4)?,
                kept: u(5)?,
                dropped: u(6)?,
            }))
        })
        .await
    }
}

fn ws_insert(inner: &Inner, rows: Vec<NewWsMessage>) -> HistoryResult<Vec<WsSummary>> {
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let cap = i64::try_from(inner.options.ws_max_messages.max(1)).unwrap_or(i64::MAX);
    let mut summaries = Vec::with_capacity(rows.len());
    {
        let mut conn = lock(&inner.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            let mut exists = tx.prepare_cached("SELECT 1 FROM entries WHERE id = ?")?;
            let mut open = tx.prepare_cached(
                "INSERT OR IGNORE INTO ws_connections (entry_id, url, opened_us) VALUES (?, ?, ?)",
            )?;
            let mut ins = tx.prepare_cached(
                "INSERT INTO websocket (entry_id, seq, direction, time_us, opcode, length, \
                 wire_len, raw, payload, original, compressed, decoded, truncated, edited, \
                 dropped, note) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )?;
            let mut known: BTreeMap<i64, bool> = BTreeMap::new();
            let mut added: BTreeMap<i64, i64> = BTreeMap::new();
            for row in rows {
                let entry = row.entry.0;
                let present = match known.get(&entry) {
                    Some(p) => *p,
                    None => {
                        let p = exists.exists([entry])?;
                        known.insert(entry, p);
                        p
                    }
                };
                if !present {
                    continue;
                }
                let m = &row.message;
                open.execute(params![entry, row.url, to_micros(m.time)])?;
                let length = length_of(m);
                ins.execute(params![
                    entry,
                    i64_of(m.seq),
                    m.direction.as_str(),
                    to_micros(m.time),
                    i64::from(m.opcode.as_u8()),
                    i64_of(length),
                    i64_of(m.wire_len),
                    &m.raw[..],
                    &m.payload[..],
                    m.original.as_deref(),
                    m.compressed,
                    m.decoded,
                    m.truncated,
                    m.edited,
                    m.dropped,
                    m.note,
                ])?;
                *added.entry(entry).or_default() += 1;
                summaries.push(WsSummary {
                    id: WsMessageId(tx.last_insert_rowid()),
                    entry: row.entry,
                    seq: m.seq,
                    direction: m.direction,
                    time: m.time,
                    opcode: m.opcode,
                    length,
                    wire_len: m.wire_len,
                    url: row.url,
                    compressed: m.compressed,
                    decoded: m.decoded,
                    truncated: m.truncated,
                    edited: m.edited,
                    dropped: m.dropped,
                    note: m.note.clone(),
                });
            }
            let mut bump = tx.prepare_cached(
                "UPDATE ws_connections SET kept = kept + ? WHERE entry_id = ? RETURNING kept",
            )?;
            let mut trim = tx.prepare_cached(
                "DELETE FROM websocket WHERE entry_id = ?1 AND id <= \
                 (SELECT id FROM websocket WHERE entry_id = ?1 ORDER BY id DESC \
                  LIMIT 1 OFFSET ?2)",
            )?;
            let mut count = tx.prepare_cached(
                "UPDATE ws_connections SET kept = kept - ?1, dropped = dropped + ?1 \
                 WHERE entry_id = ?2",
            )?;
            for (entry, n) in added {
                let kept: i64 = bump.query_row(params![n, entry], |r| r.get(0))?;
                if kept > cap {
                    let gone = trim.execute(params![entry, cap])?;
                    count.execute(params![i64::try_from(gone).unwrap_or(0), entry])?;
                }
            }
        }
        tx.commit()?;
    }
    // Rows trimmed in this same batch are announced anyway; a view that
    // loads one finds it gone, as after a delete.
    for s in &summaries {
        inner.notify(HistoryEvent::WsAdded(Box::new(s.clone())));
    }
    Ok(summaries)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::history::{NewEntry, StoreOptions};
    use crate::net::{Scheme, Target};
    use crate::proxy::ExchangeId;
    use crate::websocket::WsCharge;

    fn upgrade_entry() -> NewEntry {
        NewEntry::new(
            crate::history::ToolSource::Proxy,
            Target::new(Scheme::Http, "example.com", 80),
            crate::http::HttpMessage::request(
                b"GET /ws HTTP/1.1\r\nUpgrade: websocket\r\n\r\n".to_vec(),
            ),
            None,
        )
    }

    fn msg(seq: u64, dir: WsDirection, payload: &str) -> WsMessage {
        WsMessage {
            exchange: ExchangeId(1),
            seq,
            direction: dir,
            time: SystemTime::now(),
            opcode: Opcode::Text,
            wire_len: payload.len() as u64,
            raw: Bytes::from(crate::websocket::frame::encode_frame(
                true,
                0,
                Opcode::Text,
                None,
                payload.as_bytes(),
            )),
            payload: Bytes::from(payload.to_owned()),
            compressed: false,
            decoded: false,
            truncated: false,
            edited: false,
            dropped: false,
            original: None,
            note: None,
            charge: WsCharge::none(),
        }
    }

    #[tokio::test]
    async fn insert_query_get_cap_and_cascade() {
        let store = HistoryStore::open_in_memory(StoreOptions {
            ws_max_messages: 3,
            ..StoreOptions::default()
        })
        .await
        .unwrap();
        let mut events = store.subscribe();
        let entry = store.insert(vec![upgrade_entry()]).await.unwrap()[0].id;
        let rows = (0..5)
            .map(|i| NewWsMessage {
                entry,
                url: "ws://example.com/ws".into(),
                message: msg(
                    i,
                    if i % 2 == 0 {
                        WsDirection::ToServer
                    } else {
                        WsDirection::ToClient
                    },
                    &format!("hello {i}"),
                ),
            })
            .collect();
        let stored = store.ws_insert(rows).await.unwrap();
        assert_eq!(stored.len(), 5);
        let all = store.ws_query(WsQuery::default()).await.unwrap();
        assert_eq!(
            all.iter().map(|s| s.seq).collect::<Vec<_>>(),
            vec![4, 3, 2],
            "oldest dropped, newest first"
        );
        let c = store.ws_connection(entry).await.unwrap().unwrap();
        assert_eq!((c.kept, c.dropped), (3, 2));
        let to_client = store
            .ws_query(WsQuery {
                direction: Some(WsDirection::ToClient),
                ..WsQuery::default()
            })
            .await
            .unwrap();
        assert_eq!(to_client.len(), 1);
        let hits = store
            .ws_query(WsQuery {
                text: Some("HELLO 4".into()),
                ..WsQuery::default()
            })
            .await
            .unwrap();
        assert_eq!(hits.len(), 1);
        let rec = store.ws_get(hits[0].id).await.unwrap().unwrap();
        assert_eq!(&rec.payload[..], b"hello 4");
        assert_eq!(rec.summary.url, "ws://example.com/ws");
        let page = store
            .ws_query(WsQuery {
                before: Some(all[0].id),
                limit: 1,
                ..WsQuery::default()
            })
            .await
            .unwrap();
        assert_eq!(page[0].seq, 3);
        assert_eq!(store.ws_count(WsQuery::default()).await.unwrap(), 3);
        // Events: one Added for the entry, five WsAdded.
        let mut ws = 0;
        while let Ok(e) = events.try_recv() {
            if matches!(e, HistoryEvent::WsAdded(_)) {
                ws += 1;
            }
        }
        assert_eq!(ws, 5);

        store
            .ws_closed(entry, SystemTime::now(), Some("boom".into()))
            .await
            .unwrap();
        let c = store.ws_connection(entry).await.unwrap().unwrap();
        assert!(c.closed.is_some() && c.error.as_deref() == Some("boom"));

        // Deleting the upgrade row takes its messages along.
        store.delete(vec![entry]).await.unwrap();
        assert_eq!(store.ws_count(WsQuery::default()).await.unwrap(), 0);
        assert!(store.ws_connection(entry).await.unwrap().is_none());
        // A message for a deleted row is skipped, not an error.
        let late = store
            .ws_insert(vec![NewWsMessage {
                entry,
                url: "ws://example.com/ws".into(),
                message: msg(9, WsDirection::ToServer, "late"),
            }])
            .await
            .unwrap();
        assert!(late.is_empty());
    }

    #[tokio::test]
    async fn clear_removes_websocket_rows() {
        let store = HistoryStore::open_in_memory(StoreOptions::default())
            .await
            .unwrap();
        let entry = store.insert(vec![upgrade_entry()]).await.unwrap()[0].id;
        store
            .ws_insert(vec![NewWsMessage {
                entry,
                url: "ws://x/".into(),
                message: msg(0, WsDirection::ToServer, "x"),
            }])
            .await
            .unwrap();
        store.clear().await.unwrap();
        assert_eq!(store.ws_count(WsQuery::default()).await.unwrap(), 0);
    }
}
