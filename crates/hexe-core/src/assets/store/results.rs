//! Job results under their service (S5): `discovered_urls` (ffuf hits)
//! and `tls_results` (sslscan reports); S7 adds `smb_results` (nxc).
//!
//! [`link`] runs inside [`AssetStore::finish_job`]'s transaction, so a
//! job's row and its results are stored together or not at all. Only a
//! job linked to a service files results. A URL is kept only if it passes
//! [`validate::http_url`] **and** points at the service: its host is one
//! of the host's addresses or validated names and its port is the
//! service's. Anything else a tool reported (a redirect target, a URL a
//! tampered report made up) stays in the job's own results only. A TLS
//! result is kept only if its host and port are the service's too, and so
//! is an SMB result.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use rusqlite::{params, OptionalExtension, Transaction};

use super::api::source_label;
use super::{corrupt_owned, from_json, from_micros, lock, run_blocking, to_json, AssetStore};
use super::{AssetsResult, Inner};
use crate::assets::model::{DiscoveredUrl, ImportId, OriginCount, ServiceId};
use crate::assets::smb::SmbRecord;
use crate::assets::tls::TlsRecord;
use crate::assets::validate;
use crate::graph::world::Method;
use crate::jobs::JobId;
use crate::surface::DiscoveredNode;
use crate::tools::{Discovery, DropReason};

/// Most URLs kept per service (later new ones are dropped; known ones
/// still update).
pub const MAX_URLS_PER_SERVICE: usize = 10_000;
/// Most TLS results [`AssetStore::tls_results`] returns (newest first).
pub const MAX_TLS_RESULTS: usize = 20;
/// Most SMB results [`AssetStore::smb_results`] returns (newest first).
pub const MAX_SMB_RESULTS: usize = 50;

/// What [`link`] filed.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct Linked {
    pub urls: usize,
    pub tls: usize,
    pub smb: usize,
    /// Remote tree listings merged (MAP-SRC).
    pub listings: usize,
    /// Downloads recorded (MAP-SRC).
    pub downloads: usize,
    pub refused: usize,
    /// ffuf hits: what became of them (L4, QA-176).
    pub hits: UrlTally,
}

/// What became of one ffuf run's hits on a service (L4, QA-176): kept,
/// or dropped as invalid (the parser's and [`validate::http_url`]'s),
/// for another host or port, or over a cap (the report's
/// [`crate::tools::ffuf::MAX_FFUF_HITS`] or [`MAX_URLS_PER_SERVICE`]).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct UrlTally {
    /// The job.
    pub job_id: Option<JobId>,
    /// Hits filed under the service (new or updated).
    pub kept: u64,
    /// Malformed entries or URLs that failed validation.
    pub invalid: u64,
    /// URLs for another host or port.
    pub foreign: u64,
    /// Hits over a cap.
    pub capped: u64,
    /// The hosts behind [`Self::foreign`] (`app.test:443`), the biggest
    /// first, at most [`crate::assets::MAX_NAMED_ORIGINS`] (L8, L1/L4 UX request).
    pub foreign_hosts: Vec<OriginCount>,
}

impl UrlTally {
    /// Hits the run reported (kept and dropped).
    pub fn found(&self) -> u64 {
        self.kept + self.dropped()
    }

    /// Hits dropped for any reason.
    pub fn dropped(&self) -> u64 {
        self.invalid + self.foreign + self.capped
    }
}

/// `host:port` of a validated URL, IPv6 bracketed (`[2001:db8::1]:443`).
pub(super) fn host_port(u: &validate::HttpUrl) -> String {
    if u.host.contains(':') {
        format!("[{}]:{}", u.host, u.port)
    } else {
        format!("{}:{}", u.host, u.port)
    }
}

/// `host` (as a tool printed it, maybe bracketed) in canonical form, if
/// it is an address or a valid name.
pub(super) fn canonical_host(host: &str) -> Option<String> {
    let h = host.trim();
    let h = h
        .strip_prefix('[')
        .and_then(|x| x.strip_suffix(']'))
        .unwrap_or(h);
    validate::ip(h)
        .map(|ip| ip.to_string())
        .or_else(|_| validate::hostname(h))
        .ok()
}

/// What a URL's host must be to belong to host `host`: its addresses and
/// validated names, in canonical form ([`link`]'s match, shared with the
/// ffuf import, L8).
pub(super) fn names_of(tx: &Transaction<'_>, host: i64) -> AssetsResult<HashSet<String>> {
    let mut names: HashSet<String> = HashSet::new();
    let mut stmt = tx.prepare_cached("SELECT addr FROM host_addresses WHERE host = ?")?;
    for a in stmt.query_map([host], |r| r.get::<_, String>(0))? {
        // Stored canonical; parse again so the comparison is too.
        if let Ok(ip) = validate::ip(&a?) {
            names.insert(ip.to_string());
        }
    }
    let mut stmt =
        tx.prepare_cached("SELECT name FROM host_names WHERE host = ? AND validated = 1")?;
    for n in stmt.query_map([host], |r| r.get::<_, String>(0))? {
        if let Ok(n) = validate::hostname(&n?) {
            names.insert(n);
        }
    }
    Ok(names)
}

/// Files job `job`'s `parsed` results under its service (if it has one).
pub(super) fn link(
    tx: &Transaction<'_>,
    job: i64,
    parsed: &[Discovery],
    at_us: i64,
) -> AssetsResult<Linked> {
    let mut out = Linked::default();
    let service: Option<i64> = tx
        .query_row("SELECT service FROM jobs WHERE id = ?", [job], |r| r.get(0))
        .optional()?
        .flatten();
    let Some(service) = service else {
        return Ok(out);
    };
    let Some((host, port)) = tx
        .query_row(
            "SELECT host, port FROM services WHERE id = ?",
            [service],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
        )
        .optional()?
    else {
        return Ok(out);
    };
    let names = names_of(tx, host)?;
    let mut foreign: HashMap<String, u64> = HashMap::new();
    let mut counts = UrlCounts::new();
    // Lines left out of a list of hosts or names are not URL hits.
    let about_urls = parsed
        .iter()
        .filter(|d| d.is_result())
        .all(|d| matches!(d, Discovery::Url { .. }));
    // QA-212: a run that lists the same URL twice files it once (an upsert
    // updates the row), so the kept tally must match the rows and the tree
    // count. Count a URL as kept only the first time this run files it, as
    // the ffuf import path does (`kept: HashSet` in `store/ffuf.rs`).
    let mut seen: HashSet<String> = HashSet::new();
    for d in parsed {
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
                let Ok(u) = validate::http_url(url) else {
                    out.refused += 1;
                    out.hits.invalid += 1;
                    continue;
                };
                if i64::from(u.port) != port || !names.contains(&u.host) {
                    out.refused += 1;
                    out.hits.foreign += 1;
                    // Bounded: one entry per distinct origin of at most
                    // MAX_FFUF_HITS hits.
                    *foreign.entry(host_port(&u)).or_default() += 1;
                    continue;
                }
                let url = u.to_string();
                let hit = UrlHit {
                    url: &url,
                    status: *status,
                    length: *length,
                    words: *words,
                    lines: *lines,
                    content_type: content_type.as_deref(),
                    redirect: redirect.as_deref(),
                };
                if !upsert_url(tx, service, &hit, (Some(job), None), at_us, &mut counts)? {
                    out.refused += 1;
                    out.hits.capped += 1;
                    continue;
                }
                // A duplicate within this run updated the row but is not a
                // second kept URL (QA-212).
                if seen.insert(url) {
                    out.urls += 1;
                    out.hits.kept += 1;
                }
            }
            Discovery::Dropped { count, reason, .. } if about_urls => match reason {
                DropReason::Invalid => out.hits.invalid += count,
                DropReason::Capped => out.hits.capped += count,
            },
            Discovery::Tls(result) => {
                // Only a scan of this service's own host and port: a
                // report naming another endpoint (several targets, or
                // markup a scanned certificate smuggled into the XML)
                // must not pose as this service's TLS result.
                let ours = canonical_host(&result.host).is_some_and(|h| names.contains(&h))
                    && result.port.map(i64::from) == Some(port);
                if !ours {
                    out.refused += 1;
                    continue;
                }
                tx.execute(
                    "INSERT INTO tls_results (job, service, body, at_us) VALUES (?, ?, ?, ?)",
                    params![job, service, to_json(result.as_ref())?, at_us],
                )?;
                out.tls += 1;
            }
            Discovery::Smb(result) => {
                // S7: as for TLS, only this service's own host and port.
                let ours = canonical_host(&result.host).is_some_and(|h| names.contains(&h))
                    && result.port.map(i64::from) == Some(port);
                if !ours || result.is_empty() {
                    out.refused += 1;
                    continue;
                }
                tx.execute(
                    "INSERT INTO smb_results (job, service, body, at_us) VALUES (?, ?, ?, ?)",
                    params![job, service, to_json(result.as_ref())?, at_us],
                )?;
                out.smb += 1;
                // MAP-SRC: a share table makes the shares roots of the
                // remote tree, with what this login may do on each.
                if let (Some(shares), Some(who)) = (&result.shares, &result.shares_as) {
                    crate::rtree::store::file_shares(
                        tx,
                        ServiceId(service),
                        shares,
                        &who.identity(),
                        Some(JobId(job)),
                        at_us,
                    )?;
                }
            }
            Discovery::RemoteListing(filed) => {
                // MAP-SRC: only a listing of this service's own host and
                // port, as for TLS and SMB results.
                let ours = canonical_host(&filed.host).is_some_and(|h| names.contains(&h))
                    && i64::from(filed.port) == port;
                let root = if ours {
                    crate::rtree::store::ensure_root(
                        tx,
                        ServiceId(service),
                        filed.tree,
                        &filed.root,
                        at_us,
                    )?
                } else {
                    None
                };
                let Some(root) = root else {
                    out.refused += 1;
                    continue;
                };
                crate::rtree::store::apply(
                    tx,
                    root,
                    &filed.listing,
                    Some(JobId(job)),
                    None,
                    at_us,
                )?;
                out.listings += 1;
            }
            Discovery::RemoteRoots(found) => {
                // MAP-SRC2: only roots of this service's own host. The
                // port must be the service's too, except for NFS: nxc is
                // pointed at the portmapper and prints the port it ended
                // on, which need not be the row the run was started from.
                let ours = canonical_host(&found.host).is_some_and(|h| names.contains(&h))
                    && (i64::from(found.port) == port
                        || found.tree == crate::rtree::RootKind::NfsExport);
                let listable = matches!(
                    found.tree,
                    crate::rtree::RootKind::NfsExport | crate::rtree::RootKind::Ftp
                );
                if !ours || !listable || found.roots.is_empty() {
                    out.refused += 1;
                    continue;
                }
                crate::rtree::store::file_roots(
                    tx,
                    ServiceId(service),
                    found.tree,
                    &found.roots,
                    &found.identity,
                    Some(JobId(job)),
                    at_us,
                )?;
            }
            Discovery::Download(d) => {
                let ours = canonical_host(&d.host).is_some_and(|h| names.contains(&h))
                    && i64::from(d.port) == port;
                let kept = ours
                    && crate::rtree::store::record_download(
                        tx,
                        ServiceId(service),
                        d,
                        Some(JobId(job)),
                        at_us,
                    )?
                    .is_some();
                if kept {
                    out.downloads += 1;
                } else {
                    out.refused += 1;
                }
            }
            _ => {}
        }
    }
    out.hits.foreign_hosts = OriginCount::top(foreign);
    Ok(out)
}

/// How many URLs each service has, counted once per transaction: counting
/// again for every new URL held the store's lock for up to
/// [`MAX_URLS_PER_SERVICE`] rows a time.
pub(super) type UrlCounts = HashMap<i64, i64>;

/// Upserts one ffuf hit as a discovered URL of `service` (`url` is
/// canonical). `job` or `import` names who filed it. Returns `false` when
/// the URL is new and the service is at [`MAX_URLS_PER_SERVICE`].
pub(super) fn upsert_url(
    tx: &Transaction<'_>,
    service: i64,
    hit: &UrlHit<'_>,
    by: (Option<i64>, Option<i64>),
    at_us: i64,
    counts: &mut UrlCounts,
) -> AssetsResult<bool> {
    let known: bool = tx
        .prepare_cached("SELECT 1 FROM discovered_urls WHERE service = ? AND url = ?")?
        .query_row(params![service, hit.url], |_| Ok(()))
        .optional()?
        .is_some();
    if !known {
        let count = match counts.entry(service) {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => e.insert(
                tx.prepare_cached("SELECT count(*) FROM discovered_urls WHERE service = ?")?
                    .query_row([service], |r| r.get(0))?,
            ),
        };
        if *count >= i64::try_from(MAX_URLS_PER_SERVICE).unwrap_or(i64::MAX) {
            return Ok(false);
        }
        *count += 1;
    }
    let to_i64 = |v: Option<u64>| v.and_then(|n| i64::try_from(n).ok());
    tx.prepare_cached(
        "INSERT INTO discovered_urls (service, url, status, length, words, lines,
             content_type, redirect, job, import, first_seen_us, last_seen_us)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (service, url) DO UPDATE SET status = excluded.status,
             length = excluded.length, words = excluded.words,
             lines = excluded.lines, content_type = excluded.content_type,
             redirect = excluded.redirect, job = excluded.job, import = excluded.import,
             last_seen_us = excluded.last_seen_us",
    )?
    .execute(params![
        service,
        hit.url,
        hit.status.map(i64::from),
        to_i64(hit.length),
        to_i64(hit.words),
        to_i64(hit.lines),
        hit.content_type,
        hit.redirect,
        by.0,
        by.1,
        at_us,
        at_us,
    ])?;
    Ok(true)
}

/// One ffuf hit's fields, for [`upsert_url`].
pub(super) struct UrlHit<'a> {
    pub url: &'a str,
    pub status: Option<u16>,
    pub length: Option<u64>,
    pub words: Option<u64>,
    pub lines: Option<u64>,
    pub content_type: Option<&'a str>,
    pub redirect: Option<&'a str>,
}

fn url_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<DiscoveredUrl> {
    let u64_of = |v: Option<i64>| v.and_then(|n| u64::try_from(n).ok());
    Ok(DiscoveredUrl {
        id: r.get(0)?,
        service_id: ServiceId(r.get(1)?),
        url: r.get(2)?,
        status: r
            .get::<_, Option<i64>>(3)?
            .and_then(|s| u16::try_from(s).ok()),
        length: u64_of(r.get(4)?),
        words: u64_of(r.get(5)?),
        lines: u64_of(r.get(6)?),
        content_type: r.get(7)?,
        redirect: r.get(8)?,
        job_id: r.get::<_, Option<i64>>(9)?.map(JobId),
        import_id: r.get::<_, Option<i64>>(12)?.map(ImportId),
        described: r
            .get::<_, Option<String>>(13)?
            .map(|m| m.split(',').map(str::to_owned).collect())
            .unwrap_or_default(),
        first_seen: from_micros(r.get(10)?),
        last_seen: from_micros(r.get(11)?),
    })
}

fn load_urls(inner: &Inner, service: ServiceId) -> AssetsResult<Vec<DiscoveredUrl>> {
    let conn = lock(&inner.conn);
    let mut stmt = conn.prepare(
        "SELECT id, service, url, status, length, words, lines, content_type, redirect, job,
             first_seen_us, last_seen_us, import,
             (SELECT group_concat(method) FROM api_operations o WHERE o.url = discovered_urls.id)
         FROM discovered_urls WHERE service = ? ORDER BY url LIMIT ?",
    )?;
    let limit = i64::try_from(MAX_URLS_PER_SERVICE).unwrap_or(i64::MAX);
    let rows = stmt.query_map(params![service.0, limit], url_row)?;
    let mut urls = rows.collect::<Result<Vec<_>, _>>()?;
    // `/p2` before `/p10` (QA-176).
    urls.sort_by(|a, b| natural_cmp(&a.url, &b.url));
    Ok(urls)
}

/// Orders `a` and `b` with runs of ASCII digits compared as numbers
/// (`/p2` < `/p10`), the rest byte-wise; equal numbers with more leading
/// zeros sort after, and fully equal keys fall back to the plain order.
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    /// The leading run of digits of `s` and the rest.
    fn digits(s: &[u8]) -> (&[u8], &[u8]) {
        let n = s.iter().take_while(|d| d.is_ascii_digit()).count();
        s.split_at(n)
    }
    let (mut x, mut y) = (a.as_bytes(), b.as_bytes());
    loop {
        match (x.first(), y.first()) {
            (Some(cx), Some(cy)) if cx.is_ascii_digit() && cy.is_ascii_digit() => {
                let (nx, rx) = digits(x);
                let (ny, ry) = digits(y);
                let strip = |n: &[u8]| -> usize { n.iter().take_while(|d| **d == b'0').count() };
                let (tx, ty) = (nx.split_at(strip(nx)).1, ny.split_at(strip(ny)).1);
                let ord = tx
                    .len()
                    .cmp(&ty.len())
                    .then_with(|| tx.cmp(ty))
                    .then_with(|| nx.len().cmp(&ny.len()));
                if ord != Ordering::Equal {
                    return ord;
                }
                (x, y) = (rx, ry);
            }
            (Some(cx), Some(cy)) => {
                if cx != cy {
                    return cx.cmp(cy);
                }
                (x, y) = (x.split_at(1).1, y.split_at(1).1);
            }
            _ => return x.len().cmp(&y.len()).then_with(|| a.cmp(b)),
        }
    }
}

/// What became of the hits of the newest ffuf run on `service`.
fn load_tally(inner: &Inner, service: ServiceId) -> AssetsResult<Option<UrlTally>> {
    let conn = lock(&inner.conn);
    let row = conn
        .query_row(
            "SELECT id, urls_kept, urls_invalid, urls_foreign, urls_capped, urls_foreign_hosts
             FROM jobs
             WHERE service = ? AND urls_kept + urls_invalid + urls_foreign + urls_capped > 0
             ORDER BY id DESC LIMIT 1",
            [service.0],
            |r| {
                let n = |i: usize| -> rusqlite::Result<u64> {
                    Ok(u64::try_from(r.get::<_, i64>(i)?).unwrap_or(0))
                };
                Ok(UrlTally {
                    job_id: Some(JobId(r.get(0)?)),
                    kept: n(1)?,
                    invalid: n(2)?,
                    foreign: n(3)?,
                    capped: n(4)?,
                    // Only shown: an unreadable list is left out.
                    foreign_hosts: serde_json::from_str(&r.get::<_, String>(5)?)
                        .unwrap_or_default(),
                })
            },
        )
        .optional()?;
    Ok(row)
}

fn load_tls(inner: &Inner, service: ServiceId) -> AssetsResult<Vec<TlsRecord>> {
    let conn = lock(&inner.conn);
    let mut stmt = conn.prepare(
        "SELECT id, job, service, at_us, body FROM tls_results
         WHERE service = ? ORDER BY id DESC LIMIT ?",
    )?;
    let limit = i64::try_from(MAX_TLS_RESULTS).unwrap_or(i64::MAX);
    let rows = stmt.query_map(params![service.0, limit], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, String>(4)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, job, svc, at, body) = row?;
        let result = from_json(&body)
            .map_err(|_| corrupt_owned(format!("TLS result {id} does not decode")))?;
        out.push(TlsRecord {
            id,
            job_id: JobId(job),
            service_id: ServiceId(svc),
            at: from_micros(at),
            result,
        });
    }
    Ok(out)
}

fn load_smb(inner: &Inner, service: ServiceId) -> AssetsResult<Vec<SmbRecord>> {
    let conn = lock(&inner.conn);
    let mut stmt = conn.prepare(
        "SELECT id, job, service, at_us, body FROM smb_results
         WHERE service = ? ORDER BY id DESC LIMIT ?",
    )?;
    let limit = i64::try_from(MAX_SMB_RESULTS).unwrap_or(i64::MAX);
    let rows = stmt.query_map(params![service.0, limit], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, String>(4)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, job, svc, at, body) = row?;
        let result = from_json(&body)
            .map_err(|_| corrupt_owned(format!("SMB result {id} does not decode")))?;
        out.push(SmbRecord {
            id,
            job_id: JobId(job),
            service_id: ServiceId(svc),
            at: from_micros(at),
            result,
        });
    }
    Ok(out)
}

/// Longest path kept in a discovered URL's finding title.
const TITLE_PATH_CHARS: usize = 80;

impl DiscoveredUrl {
    /// The method to open it with when only an API description names it:
    /// `GET` if it is one of them, else the first in the Map's order.
    pub fn first_described(&self) -> Option<&str> {
        self.described
            .iter()
            .filter(|_| self.only_described())
            .map(String::as_str)
            .min_by(|a, b| crate::surface::method_order(a, b))
    }

    /// True when only an API description names it: no tool ever asked for
    /// it, and it may hold `{parameters}`.
    pub fn only_described(&self) -> bool {
        !self.described.is_empty() && self.status.is_none() && self.job_id.is_none()
    }

    /// A finding draft for this URL (L6 "Create finding from this"):
    /// title `Discovered /admin (403)`, severity Info, the URL as asset
    /// (with the service as `service_ref`), a Markdown-inert description
    /// of what ffuf saw, the tag `ffuf` and the job as origin. `None` when
    /// the URL does not validate or no job is recorded for it.
    pub fn finding_draft(&self, author: &str) -> Option<crate::findings::FindingDraft> {
        use crate::findings::{Asset, FindingDraft, Origin, OriginKind};
        let u = validate::http_url(&self.url).ok()?;
        let job = self.job_id?;
        let status = self
            .status
            .map_or_else(|| "no status".to_owned(), |s| s.to_string());
        let mut path: String = u.target.chars().take(TITLE_PATH_CHARS).collect();
        if u.target.chars().count() > TITLE_PATH_CHARS {
            path.push('…');
        }
        let mut d = FindingDraft::titled(format!("Discovered {path} ({status})"));
        d.assets.push(Asset {
            host: u.host.clone(),
            port: Some(u.port),
            scheme: Some(u.scheme.as_str().to_owned()),
            url: Some(u.to_string()),
            service_ref: Some(self.service_id.0.to_string()),
            ..Asset::default()
        });
        let n = |v: Option<u64>| v.map_or_else(|| "?".to_owned(), |n| n.to_string());
        let mut text = format!(
            "ffuf (job #{}) found {} on this service: status {status}, {} bytes, {} words, {} lines",
            job.0,
            crate::assets::tls::inert(&u.to_string()),
            n(self.length),
            n(self.words),
            n(self.lines),
        );
        if let Some(ct) = &self.content_type {
            text.push_str(&format!(", type {}", crate::assets::tls::inert(ct)));
        }
        if let Some(r) = &self.redirect {
            text.push_str(&format!(
                ", redirect to {}",
                crate::assets::tls::inert(&crate::assets::tls::cut_detail(r))
            ));
        }
        text.push_str(".\n");
        d.description = text;
        d.tags.insert("ffuf".to_owned());
        d.author = author.to_owned();
        d.origin = Some(Origin {
            kind: OriginKind::Job,
            reference: format!("Job #{}", job.0),
        });
        Some(d)
    }
}

/// Every stored discovered URL with its source label (U8, `map.md` G5):
/// the tool of the job that found it last, `ffuf import` or `API
/// description` for one an import filed; at most `cap` rows, oldest first, and whether more exist. No
/// schema change: the label is derived from `jobs.tool` and the
/// import's format.
fn load_discovered(inner: &Inner, cap: usize) -> AssetsResult<(Vec<DiscoveredNode>, bool)> {
    let conn = lock(&inner.conn);
    let mut stmt = conn.prepare(
        "SELECT d.url, d.status, j.tool, d.import, i.format,
             (SELECT group_concat(method) FROM api_operations o WHERE o.url = d.id)
         FROM discovered_urls d LEFT JOIN jobs j ON j.id = d.job
         LEFT JOIN imports i ON i.id = d.import ORDER BY d.id LIMIT ?",
    )?;
    let limit = i64::try_from(cap.saturating_add(1)).unwrap_or(i64::MAX);
    let rows = stmt.query_map(params![limit], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<i64>>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, Option<i64>>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, Option<String>>(5)?,
        ))
    })?;
    let mut out = Vec::new();
    let mut more = false;
    for row in rows {
        let (url, status, tool, import, format, methods) = row?;
        if out.len() >= cap {
            more = true;
            break;
        }
        let source = match (tool.filter(|t| !t.trim().is_empty()), import) {
            (Some(t), _) => t,
            (None, Some(_)) => source_label(format.as_deref()).to_owned(),
            (None, None) => "tool".to_owned(),
        };
        let status = status.and_then(|s| u16::try_from(s).ok());
        if let Some(mut n) = DiscoveredNode::from_url(&url, status, &source) {
            n.described = methods
                .iter()
                .flat_map(|m| m.split(','))
                .map(|m| Method::new(m.as_bytes()))
                .collect();
            out.push(n);
        }
    }
    Ok((out, more))
}

impl AssetStore {
    /// Every discovered URL as a surface node with its source label, in one
    /// bounded read (at most `cap`, and whether more exist; U8 G5).
    pub async fn discovered_nodes(&self, cap: usize) -> AssetsResult<(Vec<DiscoveredNode>, bool)> {
        let inner = std::sync::Arc::clone(&self.inner);
        run_blocking(move || load_discovered(&inner, cap)).await
    }

    /// The URLs found on `service`, by URL (at most
    /// [`MAX_URLS_PER_SERVICE`]).
    pub async fn discovered_urls(&self, service: ServiceId) -> AssetsResult<Vec<DiscoveredUrl>> {
        let inner = std::sync::Arc::clone(&self.inner);
        run_blocking(move || load_urls(&inner, service)).await
    }

    /// What became of the newest ffuf run's hits on `service` (L4), if
    /// one reported any.
    pub async fn url_tally(&self, service: ServiceId) -> AssetsResult<Option<UrlTally>> {
        let inner = std::sync::Arc::clone(&self.inner);
        run_blocking(move || load_tally(&inner, service)).await
    }

    /// The TLS results of `service`, newest first (at most
    /// [`MAX_TLS_RESULTS`]).
    pub async fn tls_results(&self, service: ServiceId) -> AssetsResult<Vec<TlsRecord>> {
        let inner = std::sync::Arc::clone(&self.inner);
        run_blocking(move || load_tls(&inner, service)).await
    }

    /// The nxc SMB results of `service`, newest first (at most
    /// [`MAX_SMB_RESULTS`]); fold them with
    /// [`crate::assets::SmbSummary::from_records`].
    pub async fn smb_results(&self, service: ServiceId) -> AssetsResult<Vec<SmbRecord>> {
        let inner = std::sync::Arc::clone(&self.inner);
        run_blocking(move || load_smb(&inner, service)).await
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::time::UNIX_EPOCH;

    use super::*;
    use crate::findings::{OriginKind, Severity};

    fn url(u: &str) -> DiscoveredUrl {
        DiscoveredUrl {
            import_id: None,
            described: Vec::new(),
            id: 1,
            service_id: ServiceId(12),
            url: u.to_owned(),
            status: Some(403),
            length: Some(1234),
            words: Some(10),
            lines: None,
            content_type: Some("text/html".to_owned()),
            redirect: Some("[x](javascript:alert(1))\u{1b}[2J".to_owned()),
            job_id: Some(JobId(7)),
            first_seen: UNIX_EPOCH,
            last_seen: UNIX_EPOCH,
        }
    }

    #[test]
    fn a_discovered_url_makes_an_inert_finding_draft() {
        let d = url("https://www.example/admin?a=*b*")
            .finding_draft("tester")
            .unwrap();
        assert_eq!(d.title, "Discovered /admin?a=*b* (403)");
        assert_eq!(d.severity, Severity::Info);
        let a = &d.assets[0];
        assert_eq!(
            (
                a.host.as_str(),
                a.port,
                a.scheme.as_deref(),
                a.service_ref.as_deref()
            ),
            ("www.example", Some(443), Some("https"), Some("12"))
        );
        assert_eq!(a.url.as_deref(), Some("https://www.example/admin?a=*b*"));
        assert!(
            d.description.starts_with("ffuf (job #7) found "),
            "{}",
            d.description
        );
        // Tool text cannot form links, emphasis or escapes.
        assert!(!d.description.contains("[x]("), "{}", d.description);
        assert!(!d.description.contains("*b*"), "{}", d.description);
        assert!(!d.description.contains('\u{1b}'));
        assert!(d.description.contains("? lines"));
        assert_eq!(d.origin.as_ref().map(|o| o.kind), Some(OriginKind::Job));
        assert!(d.tags.contains("ffuf"));
        // No job, or a URL that does not validate: no draft.
        let mut u = url("https://www.example/");
        u.job_id = None;
        assert!(u.finding_draft("").is_none());
        assert!(url("not a url").finding_draft("").is_none());
        let long = format!("https://www.example/{}", "a".repeat(200));
        let t = url(&long).finding_draft("").unwrap().title;
        assert!(t.contains('…') && t.chars().count() < 100, "{t}");
    }
}
