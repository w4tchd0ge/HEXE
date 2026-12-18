//! Store additions for the Oracle tab (K5/K7): payload notes, hit
//! counts per payload and the privacy consent record.
//!
//! The consent lives in a small `settings` table created on first use
//! (`CREATE TABLE IF NOT EXISTS`), not in a migration: older builds open
//! the database unchanged and ignore it.

use rusqlite::params;

use super::{
    cap_chars, lock, payload_row, run_blocking, OastStore, PayloadRecord, StoreResult,
    DEFAULT_PAGE, MAX_NOTE_CHARS, MAX_PAGE,
};
use crate::oast::PayloadId;

/// Key of the privacy consent in the `settings` table.
const CONSENT_KEY: &str = "consent.server";

/// A recorded payload with the number of interactions stored for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PayloadSummary {
    /// The payload record.
    pub record: PayloadRecord,
    /// Interactions stored for this payload.
    pub hits: u64,
}

impl OastStore {
    /// Recorded payloads, newest first, one page (`limit` 0 = the default
    /// page), each with its stored hit count, in one query.
    pub async fn payload_summaries(
        &self,
        offset: usize,
        limit: usize,
    ) -> StoreResult<Vec<PayloadSummary>> {
        let inner = std::sync::Arc::clone(&self.inner);
        run_blocking(move || {
            let limit = match limit {
                0 => DEFAULT_PAGE,
                n => n.min(MAX_PAGE),
            };
            let conn = lock(&inner.conn);
            let mut stmt = conn.prepare(&format!(
                "SELECT p.id, p.custom_data, p.server, p.created_us, p.note, p.placement, \
                 (SELECT COUNT(*) FROM interactions i WHERE i.payload_id = p.id) \
                 FROM payloads p ORDER BY p.seq DESC LIMIT {limit} OFFSET {}",
                offset.min(i64::MAX as usize)
            ))?;
            let rows = stmt.query_map([], |r| {
                let hits: i64 = r.get(6)?;
                Ok(payload_row(r)?.map(|record| PayloadSummary {
                    record,
                    hits: u64::try_from(hits).unwrap_or(0),
                }))
            })?;
            let mut out = Vec::new();
            for row in rows {
                if let Some(p) = row? {
                    out.push(p);
                }
            }
            Ok(out)
        })
        .await
    }

    /// The records of payloads `ids` that were recorded (unknown ids are
    /// left out), in one blocking call; at most [`MAX_PAGE`] ids are
    /// looked at. The Oracle tab names the payloads of interactions
    /// outside its page this way (QA-111).
    pub async fn payload_records(&self, ids: Vec<PayloadId>) -> StoreResult<Vec<PayloadRecord>> {
        let inner = std::sync::Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = lock(&inner.conn);
            let mut stmt = conn.prepare_cached(
                "SELECT id, custom_data, server, created_us, note, placement FROM payloads WHERE id = ?",
            )?;
            let mut out = Vec::new();
            for id in ids.iter().take(MAX_PAGE) {
                let mut rows = stmt.query_map([id.as_str()], payload_row)?;
                if let Some(row) = rows.next() {
                    if let Some(p) = row? {
                        out.push(p);
                    }
                }
            }
            Ok(out)
        })
        .await
    }

    /// How many payloads are recorded.
    pub async fn payload_count(&self) -> StoreResult<u64> {
        let inner = std::sync::Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = lock(&inner.conn);
            let n: i64 = conn.query_row("SELECT COUNT(*) FROM payloads", [], |r| r.get(0))?;
            Ok(u64::try_from(n).unwrap_or(0))
        })
        .await
    }

    /// Sets (or with `None` / blank, clears) the note of payload `id`.
    /// False if no such payload was recorded.
    pub async fn set_payload_note(&self, id: PayloadId, note: Option<String>) -> StoreResult<bool> {
        let inner = std::sync::Arc::clone(&self.inner);
        run_blocking(move || {
            let note = note
                .as_deref()
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map(|n| cap_chars(n, MAX_NOTE_CHARS));
            let conn = lock(&inner.conn);
            let n = conn.execute(
                "UPDATE payloads SET note = ? WHERE id = ?",
                params![note, id.as_str()],
            )?;
            Ok(n > 0)
        })
        .await
    }

    /// Every server the user agreed to register with (the privacy notice,
    /// K7), as recorded. Rows that are not text (a damaged or foreign
    /// database) are skipped, never read as a consent.
    pub async fn consents(&self) -> StoreResult<Vec<String>> {
        let inner = std::sync::Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = lock(&inner.conn);
            ensure_settings(&conn)?;
            let mut stmt = conn.prepare(
                "SELECT key, value FROM settings WHERE key = ?1 OR substr(key, 1, ?2) = ?3",
            )?;
            let prefix = format!("{CONSENT_KEY}:");
            let rows = stmt.query_map(params![CONSENT_KEY, prefix.len() as i64, prefix], |r| {
                Ok((
                    r.get::<_, rusqlite::types::Value>(0)?,
                    r.get::<_, rusqlite::types::Value>(1)?,
                ))
            })?;
            let mut out = Vec::new();
            for row in rows {
                use rusqlite::types::Value::Text;
                match row? {
                    (Text(k), Text(v)) if k == CONSENT_KEY || k == format!("{prefix}{v}") => {
                        out.push(v);
                    }
                    _ => {}
                }
            }
            Ok(out)
        })
        .await
    }

    /// Whether `server` (compared exactly: callers normalise) was agreed to.
    pub async fn has_consent(&self, server: &str) -> StoreResult<bool> {
        Ok(self.consents().await?.iter().any(|c| c == server))
    }

    /// Records that the user agreed to register with `server` (one record
    /// per server: agreeing to another keeps this one).
    pub async fn save_consent(&self, server: &str) -> StoreResult<()> {
        let inner = std::sync::Arc::clone(&self.inner);
        let server = server.to_owned();
        run_blocking(move || {
            let conn = lock(&inner.conn);
            ensure_settings(&conn)?;
            conn.execute(
                "INSERT INTO settings (key, value) VALUES (?, ?) \
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![format!("{CONSENT_KEY}:{server}"), server],
            )?;
            Ok(())
        })
        .await
    }
}

/// Creates the `settings` table if this database has none yet.
fn ensure_settings(conn: &rusqlite::Connection) -> StoreResult<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::net::IpAddr;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use super::*;
    use crate::oast::{
        IdGenerator, Interaction, InteractionId, InteractionKind, Payload, SecretKey,
        ServerLocation,
    };

    fn payload(custom: Option<&str>) -> Payload {
        let ids = IdGenerator::new(SecretKey::generate().unwrap().correlation_id()).unwrap();
        Payload::new(
            ids.next_id().unwrap(),
            custom,
            Some(ServerLocation::new("oast.test")),
        )
        .unwrap()
    }

    fn hit(id: &str, p: &Payload) -> (Interaction, SystemTime) {
        let at = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let i = Interaction {
            id: InteractionId::new(id),
            kind: InteractionKind::Dns,
            at,
            client_ip: IpAddr::from([192, 0, 2, 1]),
            client_port: 53,
            dns: None,
            http: None,
            smtp: None,
            payload_id: p.id().clone(),
            custom_data: None,
            server: None,
            provider: None,
        };
        (i, at)
    }

    fn record(p: &Payload, note: Option<&str>) -> PayloadRecord {
        PayloadRecord {
            payload: p.clone(),
            created: SystemTime::now(),
            note: note.map(str::to_owned),
        }
    }

    #[tokio::test]
    async fn summaries_count_hits_per_payload_newest_first() {
        let store = OastStore::open_in_memory().await.unwrap();
        let (a, b, c) = (payload(None), payload(Some("x1")), payload(None));
        for p in [&a, &b, &c] {
            store
                .record_payload(record(p, Some("Copied")))
                .await
                .unwrap();
        }
        store
            .insert_interactions(vec![hit("1", &a), hit("2", &a), hit("3", &b)])
            .await
            .unwrap();
        let list = store.payload_summaries(0, 0).await.unwrap();
        let got: Vec<(&PayloadId, u64)> = list
            .iter()
            .map(|s| (s.record.payload.id(), s.hits))
            .collect();
        assert_eq!(got, [(c.id(), 0), (b.id(), 1), (a.id(), 2)]);
        assert_eq!(list[1].record.payload, b);
        // Paged like `payloads`.
        let page = store.payload_summaries(1, 1).await.unwrap();
        assert_eq!(page.len(), 1);
        assert_eq!(page[0].record.payload, b);
    }

    /// QA-111: a payload outside the newest page still resolves by id.
    #[tokio::test]
    async fn records_resolve_by_id_beyond_the_default_page() {
        let store = OastStore::open_in_memory().await.unwrap();
        let old = payload(None);
        store
            .record_payload(record(&old, Some("Ritual #1 · request 2")))
            .await
            .unwrap();
        for _ in 0..DEFAULT_PAGE + 1 {
            store
                .record_payload(record(&payload(None), None))
                .await
                .unwrap();
        }
        let page = store.payload_summaries(0, 0).await.unwrap();
        assert!(page.iter().all(|s| s.record.payload != old));
        assert_eq!(
            store.payload_count().await.unwrap(),
            DEFAULT_PAGE as u64 + 2
        );
        let unknown = payload(None);
        let got = store
            .payload_records(vec![unknown.id().clone(), old.id().clone()])
            .await
            .unwrap();
        assert_eq!(got.len(), 1, "unknown ids are left out");
        assert_eq!(got[0].payload, old);
        assert_eq!(got[0].note.as_deref(), Some("Ritual #1 · request 2"));
        assert!(store.payload_records(Vec::new()).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn notes_are_set_cleared_and_capped() {
        let store = OastStore::open_in_memory().await.unwrap();
        let p = payload(None);
        store
            .record_payload(record(&p, Some("Copied")))
            .await
            .unwrap();
        assert!(store
            .set_payload_note(p.id().clone(), Some("  Recast #3 ".into()))
            .await
            .unwrap());
        let note = |s: &OastStore| {
            let s = s.clone();
            let id = p.id().clone();
            async move { s.payload(id).await.unwrap().unwrap().note }
        };
        assert_eq!(note(&store).await.as_deref(), Some("Recast #3"));
        assert!(store
            .set_payload_note(p.id().clone(), Some("   ".into()))
            .await
            .unwrap());
        assert_eq!(note(&store).await, None);
        let long = "n".repeat(MAX_NOTE_CHARS + 50);
        assert!(store
            .set_payload_note(p.id().clone(), Some(long))
            .await
            .unwrap());
        assert_eq!(
            note(&store).await.map(|n| n.chars().count()),
            Some(MAX_NOTE_CHARS + 1),
            "capped plus the ellipsis"
        );
        // Unknown payloads are reported, not created.
        let other = payload(None);
        assert!(!store
            .set_payload_note(other.id().clone(), Some("x".into()))
            .await
            .unwrap());
        assert!(store.payload(other.id().clone()).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn consent_round_trips_and_survives_a_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let store = OastStore::open(dir.path()).await.unwrap();
        assert!(store.consents().await.unwrap().is_empty());
        assert!(!store.has_consent("https://oast.fun").await.unwrap());
        store.save_consent("https://oast.fun").await.unwrap();
        store.save_consent("https://oast.pro").await.unwrap();
        store.save_consent("https://oast.pro").await.unwrap();
        // Per server: agreeing to a second keeps the first (QA K7).
        let mut all = store.consents().await.unwrap();
        all.sort();
        assert_eq!(all, ["https://oast.fun", "https://oast.pro"]);
        drop(store);
        let again = OastStore::open(dir.path()).await.unwrap();
        assert!(again.has_consent("https://oast.fun").await.unwrap());
        assert!(again.has_consent("https://oast.pro").await.unwrap());
        assert!(!again.has_consent("https://oast.live").await.unwrap());
        // In memory too.
        let mem = OastStore::open_in_memory().await.unwrap();
        mem.save_consent("custom").await.unwrap();
        assert!(mem.has_consent("custom").await.unwrap());
    }

    /// QA K7: a damaged or foreign `settings` table never reads as a
    /// consent: non-text rows, keys that do not match their value, other
    /// keys. A table of another shape fails closed (an error: asked again).
    #[tokio::test]
    async fn malformed_settings_rows_are_not_consents() {
        let store = OastStore::open_in_memory().await.unwrap();
        assert!(store.consents().await.unwrap().is_empty());
        {
            let conn = lock(&store.inner.conn);
            conn.execute_batch(
                "INSERT INTO settings VALUES ('consent.server:https://a', 'https://b');
                 INSERT INTO settings VALUES ('consent.server:https://c', x'68747470733a2f2f63');
                 INSERT INTO settings VALUES ('consent.serverx', 'https://d');
                 INSERT INTO settings VALUES ('consent.server:', 7);
                 INSERT INTO settings VALUES (x'636f6e73656e742e736572766572', 'https://e');
                 INSERT INTO settings VALUES ('other', 'https://f');
                 INSERT INTO settings VALUES ('consent.server:https://ok', 'https://ok');",
            )
            .unwrap();
        }
        assert_eq!(store.consents().await.unwrap(), ["https://ok"]);
        for s in [
            "https://a",
            "https://b",
            "https://c",
            "https://d",
            "https://e",
        ] {
            assert!(!store.has_consent(s).await.unwrap(), "{s}");
        }
        let other = OastStore::open_in_memory().await.unwrap();
        {
            let conn = lock(&other.inner.conn);
            conn.execute_batch("CREATE TABLE settings (k TEXT, v TEXT);")
                .unwrap();
        }
        assert!(other.has_consent("https://ok").await.is_err());
        assert!(other.save_consent("https://ok").await.is_err());
    }
}
