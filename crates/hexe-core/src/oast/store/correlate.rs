//! Store additions for Ritual's Oracle payloads (K6): payload
//! records written in one transaction per batch, and the interactions of a
//! set of payload ids (to recount an attack's rows after a flood).

use rusqlite::params;

use super::{
    cap_chars, kind_tag, lock, placement_tag, run_blocking, to_micros, OastSeq, OastStore,
    PayloadRecord, StoreResult, MAX_NOTE_CHARS,
};
use crate::oast::{InteractionKind, PayloadId};

/// Most payload ids one [`OastStore::hits_for`] call looks up (SQLite's
/// default host-parameter limit is 32,766; stay well below).
pub const MAX_HIT_IDS: usize = 500;

/// Most rows one [`OastStore::hits_for`] call returns.
pub const MAX_HIT_ROWS: usize = 100_000;

/// One stored interaction, reduced to what correlation needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PayloadHit {
    /// Arrival number (dedups against live notices).
    pub seq: OastSeq,
    /// Protocol.
    pub kind: InteractionKind,
}

impl OastStore {
    /// Records many generated payloads in one transaction (a payload
    /// recorded before keeps its first record).
    pub async fn record_payloads(&self, records: Vec<PayloadRecord>) -> StoreResult<()> {
        if records.is_empty() {
            return Ok(());
        }
        let inner = std::sync::Arc::clone(&self.inner);
        run_blocking(move || {
            let mut conn = lock(&inner.conn);
            let tx = conn.transaction()?;
            {
                let mut stmt = tx.prepare_cached(
                    "INSERT OR IGNORE INTO payloads \
                     (id, custom_data, server, created_us, note, placement) \
                     VALUES (?, ?, ?, ?, ?, ?)",
                )?;
                for record in &records {
                    let note = record.note.as_deref().map(|n| cap_chars(n, MAX_NOTE_CHARS));
                    stmt.execute(params![
                        record.payload.id().as_str(),
                        record.payload.custom_data(),
                        record.payload.server().map(|s| s.address.as_str()),
                        to_micros(record.created),
                        note,
                        placement_tag(record.payload.placement()),
                    ])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
        .await
    }

    /// The stored interactions of `ids` (at most [`MAX_HIT_IDS`] ids are
    /// looked at, at most [`MAX_HIT_ROWS`] rows returned), in arrival order,
    /// paired with the payload they hit.
    pub async fn hits_for(&self, ids: Vec<PayloadId>) -> StoreResult<Vec<(PayloadId, PayloadHit)>> {
        let mut ids = ids;
        ids.truncate(MAX_HIT_IDS);
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let inner = std::sync::Arc::clone(&self.inner);
        run_blocking(move || {
            let marks = vec!["?"; ids.len()].join(",");
            let sql = format!(
                "SELECT seq, payload_id, kind FROM interactions \
                 WHERE payload_id IN ({marks}) ORDER BY seq LIMIT {MAX_HIT_ROWS}"
            );
            let conn = lock(&inner.conn);
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(
                rusqlite::params_from_iter(ids.iter().map(PayloadId::as_str)),
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                },
            )?;
            let mut out = Vec::new();
            for row in rows {
                let (seq, id, kind) = row?;
                // A damaged row is skipped, never guessed at.
                let Ok(id) = PayloadId::parse(&id) else {
                    continue;
                };
                let Some(kind) = kind_of(&kind) else {
                    continue;
                };
                out.push((
                    id,
                    PayloadHit {
                        seq: OastSeq(seq),
                        kind,
                    },
                ));
            }
            Ok(out)
        })
        .await
    }
}

/// The kind a stored tag names.
fn kind_of(tag: &str) -> Option<InteractionKind> {
    [
        InteractionKind::Dns,
        InteractionKind::Http,
        InteractionKind::Smtp,
    ]
    .into_iter()
    .find(|k| kind_tag(*k) == tag)
}

#[cfg(test)]
mod tests {
    use std::net::IpAddr;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use super::*;
    use crate::oast::{
        IdGenerator, Interaction, InteractionId, Payload, SecretKey, ServerLocation,
    };

    fn payloads(n: usize) -> Vec<Payload> {
        let ids = IdGenerator::new(SecretKey::generate().unwrap().correlation_id()).unwrap();
        (0..n)
            .map(|_| {
                Payload::new(
                    ids.next_id().unwrap(),
                    None,
                    Some(ServerLocation::new("oast.test")),
                )
                .unwrap()
            })
            .collect()
    }

    fn hit(id: &str, p: &Payload, kind: InteractionKind) -> (Interaction, SystemTime) {
        let at = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let i = Interaction {
            no_server_time: false,
            id: InteractionId::new(id),
            kind,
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

    #[tokio::test]
    async fn batch_records_keep_notes_and_first_records() {
        let store = OastStore::open_in_memory().await.unwrap();
        let ps = payloads(3);
        let records: Vec<PayloadRecord> = ps
            .iter()
            .enumerate()
            .map(|(i, p)| PayloadRecord {
                payload: p.clone(),
                created: SystemTime::now(),
                note: Some(format!("Ritual #2 · request {}", i + 1)),
            })
            .collect();
        store.record_payloads(records.clone()).await.unwrap();
        // Again with other notes: the first record stays.
        let mut again = records;
        again[0].note = Some("other".into());
        store.record_payloads(again).await.unwrap();
        store.record_payloads(Vec::new()).await.unwrap();
        let got = store.payload(ps[0].id().clone()).await.unwrap().unwrap();
        assert_eq!(got.note.as_deref(), Some("Ritual #2 · request 1"));
        assert_eq!(store.payloads(0, 0).await.unwrap().len(), 3);
    }

    #[tokio::test]
    async fn hits_for_returns_only_the_asked_payloads() {
        let store = OastStore::open_in_memory().await.unwrap();
        let ps = payloads(3);
        let batch = vec![
            hit("a", &ps[0], InteractionKind::Dns),
            hit("b", &ps[1], InteractionKind::Http),
            hit("c", &ps[0], InteractionKind::Http),
            hit("d", &ps[2], InteractionKind::Smtp),
        ];
        store.insert_interactions(batch).await.unwrap();
        let got = store
            .hits_for(vec![ps[0].id().clone(), ps[1].id().clone()])
            .await
            .unwrap();
        let kinds: Vec<(bool, InteractionKind)> = got
            .iter()
            .map(|(id, h)| (id == ps[0].id(), h.kind))
            .collect();
        assert_eq!(
            kinds,
            [
                (true, InteractionKind::Dns),
                (false, InteractionKind::Http),
                (true, InteractionKind::Http)
            ]
        );
        assert!(got.windows(2).all(|w| w[0].1.seq < w[1].1.seq));
        assert!(store.hits_for(Vec::new()).await.unwrap().is_empty());
    }
}
