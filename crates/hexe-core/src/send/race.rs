//! The single-packet / last-byte race for [`SendMode::ParallelSinglePacket`].
//!
//! N connections are opened and each is primed with all but the final byte(s)
//! of the request ([`Connection::prime_race`]). Every primed connection then
//! waits on one shared [`Barrier`]; when the last reaches it they are all
//! released and write their withheld tails back-to-back, so the requests
//! complete on the server within one tight window. This is the real last-byte
//! synchronisation technique, not merely concurrent starts.
//!
//! Over HTTP/1 `single_packet` and `last_byte` both reduce to the last-byte
//! gate (HTTP/1 cannot coalesce independent connections into one TCP segment);
//! the distinction is the tail size ([`Sync::hold`]). True HTTP/2
//! single-frame coalescing over one connection is a future refinement — the
//! race always negotiates HTTP/1 for now.
//!
//! [`SendMode::ParallelSinglePacket`]: super::plan::SendMode::ParallelSinglePacket
//! [`Connection::prime_race`]: crate::net::Connection::prime_race

use std::sync::Arc;

use tokio::sync::Barrier;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use crate::http::HttpMessage;
use crate::net::{Client, Target};

use super::engine::{SendError, SendParams};
use super::plan::Sync;

/// One request of a race: where it goes, its bytes and its own timeout.
#[derive(Debug, Clone)]
pub(crate) struct RaceJob {
    /// The connection's target.
    pub(crate) target: Target,
    /// The (rendered) request.
    pub(crate) request: HttpMessage,
    /// Bound on this request's exchange after the release.
    pub(crate) timeout: Option<std::time::Duration>,
}

/// Fires every job on its own fresh HTTP/1.1 connection, synchronised by
/// `sync`: each connection is primed with all but its last byte(s), then a
/// barrier releases every tail together. The jobs may be N different
/// requests to different targets (Q3 group race) or N copies of one. Returns
/// one result per job, in launch order.
pub(crate) async fn run_race_jobs(
    client: &Client,
    jobs: &[RaceJob],
    sync: Sync,
    params: &SendParams,
    cancel: &CancellationToken,
) -> Vec<Result<crate::net::Exchange, SendError>> {
    let parallel = jobs.len();
    // 1. Open every connection (HTTP/1: the race primes raw request bytes).
    let mut primed = Vec::with_capacity(parallel);
    let hold = sync.hold();
    // Decided once, so that all copies go the same way.
    let proven = jobs.iter().all(|j| client.login_is_proven(&j.target));
    // One refused proxy login is enough: the other copies would repeat it.
    let mut refused = false;
    for job in jobs {
        if refused || cancel.is_cancelled() {
            primed.push(Err(SendError::Cancelled));
            continue;
        }
        match client
            .connect_for_race(&job.target, &job.request, proven)
            .await
        {
            Ok(mut conn) => match conn.prime_race(&job.request, hold).await {
                Ok(tail) => primed.push(Ok((conn, tail))),
                Err(e) => primed.push(Err(SendError::from(e))),
            },
            Err(e) => {
                refused = e.is_login_refused();
                primed.push(Err(SendError::from(e)));
            }
        }
    }

    // 2. Release the withheld tails together.
    let ready = primed.iter().filter(|p| p.is_ok()).count().max(1);
    let barrier = Arc::new(Barrier::new(ready));
    let limit = params.max_response_body;
    let mut set = JoinSet::new();
    let mut errors: Vec<(usize, SendError)> = Vec::new();
    for (idx, slot) in primed.into_iter().enumerate() {
        match slot {
            Ok((mut conn, tail)) => {
                let barrier = barrier.clone();
                let timeout = jobs.get(idx).and_then(|j| j.timeout);
                let cancel = cancel.clone();
                set.spawn(async move {
                    barrier.wait().await;
                    let fut = conn.finish_race(tail, limit.unwrap_or(usize::MAX));
                    let res = run_with(timeout, &cancel, fut).await;
                    (idx, res)
                });
            }
            Err(e) => errors.push((idx, e)),
        }
    }

    // 3. Collect, restoring launch order.
    let mut out: Vec<Option<Result<crate::net::Exchange, SendError>>> =
        (0..parallel).map(|_| None).collect();
    for (idx, e) in errors {
        if let Some(slot) = out.get_mut(idx) {
            *slot = Some(Err(e));
        }
    }
    while let Some(joined) = set.join_next().await {
        match joined {
            Ok((idx, res)) => {
                if let Some(slot) = out.get_mut(idx) {
                    *slot = Some(res);
                }
            }
            Err(e) => tracing::warn!(error = %e, "a race task ended abnormally"),
        }
    }
    out.into_iter()
        .map(|slot| slot.unwrap_or(Err(SendError::Cancelled)))
        .collect()
}

/// Applies the optional per-request timeout and the cancel token to `fut`.
async fn run_with(
    timeout: Option<std::time::Duration>,
    cancel: &CancellationToken,
    fut: impl std::future::Future<Output = Result<crate::net::Exchange, crate::net::NetError>>,
) -> Result<crate::net::Exchange, SendError> {
    let guarded = async {
        tokio::select! {
            _ = cancel.cancelled() => Err(crate::net::NetError::Cancelled),
            r = fut => r,
        }
    };
    match timeout {
        Some(t) => tokio::time::timeout(t, guarded)
            .await
            .map_err(|_| SendError::Timeout(t))?
            .map_err(SendError::from),
        None => guarded.await.map_err(SendError::from),
    }
}
