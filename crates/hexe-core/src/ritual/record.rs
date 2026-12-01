//! Batched history recording for attacks.
//!
//! An attack can send thousands of requests per minute; one SQLite
//! transaction per request would make history the bottleneck. Senders hand
//! entries to one writer task over a bounded channel (back-pressure, no
//! unbounded buffering) and get the row id back; the writer inserts whatever
//! has queued up, up to [`BATCH`] rows, in one transaction.

use tokio::sync::{mpsc, oneshot};

use crate::history::{HistoryId, HistoryStore, NewEntry};

/// Most rows inserted per transaction.
const BATCH: usize = 256;

type Request = (NewEntry, oneshot::Sender<Option<HistoryId>>);

/// Hands entries to the writer task. Cheap to clone; the writer stops when
/// every clone is dropped.
#[derive(Debug, Clone)]
pub(crate) struct Recorder {
    tx: mpsc::Sender<Request>,
}

impl Recorder {
    /// Spawns the writer task for `store` on the current runtime.
    pub(crate) fn spawn(store: HistoryStore) -> Self {
        let (tx, rx) = mpsc::channel(BATCH);
        tokio::spawn(write_loop(store, rx));
        Self { tx }
    }

    /// Records `entry`, waiting for queue space, and returns its row id
    /// (`None` if the insert failed; failures are logged by the writer).
    pub(crate) async fn record(&self, entry: NewEntry) -> Option<HistoryId> {
        let (done, id) = oneshot::channel();
        self.tx.send((entry, done)).await.ok()?;
        id.await.ok().flatten()
    }
}

async fn write_loop(store: HistoryStore, mut rx: mpsc::Receiver<Request>) {
    while let Some(first) = rx.recv().await {
        let mut batch = vec![first];
        while batch.len() < BATCH {
            match rx.try_recv() {
                Ok(r) => batch.push(r),
                Err(_) => break,
            }
        }
        let (entries, replies): (Vec<NewEntry>, Vec<_>) = batch.into_iter().unzip();
        match store.insert(entries).await {
            Ok(rows) => {
                let mut ids = rows.into_iter().map(|r| r.id);
                for reply in replies {
                    let _ = reply.send(ids.next());
                }
            }
            Err(e) => {
                tracing::warn!(error = %e, "could not record Ritual requests in history");
                for reply in replies {
                    let _ = reply.send(None);
                }
            }
        }
    }
}
