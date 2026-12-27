//! The `jobs` table (S4): one row per job, inserted when it is submitted,
//! stamped when it starts and completed in one statement when it ends.
//! Rows are never deleted. Rows still queued or running when a store is
//! opened by the jobs manager belong to a session that ended mid-run and
//! are marked `interrupted` ([`AssetStore::interrupt_jobs`]).

use rusqlite::{params, OptionalExtension};

use super::{corrupt_owned, from_json, lock, run_blocking, to_json, AssetStore, AssetsResult};
use crate::assets::{HostId, ServiceId, UrlTally};
use crate::jobs::blob;
use crate::jobs::{
    decision_str, from_micros, parse_decision, to_micros, JobId, JobImport, JobRecord, JobState,
    JobSummary, ScopeOverride, StoredSpec,
};
use crate::tools::Discovery;

/// A blob as stored: bytes, codec and the decoded length.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredBlob {
    /// The stored bytes.
    pub bytes: Vec<u8>,
    /// `zstd` or `raw`.
    pub codec: &'static str,
    /// Decoded length.
    pub len: usize,
}

impl Default for StoredBlob {
    /// An empty blob (codec `raw`).
    fn default() -> Self {
        Self {
            bytes: Vec::new(),
            codec: blob::RAW,
            len: 0,
        }
    }
}

impl StoredBlob {
    /// Packs `bytes` (zstd, else raw).
    pub fn pack(bytes: &[u8]) -> Self {
        let (packed, codec) = blob::pack(bytes);
        Self {
            bytes: packed,
            codec,
            len: bytes.len(),
        }
    }
}

/// How a job ended, written in one statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinishedJob {
    /// Final state.
    pub state: JobState,
    /// When it ended (µs since the epoch).
    pub ended_us: i64,
    /// Exit code.
    pub exit_code: Option<i32>,
    /// Terminating signal.
    pub signal: Option<i32>,
    /// Killed for running past its timeout.
    pub timed_out: bool,
    /// Whether the user cancelled it.
    pub cancelled: bool,
    /// Why it failed (short).
    pub error: Option<String>,
    /// Raw output (parser input).
    pub output: StoredBlob,
    /// Output lines.
    pub transcript: StoredBlob,
    /// Parsed results.
    pub parsed: Vec<Discovery>,
    /// Output cut at a cap.
    pub truncated: bool,
}

/// argv, output, its codec, transcript, its codec, parsed, spec.
type BlobRow = (
    String,
    Option<Vec<u8>>,
    String,
    Option<Vec<u8>>,
    String,
    Option<String>,
    Option<String>,
);

const SUMMARY_SELECT: &str = "SELECT id, action_id, action_version, label, tool, target, hosts,
    state, started_us, running_us, ended_us, exit_code, signal, timed_out, display_command,
    scope_decision, scope_override, results, truncated, error, host, service, spec IS NOT NULL,
    asset_import, urls_kept, urls_invalid, urls_foreign, urls_capped, urls_foreign_hosts
    FROM jobs";

fn summary_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<AssetsResult<JobSummary>> {
    let state: String = r.get(7)?;
    let decision: String = r.get(15)?;
    let hosts: String = r.get(6)?;
    let over: Option<String> = r.get(16)?;
    let import: Option<String> = r.get(23)?;
    let raw = (|| -> AssetsResult<JobSummary> {
        let state = JobState::parse(&state)
            .ok_or_else(|| corrupt_owned(format!("unknown job state {state:?}")))?;
        let scope_decision = parse_decision(&decision)
            .ok_or_else(|| corrupt_owned(format!("unknown scope decision {decision:?}")))?;
        let scope_override: Option<ScopeOverride> = over.as_deref().map(from_json).transpose()?;
        Ok(JobSummary {
            id: JobId(r.get(0)?),
            action_id: r.get(1)?,
            action_version: u32::try_from(r.get::<_, i64>(2)?).unwrap_or(0),
            label: r.get(3)?,
            tool: r.get(4)?,
            target: r.get(5)?,
            hosts: from_json(&hosts)?,
            state,
            queued: from_micros(r.get(8)?),
            started: r.get::<_, Option<i64>>(9)?.map(from_micros),
            ended: r.get::<_, Option<i64>>(10)?.map(from_micros),
            exit_code: r.get(11)?,
            signal: r.get(12)?,
            timed_out: r.get(13)?,
            display_command: r.get(14)?,
            scope_decision,
            scope_override,
            results: usize::try_from(r.get::<_, i64>(17)?).unwrap_or(0),
            truncated: r.get(18)?,
            error: r.get(19)?,
            lines: 0,
            host_id: r.get::<_, Option<i64>>(20)?.map(HostId),
            service_id: r.get::<_, Option<i64>>(21)?.map(ServiceId),
            // 0.4.1 kept a command for browse runs too (RT9).
            rerunnable: r.get(22)?
                && !crate::rtree::browse::is_browse_action(&r.get::<_, String>(1)?),
            // Only shown: an unreadable one is left out, not an error.
            import: import.and_then(|s| serde_json::from_str(&s).ok()),
            urls: {
                let n = |i: usize| -> rusqlite::Result<u64> {
                    Ok(u64::try_from(r.get::<_, Option<i64>>(i)?.unwrap_or(0)).unwrap_or(0))
                };
                let t = UrlTally {
                    job_id: Some(JobId(r.get(0)?)),
                    kept: n(24)?,
                    invalid: n(25)?,
                    foreign: n(26)?,
                    capped: n(27)?,
                    // Only shown: an unreadable list is left out.
                    foreign_hosts: r
                        .get::<_, Option<String>>(28)?
                        .and_then(|s| serde_json::from_str(&s).ok())
                        .unwrap_or_default(),
                };
                (t.found() > 0).then_some(t)
            },
        })
    })();
    Ok(raw)
}

impl AssetStore {
    /// Inserts a submitted job (state `queued`) and returns its id. `spec`
    /// is kept for re-runs (pass `None` for jobs with secrets).
    pub async fn insert_job(
        &self,
        job: JobSummary,
        argv_redacted: Vec<String>,
        spec: Option<StoredSpec>,
    ) -> AssetsResult<JobId> {
        let inner = std::sync::Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = lock(&inner.conn);
            conn.execute(
                "INSERT INTO jobs (action_id, action_version, service, host, argv_redacted,
                     display_command, started_us, scope_decision, scope_override, label, tool,
                     target, hosts, state, spec)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                params![
                    job.action_id,
                    i64::from(job.action_version),
                    job.service_id.map(|s| s.0),
                    job.host_id.map(|h| h.0),
                    to_json(&argv_redacted)?,
                    job.display_command,
                    to_micros(job.queued),
                    decision_str(job.scope_decision),
                    job.scope_override.as_ref().map(to_json).transpose()?,
                    job.label,
                    job.tool,
                    job.target,
                    to_json(&job.hosts)?,
                    JobState::Queued.as_str(),
                    spec.as_ref().map(to_json).transpose()?,
                ],
            )?;
            Ok(JobId(conn.last_insert_rowid()))
        })
        .await
    }

    /// Keeps what became of finished job `id`'s output in the assets (L1).
    pub async fn set_job_import(&self, id: JobId, import: &JobImport) -> AssetsResult<()> {
        let json = to_json(import)?;
        let inner = std::sync::Arc::clone(&self.inner);
        run_blocking(move || {
            lock(&inner.conn).execute(
                "UPDATE jobs SET asset_import = ? WHERE id = ?",
                params![json, id.0],
            )?;
            Ok(())
        })
        .await
    }

    /// Marks job `id` running since `at_us`.
    pub async fn job_started(&self, id: JobId, at_us: i64) -> AssetsResult<()> {
        let inner = std::sync::Arc::clone(&self.inner);
        run_blocking(move || {
            lock(&inner.conn).execute(
                "UPDATE jobs SET state = ?, running_us = ? WHERE id = ?",
                params![JobState::Running.as_str(), at_us, id.0],
            )?;
            Ok(())
        })
        .await
    }

    /// Stores how job `id` ended: state, times, output, results; for a job
    /// linked to a service also its ffuf hits and sslscan reports, in the
    /// same transaction (S5, see `store/results.rs`). Returns what became
    /// of its ffuf hits (all zero when it had none).
    pub async fn finish_job(&self, id: JobId, done: FinishedJob) -> AssetsResult<UrlTally> {
        let inner = std::sync::Arc::clone(&self.inner);
        run_blocking(move || {
            // Linked results (ffuf hits, sslscan, nxc) hang under a service.
            let _announce = super::Announce::new(&inner);
            let parsed = to_json(&done.parsed)?;
            let mut conn = lock(&inner.conn);
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let n = tx.execute(
                "UPDATE jobs SET state = ?, ended_us = ?, exit_code = ?, signal = ?,
                     timed_out = ?, cancelled = ?, error = ?, output = ?, output_len = ?,
                     output_codec = ?, transcript = ?, transcript_len = ?,
                     transcript_codec = ?, parsed = ?, results = ?, truncated = ?
                 WHERE id = ?",
                params![
                    done.state.as_str(),
                    done.ended_us,
                    done.exit_code,
                    done.signal,
                    done.timed_out,
                    done.cancelled,
                    done.error,
                    done.output.bytes,
                    i64::try_from(done.output.len).unwrap_or(i64::MAX),
                    done.output.codec,
                    done.transcript.bytes,
                    i64::try_from(done.transcript.len).unwrap_or(i64::MAX),
                    done.transcript.codec,
                    parsed,
                    i64::try_from(done.parsed.iter().filter(|d| d.is_result()).count())
                        .unwrap_or(i64::MAX),
                    done.truncated,
                    id.0,
                ],
            )?;
            if n != 1 {
                return Err(corrupt_owned(format!("job {} vanished", id.0)));
            }
            // S5/S7: ffuf hits, sslscan reports and nxc results go under
            // the job's service, in this same transaction.
            let linked = super::results::link(&tx, id.0, &done.parsed, done.ended_us)?;
            let h = linked.hits.clone();
            if h.found() > 0 {
                let n = |v: u64| i64::try_from(v).unwrap_or(i64::MAX);
                tx.execute(
                    "UPDATE jobs SET urls_kept = ?, urls_invalid = ?, urls_foreign = ?,
                         urls_capped = ?, urls_foreign_hosts = ?
                     WHERE id = ?",
                    params![
                        n(h.kept),
                        n(h.invalid),
                        n(h.foreign),
                        n(h.capped),
                        to_json(&h.foreign_hosts)?,
                        id.0
                    ],
                )?;
            }
            tx.commit()?;
            if linked != super::results::Linked::default() {
                tracing::debug!(
                    job = id.0,
                    urls = linked.urls,
                    tls = linked.tls,
                    smb = linked.smb,
                    refused = linked.refused,
                    "job results filed under the service"
                );
            }
            Ok(UrlTally {
                job_id: Some(id),
                ..h
            })
        })
        .await
    }

    /// Marks every job still `queued` or `running` as `interrupted` (ended
    /// at `now_us`); returns how many. Call once, before new jobs start.
    pub async fn interrupt_jobs(&self, now_us: i64) -> AssetsResult<usize> {
        let inner = std::sync::Arc::clone(&self.inner);
        run_blocking(move || {
            Ok(lock(&inner.conn).execute(
                "UPDATE jobs SET state = 'interrupted', ended_us = coalesce(ended_us, ?)
                 WHERE state IN ('queued', 'running')",
                [now_us],
            )?)
        })
        .await
    }

    /// The newest `limit` jobs, newest first.
    pub async fn jobs(&self, limit: usize) -> AssetsResult<Vec<JobSummary>> {
        let inner = std::sync::Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = lock(&inner.conn);
            let mut stmt = conn.prepare(&format!("{SUMMARY_SELECT} ORDER BY id DESC LIMIT ?"))?;
            let limit = i64::try_from(limit).unwrap_or(i64::MAX);
            let rows = stmt.query_map([limit], summary_row)?;
            rows.map(|r| r?).collect()
        })
        .await
    }

    /// Job `id` with its output (decoded, at most `cap` bytes each) and
    /// results.
    pub async fn job(&self, id: JobId, cap: usize) -> AssetsResult<Option<JobRecord>> {
        self.job_row(id, Some(cap)).await
    }

    /// Job `id` with its results, its output and transcript left unread
    /// (empty in the answer).
    pub async fn job_results(&self, id: JobId) -> AssetsResult<Option<JobRecord>> {
        self.job_row(id, None).await
    }

    /// Job `id`; `cap`: read its output and transcript, at most this many
    /// bytes each.
    async fn job_row(&self, id: JobId, cap: Option<usize>) -> AssetsResult<Option<JobRecord>> {
        let inner = std::sync::Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = lock(&inner.conn);
            let Some(summary) = conn
                .query_row(
                    &format!("{SUMMARY_SELECT} WHERE id = ?"),
                    [id.0],
                    summary_row,
                )
                .optional()?
            else {
                return Ok(None);
            };
            let mut summary = summary?;
            let (argv, output, out_codec, transcript, tr_codec, parsed, spec): BlobRow = conn
                .query_row(
                    if cap.is_some() {
                        "SELECT argv_redacted, output, output_codec, transcript, transcript_codec,
                         parsed, spec FROM jobs WHERE id = ?"
                    } else {
                        "SELECT argv_redacted, NULL, output_codec, NULL, transcript_codec,
                         parsed, spec FROM jobs WHERE id = ?"
                    },
                    [id.0],
                    |r| {
                        Ok((
                            r.get(0)?,
                            r.get(1)?,
                            r.get(2)?,
                            r.get(3)?,
                            r.get(4)?,
                            r.get(5)?,
                            r.get(6)?,
                        ))
                    },
                )?;
            let (output, transcript) = match cap {
                Some(cap) => {
                    let output =
                        blob::unpack(output.as_deref().unwrap_or_default(), &out_codec, cap)
                            .map_err(corrupt_owned)?;
                    let transcript = blob::read_lines(
                        &blob::unpack(transcript.as_deref().unwrap_or_default(), &tr_codec, cap)
                            .map_err(corrupt_owned)?,
                    );
                    summary.lines = transcript.len() as u64;
                    (output, transcript)
                }
                None => (Vec::new(), Vec::new()),
            };
            let parsed: Vec<Discovery> = parsed
                .as_deref()
                .map(from_json)
                .transpose()?
                .unwrap_or_default();
            let fresh = super::fresh::fresh(&conn, &summary, &parsed)?;
            Ok(Some(JobRecord {
                summary,
                argv_redacted: from_json(&argv)?,
                output,
                parsed,
                fresh,
                transcript,
                spec: spec.as_deref().map(from_json).transpose()?,
            }))
        })
        .await
    }
}
