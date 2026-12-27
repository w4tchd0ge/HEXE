//! Which of a job's results it was the first to find.
//!
//! Read from what the project already keeps, nothing is stored for it: a
//! port is new when no earlier import saw it open on that address and
//! nothing else had put the service in the Map; a URL is new when its row
//! dates from this job. What the project cannot tell (another kind of
//! result, a result that was not filed, a job whose output went nowhere) has
//! no answer rather than a guess.

use std::collections::{HashMap, HashSet};

use rusqlite::{params, Connection};

use super::results::canonical_host;
use super::{to_micros, AssetsResult};
use crate::assets::validate;
use crate::jobs::{JobImport, JobSummary};
use crate::tools::Discovery;

/// Most results of one job that are looked up; later ones have no answer.
const MAX_LOOKUPS: usize = 5_000;

/// For each of `parsed`, whether job `job` was the first to find it.
pub(super) fn fresh(
    conn: &Connection,
    job: &JobSummary,
    parsed: &[Discovery],
) -> AssetsResult<Vec<Option<bool>>> {
    if !job.state.is_finished() {
        return Ok(Vec::new());
    }
    // An import of the same output again is not this job's own.
    let import = match &job.import {
        Some(JobImport::Imported { import_id, .. }) => Some(*import_id),
        _ => None,
    };
    let since = to_micros(job.queued);
    // Only a job that filed its URLs is compared with what is filed.
    let wanted: HashSet<String> = parsed
        .iter()
        .take(MAX_LOOKUPS)
        .filter(|_| job.import.is_some())
        .filter_map(|d| match d {
            Discovery::Url { url, .. } => validate::http_url(url).ok().map(|u| u.to_string()),
            _ => None,
        })
        .collect();
    let urls = first_seen(conn, &wanted)?;
    let mut ports: HashMap<(String, String), HashMap<u16, bool>> = HashMap::new();
    let mut out = Vec::with_capacity(parsed.len().min(MAX_LOOKUPS));
    for d in parsed.iter().take(MAX_LOOKUPS) {
        out.push(match d {
            Discovery::OpenPort {
                host, port, proto, ..
            } => {
                let (Some(import), Some(host)) = (import, canonical_host(host)) else {
                    out.push(None);
                    continue;
                };
                let key = (host, proto.clone());
                if !ports.contains_key(&key) {
                    let found = ports_of(conn, import, &key.0, &key.1)?;
                    ports.insert(key.clone(), found);
                }
                ports.get(&key).and_then(|p| p.get(port)).copied()
            }
            Discovery::Url { url, .. } => validate::http_url(url)
                .ok()
                .and_then(|u| urls.get(&u.to_string()))
                .map(|first| *first >= since),
            _ => None,
        });
    }
    if out.iter().all(Option::is_none) {
        out.clear();
    }
    Ok(out)
}

/// When each of `wanted` was first filed. One pass over the table: there is
/// no index on the URL alone, so a query per URL would be a pass each.
fn first_seen(conn: &Connection, wanted: &HashSet<String>) -> AssetsResult<HashMap<String, i64>> {
    let mut out: HashMap<String, i64> = HashMap::new();
    if wanted.is_empty() {
        return Ok(out);
    }
    let mut stmt = conn.prepare_cached("SELECT url, first_seen_us FROM discovered_urls")?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        let url: String = r.get(0)?;
        if wanted.contains(&url) {
            let at: i64 = r.get(1)?;
            out.entry(url)
                .and_modify(|t| *t = (*t).min(at))
                .or_insert(at);
        }
    }
    Ok(out)
}

/// The ports import `import` saw on `host` (an address or a name the Map
/// has), and whether it was the first to see each open.
fn ports_of(
    conn: &Connection,
    import: i64,
    host: &str,
    proto: &str,
) -> AssetsResult<HashMap<u16, bool>> {
    let mut stmt = conn.prepare_cached(
        "SELECT s.port, s.source IS NULL AND NOT EXISTS (
                 SELECT 1 FROM observations e
                 WHERE e.service = s.id AND e.import < ?1 AND e.state = 'open')
         FROM observations o JOIN services s ON s.id = o.service
         WHERE o.import = ?1 AND s.proto = ?3 AND (
             s.host IN (SELECT host FROM host_addresses WHERE addr = ?2)
             OR s.host IN (SELECT host FROM host_names WHERE name = ?2 AND validated = 1))",
    )?;
    let rows = stmt.query_map(params![import, host, proto], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?))
    })?;
    let mut out = HashMap::new();
    for row in rows {
        let (port, first) = row?;
        if let Ok(port) = u16::try_from(port) {
            out.insert(port, first);
        }
    }
    Ok(out)
}
