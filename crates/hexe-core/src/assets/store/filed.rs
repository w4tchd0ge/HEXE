//! A finished job's results into the Map (playtest F4).
//!
//! [`AssetStore::file_job_results`] runs after [`AssetStore::finish_job`]
//! for every job that ended `done` (nmap jobs excepted: their XML is an
//! import of its own, L1). It works on the job's stored parsed results,
//! so it is the same wherever the job was started:
//!
//! - **A job linked to a service** (a Map Run ▸ action) had its results
//!   filed under that service by [`AssetStore::finish_job`] already (S5,
//!   S7); nothing is filed again, the counts are read back.
//! - **Any other job** (the Jobs form, a custom tool): ffuf URLs go under
//!   the TCP service whose host owns the URL's address or validated name
//!   on its port, the match the ffuf report import uses (L8). An origin no
//!   service matches gets a host and service only when its host is one of
//!   the hosts the job was pointed at (and scope-checked for, at confirm
//!   and at start: the job's gate is the scope rule, as for an nmap job's
//!   import); any other origin (a redirect target, a URL a tampered report
//!   made up) is skipped and named. subfinder names become hosts when they
//!   are a validated name at or under a domain the job was pointed at.
//!   sslscan and nxc results go under the service on their host:port, if
//!   the Map has one; otherwise they are skipped.
//!
//! Everything filed carries the job: URLs, TLS and SMB rows by their `job`
//! column, hosts by `job_hosts`. Filing the same job again finds what is
//! already there and duplicates nothing. What was filed is kept with the
//! job ([`JobImport::Filed`]) in the same transaction. Tool output is
//! untrusted: every URL and name passes [`validate`] first, and nothing
//! here panics on what a tool printed.

use std::collections::{HashMap, HashSet};

use rusqlite::{params, OptionalExtension, Transaction};

use super::ffuf::{service_map, ServiceMap};
use super::results::{canonical_host, host_port, upsert_url, UrlCounts, UrlHit};
use super::{
    corrupt_owned, find_host, from_json, lock, now_trunc, run_blocking, to_json, to_micros,
    Announce, AssetStore, AssetsResult, Inner,
};
use crate::assets::model::OriginCount;
use crate::assets::validate::{self, HttpUrl};
use crate::jobs::{JobId, JobImport, JobState, MapEntry, MapFiled};
use crate::tools::{Discovery, DropReason};

/// What a service a job's own ffuf target added is marked with.
pub const JOB_SOURCE: &str = "ffuf job";

/// The job row fields filing reads.
struct JobRow {
    state: String,
    tool: String,
    service: Option<i64>,
    hosts: Vec<String>,
    parsed: Vec<Discovery>,
}

impl AssetStore {
    /// Files finished job `id`'s parsed results into the Map (playtest
    /// F4; see the module docs for what goes where) and keeps what it did
    /// with the job. `None` when the job is not `done`, is an nmap job
    /// (imported as a scan) or had no result the Map takes.
    pub async fn file_job_results(&self, id: JobId) -> AssetsResult<Option<MapFiled>> {
        let inner = std::sync::Arc::clone(&self.inner);
        run_blocking(move || {
            let _announce = Announce::new(&inner);
            file_blocking(&inner, id)
        })
        .await
    }

    /// The jobs whose results were filed on asset host `host` (playtest
    /// F4: a subfinder name, a Jobs-form ffuf target), newest first, at
    /// most `limit`.
    pub async fn jobs_on_host(
        &self,
        host: crate::assets::HostId,
        limit: usize,
    ) -> AssetsResult<Vec<JobId>> {
        let inner = std::sync::Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = lock(&inner.conn);
            let mut stmt =
                conn.prepare("SELECT job FROM job_hosts WHERE host = ? ORDER BY job DESC LIMIT ?")?;
            let limit = i64::try_from(limit).unwrap_or(i64::MAX);
            let rows = stmt.query_map(params![host.0, limit], |r| r.get::<_, i64>(0))?;
            Ok(rows
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .map(JobId)
                .collect())
        })
        .await
    }

    /// The jobs whose results (URLs, TLS or SMB rows) are filed under
    /// `service`, newest first, at most `limit` (playtest F4: a job run
    /// from the Jobs form names no service but may have filed there).
    pub async fn jobs_on_service(
        &self,
        service: crate::assets::ServiceId,
        limit: usize,
    ) -> AssetsResult<Vec<JobId>> {
        let inner = std::sync::Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = lock(&inner.conn);
            let mut stmt = conn.prepare(
                "SELECT job FROM (
                     SELECT job FROM discovered_urls WHERE service = ?1 AND job IS NOT NULL
                     UNION SELECT job FROM tls_results WHERE service = ?1
                     UNION SELECT job FROM smb_results WHERE service = ?1
                 ) ORDER BY job DESC LIMIT ?2",
            )?;
            let limit = i64::try_from(limit).unwrap_or(i64::MAX);
            let rows = stmt.query_map(params![service.0, limit], |r| r.get::<_, i64>(0))?;
            Ok(rows
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .map(JobId)
                .collect())
        })
        .await
    }
}

fn file_blocking(inner: &Inner, id: JobId) -> AssetsResult<Option<MapFiled>> {
    let mut conn = lock(&inner.conn);
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let Some(job) = read_job(&tx, id)? else {
        return Ok(None);
    };
    if job.state != JobState::Done.as_str() || job.tool.eq_ignore_ascii_case("nmap") {
        return Ok(None);
    }
    let filed = match job.service {
        Some(service) => linked(&tx, id, service)?,
        None => file(&tx, id, &job)?,
    };
    let Some(filed) = filed else {
        return Ok(None);
    };
    tx.execute(
        "UPDATE jobs SET asset_import = ? WHERE id = ?",
        params![to_json(&JobImport::Filed(filed.clone()))?, id.0],
    )?;
    tx.commit()?;
    tracing::debug!(
        job = id.0,
        urls = filed.urls,
        names = filed.names,
        tls = filed.tls,
        smb = filed.smb,
        skipped = filed.skipped,
        "job results filed into the Map"
    );
    Ok(Some(filed))
}

fn read_job(tx: &Transaction<'_>, id: JobId) -> AssetsResult<Option<JobRow>> {
    let row = tx
        .query_row(
            "SELECT state, tool, service, hosts, parsed FROM jobs WHERE id = ?",
            [id.0],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<String>>(4)?,
                ))
            },
        )
        .optional()?;
    let Some((state, tool, service, hosts, parsed)) = row else {
        return Ok(None);
    };
    let parsed: Vec<Discovery> = match parsed.as_deref() {
        Some(p) => from_json(p)
            .map_err(|_| corrupt_owned(format!("job {} results do not decode", id.0)))?,
        None => Vec::new(),
    };
    Ok(Some(JobRow {
        state,
        tool,
        service,
        // Only used to match: an unreadable list matches nothing.
        hosts: serde_json::from_str(&hosts).unwrap_or_default(),
        parsed,
    }))
}

/// A job linked to a service: [`super::results::link`] filed its results
/// when it finished; read back what is there for it.
fn linked(tx: &Transaction<'_>, id: JobId, service: i64) -> AssetsResult<Option<MapFiled>> {
    let count = |sql: &str| -> AssetsResult<u32> {
        let n: i64 = tx.query_row(sql, params![id.0, service], |r| r.get(0))?;
        Ok(u32::try_from(n).unwrap_or(u32::MAX))
    };
    let urls = count("SELECT count(*) FROM discovered_urls WHERE job = ? AND service = ?")?;
    let tls = count("SELECT count(*) FROM tls_results WHERE job = ? AND service = ?")?;
    let smb = count("SELECT count(*) FROM smb_results WHERE job = ? AND service = ?")?;
    let entry = service_entry(tx, service)?;
    let Some(entry) = entry else {
        return Ok(None);
    };
    Ok(Some(MapFiled {
        urls,
        tls,
        smb,
        services: u32::from(urls + tls + smb > 0),
        entry: Some(entry),
        ..MapFiled::default()
    }))
}

/// The Map row of service `service`: its host by first address, else by
/// its first validated name, and its port.
fn service_entry(tx: &Transaction<'_>, service: i64) -> AssetsResult<Option<MapEntry>> {
    let Some((host, port)) = tx
        .query_row(
            "SELECT host, port FROM services WHERE id = ?",
            [service],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
        )
        .optional()?
    else {
        return Ok(None);
    };
    let addr: Option<String> = tx
        .query_row(
            "SELECT addr FROM host_addresses WHERE host = ? ORDER BY addr LIMIT 1",
            [host],
            |r| r.get(0),
        )
        .optional()?;
    let name = match addr {
        Some(a) => Some(a),
        None => tx
            .query_row(
                "SELECT name FROM host_names WHERE host = ? AND validated = 1
                 ORDER BY name LIMIT 1",
                [host],
                |r| r.get(0),
            )
            .optional()?,
    };
    Ok(name.map(|host| MapEntry {
        host,
        port: u16::try_from(port).ok(),
    }))
}

/// What one filing collects before it becomes a [`MapFiled`].
#[derive(Default)]
struct Tally {
    out: MapFiled,
    services: HashSet<i64>,
    urls: HashSet<(i64, String)>,
    names: HashSet<String>,
    skipped: HashMap<String, u64>,
    /// Results the Map takes were in the job at all.
    relevant: bool,
}

impl Tally {
    fn skip(&mut self, n: u64, origin: Option<String>) {
        self.out.skipped = self
            .out
            .skipped
            .saturating_add(u32::try_from(n).unwrap_or(u32::MAX));
        if let Some(o) = origin {
            *self.skipped.entry(o).or_default() += n;
        }
    }

    fn entry(&mut self, host: &str, port: Option<u16>) {
        if self.out.entry.is_none() {
            self.out.entry = Some(MapEntry {
                host: host.to_owned(),
                port,
            });
        }
    }
}

/// Files an unlinked job's results (see the module docs).
fn file(tx: &Transaction<'_>, id: JobId, job: &JobRow) -> AssetsResult<Option<MapFiled>> {
    let now_us = to_micros(now_trunc());
    // The hosts the job was pointed at, canonical.
    let aimed: HashSet<String> = job.hosts.iter().filter_map(|h| canonical_host(h)).collect();
    let mut map = service_map(tx)?;
    let mut t = Tally::default();
    let mut counts = UrlCounts::new();
    // Lines left out of a list of hosts or notes are nothing for the Map.
    let for_map = !job
        .parsed
        .iter()
        .any(|d| matches!(d, Discovery::Host { .. } | Discovery::Note { .. }));
    for d in &job.parsed {
        match d {
            Discovery::Url {
                url,
                status,
                length,
                words,
                lines,
                content_type,
                redirect,
            } => {
                t.relevant = true;
                let Ok(u) = validate::http_url(url) else {
                    t.skip(1, None);
                    continue;
                };
                let Some(service) = url_service(tx, id, &u, &aimed, &mut map, now_us, &mut t)?
                else {
                    t.skip(1, Some(host_port(&u)));
                    continue;
                };
                let canonical = u.to_string();
                let hit = UrlHit {
                    url: &canonical,
                    status: *status,
                    length: *length,
                    words: *words,
                    lines: *lines,
                    content_type: content_type.as_deref(),
                    redirect: redirect.as_deref(),
                };
                if !upsert_url(tx, service, &hit, (Some(id.0), None), now_us, &mut counts)? {
                    t.skip(1, None);
                    continue;
                }
                if t.urls.insert((service, canonical)) {
                    t.out.urls = t.out.urls.saturating_add(1);
                }
                t.services.insert(service);
                t.entry(&u.host, Some(u.port));
            }
            Discovery::Subdomain { name, .. } => {
                t.relevant = true;
                let Ok(n) = validate::hostname(name) else {
                    t.skip(1, None);
                    continue;
                };
                if !under_aimed(&n, &aimed) {
                    t.skip(1, Some(n));
                    continue;
                }
                file_name(tx, id, &n, now_us, &mut t)?;
            }
            Discovery::Tls(result) => {
                t.relevant = true;
                let at = canonical_host(&result.host).zip(result.port);
                let Some(service) = at.as_ref().and_then(|(h, p)| map.get(&(h.clone(), *p))) else {
                    t.skip(1, at.map(|(h, p)| origin(&h, p)));
                    continue;
                };
                let service = *service;
                insert_once(
                    tx,
                    "tls_results",
                    id,
                    service,
                    &to_json(result.as_ref())?,
                    now_us,
                )?;
                t.out.tls = t.out.tls.saturating_add(1);
                t.services.insert(service);
                if let Some((h, p)) = at {
                    t.entry(&h, Some(p));
                }
            }
            Discovery::Smb(result) => {
                t.relevant = true;
                if result.is_empty() {
                    t.skip(1, None);
                    continue;
                }
                let at = canonical_host(&result.host).zip(result.port);
                let Some(service) = at.as_ref().and_then(|(h, p)| map.get(&(h.clone(), *p))) else {
                    t.skip(1, at.map(|(h, p)| origin(&h, p)));
                    continue;
                };
                let service = *service;
                insert_once(
                    tx,
                    "smb_results",
                    id,
                    service,
                    &to_json(result.as_ref())?,
                    now_us,
                )?;
                t.out.smb = t.out.smb.saturating_add(1);
                t.services.insert(service);
                if let Some((h, p)) = at {
                    t.entry(&h, Some(p));
                }
            }
            Discovery::Dropped { count, reason, .. } if for_map => {
                t.relevant = true;
                match reason {
                    DropReason::Invalid | DropReason::Capped => t.skip(*count, None),
                }
            }
            // MAP-SRC: listings and downloads come only from browse jobs,
            // which are always linked to their service.
            Discovery::Dropped { .. }
            | Discovery::Host { .. }
            | Discovery::OpenPort { .. }
            | Discovery::Note { .. }
            | Discovery::RemoteListing(_)
            | Discovery::RemoteRoots(_)
            | Discovery::Download(_) => {}
        }
    }
    if !t.relevant {
        return Ok(None);
    }
    t.out.services = u32::try_from(t.services.len()).unwrap_or(u32::MAX);
    t.out.skipped_origins = OriginCount::top(t.skipped);
    Ok(Some(t.out))
}

/// `host:port`, an IPv6 address bracketed.
fn origin(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

/// Whether name `n` is one of the job's hosts or under one of them
/// (`a.shop.test` under `shop.test`; an address matches only itself).
fn under_aimed(n: &str, aimed: &HashSet<String>) -> bool {
    aimed.contains(n)
        || aimed
            .iter()
            .any(|d| validate::ip(d).is_err() && n.ends_with(&format!(".{d}")))
}

/// The service URL `u` goes under: the one whose host owns its address
/// or name on its port, else (an origin of a host the job was aimed at)
/// a new one on a found or new host. `None`: skipped.
fn url_service(
    tx: &Transaction<'_>,
    job: JobId,
    u: &HttpUrl,
    aimed: &HashSet<String>,
    map: &mut ServiceMap,
    now_us: i64,
    t: &mut Tally,
) -> AssetsResult<Option<i64>> {
    let key = (u.host.clone(), u.port);
    if let Some(&id) = map.get(&key) {
        return Ok(Some(id));
    }
    if !aimed.contains(&u.host) {
        return Ok(None);
    }
    let Some(host) = host_for(tx, job, &u.host, now_us, t)? else {
        return Ok(None);
    };
    let https = u.scheme.as_str() == "https";
    let added = tx
        .prepare_cached(
            "INSERT OR IGNORE INTO services (host, proto, port, state, name, tunnel, cpe,
                 scripts, first_seen_us, last_seen_us, last_import, source)
             VALUES (?, 'tcp', ?, 'open', ?, ?, '[]', '[]', ?, ?, NULL, ?)",
        )?
        .execute(params![
            host,
            u.port,
            if https { "https" } else { "http" },
            https.then_some("ssl"),
            now_us,
            now_us,
            JOB_SOURCE,
        ])?;
    let id: i64 = tx
        .prepare_cached("SELECT id FROM services WHERE host = ? AND proto = 'tcp' AND port = ?")?
        .query_row(params![host, u.port], |r| r.get(0))?;
    if added == 1 {
        t.out.services_new = t.out.services_new.saturating_add(1);
    }
    map.insert(key, id);
    Ok(Some(id))
}

/// Files subfinder name `n` (validated) as a host of its own, or on the
/// host that already has it.
fn file_name(
    tx: &Transaction<'_>,
    job: JobId,
    n: &str,
    now_us: i64,
    t: &mut Tally,
) -> AssetsResult<()> {
    if host_for(tx, job, n, now_us, t)?.is_some() && t.names.insert(n.to_owned()) {
        t.out.names = t.out.names.saturating_add(1);
        t.entry(n, None);
    }
    Ok(())
}

/// The asset host `host` (canonical address or validated name) is: found
/// by key, address or validated name, else added (state `up`, no import:
/// a later scan of it is the newer word). Links it to `job`.
fn host_for(
    tx: &Transaction<'_>,
    job: JobId,
    host: &str,
    now_us: i64,
    t: &mut Tally,
) -> AssetsResult<Option<i64>> {
    let ip = validate::ip(host).ok().map(|ip| ip.to_canonical());
    let name = match ip {
        Some(_) => None,
        None => match validate::hostname(host) {
            Ok(n) => Some(n),
            Err(_) => return Ok(None),
        },
    };
    let key = match (&ip, &name) {
        (Some(ip), _) => format!("ip:{ip}"),
        (None, Some(n)) => format!("name:{n}"),
        (None, None) => return Ok(None),
    };
    let mut found = find_host(tx, &key, ip)?.map(|(id, _)| id);
    if let (None, Some(n)) = (found, &name) {
        found = tx
            .prepare_cached(
                "SELECT host FROM host_names WHERE name = ? AND validated = 1
                 ORDER BY host LIMIT 1",
            )?
            .query_row([n], |r| r.get(0))
            .optional()?;
    }
    let id = match found {
        Some(id) => id,
        None => {
            tx.prepare_cached(
                "INSERT INTO hosts (key, state, first_seen_us, last_seen_us, last_import,
                     last_scan_us)
                 VALUES (?, 'up', ?, ?, NULL, 0)",
            )?
            .execute(params![key, now_us, now_us])?;
            let id = tx.last_insert_rowid();
            if let Some(ip) = &ip {
                tx.prepare_cached(
                    "INSERT OR IGNORE INTO host_addresses (host, addr) VALUES (?, ?)",
                )?
                .execute(params![id, ip.to_string()])?;
            }
            t.out.hosts_new = t.out.hosts_new.saturating_add(1);
            id
        }
    };
    if let Some(n) = &name {
        // A name the host already has (from a scan, a certificate) keeps
        // its source; this adds the job's only when it is new to it.
        let known: bool = tx
            .prepare_cached(
                "SELECT 1 FROM host_names WHERE host = ? AND name = ? AND validated = 1",
            )?
            .query_row(params![id, n], |_| Ok(()))
            .optional()?
            .is_some();
        if !known {
            tx.prepare_cached(
                "INSERT OR IGNORE INTO host_names (host, name, source, validated)
                 VALUES (?, ?, 'job', 1)",
            )?
            .execute(params![id, n])?;
        }
    }
    tx.prepare_cached("INSERT OR IGNORE INTO job_hosts (job, host) VALUES (?, ?)")?
        .execute(params![job.0, id])?;
    Ok(Some(id))
}

/// Inserts one TLS or SMB result of `job` under `service` unless the job
/// filed that same result there before; true when it was inserted.
fn insert_once(
    tx: &Transaction<'_>,
    table: &str,
    job: JobId,
    service: i64,
    body: &str,
    at_us: i64,
) -> AssetsResult<bool> {
    // `table` is one of two literals above, never input.
    let there = tx
        .prepare_cached(&format!(
            "SELECT 1 FROM {table} WHERE job = ? AND service = ? AND body = ?"
        ))?
        .query_row(params![job.0, service, body], |_| Ok(()))
        .optional()?
        .is_some();
    if there {
        return Ok(false);
    }
    tx.prepare_cached(&format!(
        "INSERT INTO {table} (job, service, body, at_us) VALUES (?, ?, ?, ?)"
    ))?
    .execute(params![job.0, service, body, at_us])?;
    Ok(true)
}
