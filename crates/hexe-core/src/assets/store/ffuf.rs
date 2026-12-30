//! ffuf JSON imports (L8): a report run outside hexe, filed by origin.
//!
//! Each hit's URL passes [`validate::http_url`] (the parser's check, run
//! again) and goes under the TCP service whose host owns the URL's
//! address or validated name on the URL's port: the match job results use
//! ([`super::results::names_of`]); with several, the oldest service. An
//! origin that matches no service is asked about first
//! ([`OriginPolicy::Ask`]); one the tester adds becomes a host (found by
//! address or validated name, else new) and a service `open`, named by the
//! scheme (`https` with `tunnel=ssl`), source `ffuf import`. Hits on the
//! other origins are counted as skipped and their origins named on the
//! import. The import row keeps ffuf's command line masked like a job's
//! ([`crate::tools::redact_ffuf_command_line`], the jobs masking); the same bytes twice are a
//! duplicate, like a scan.

use std::collections::{HashMap, HashSet};

use rusqlite::{params, OptionalExtension, Transaction};
use sha2::{Digest, Sha256};

use super::results::{names_of, upsert_url, UrlCounts, UrlHit};
use super::{
    corrupt, find_host, find_import, lock, now_trunc, to_json, to_micros, AssetsError,
    AssetsResult, ImportSource, Inner, Single,
};
use crate::assets::batch::{OriginPolicy, UnmatchedOrigin};
use crate::assets::model::{
    ImportCounts, ImportFormat, ImportOutcome, OriginCount, MAX_NAMED_ORIGINS,
};
use crate::assets::sniff::{decode_utf16, sniff, text_encoding, Encoding, Sniffed};
use crate::assets::validate::{self, HttpUrl};
use crate::tools::ToolError;
use crate::tools::{parse_ffuf_json, redact_ffuf_command_line, FfufReport};

/// What a service added from an ffuf report is marked with.
pub const FFUF_SOURCE: &str = "ffuf import";

/// `(canonical host, port)` → the TCP service a URL there belongs to.
pub(super) type ServiceMap = HashMap<(String, u16), i64>;

/// Every TCP service by each of its host's addresses and validated names
/// (the oldest service wins a shared name).
pub(super) fn service_map(tx: &Transaction<'_>) -> AssetsResult<ServiceMap> {
    let rows: Vec<(i64, i64, i64)> = {
        let mut stmt =
            tx.prepare("SELECT id, host, port FROM services WHERE proto = 'tcp' ORDER BY id")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        rows.collect::<Result<_, _>>()?
    };
    let mut names: HashMap<i64, HashSet<String>> = HashMap::new();
    let mut map = ServiceMap::new();
    for (id, host, port) in rows {
        let Ok(port) = u16::try_from(port) else {
            continue;
        };
        if let std::collections::hash_map::Entry::Vacant(e) = names.entry(host) {
            e.insert(names_of(tx, host)?);
        }
        for n in names.get(&host).into_iter().flatten() {
            map.entry((n.clone(), port)).or_insert(id);
        }
    }
    Ok(map)
}

/// The parser's error as an import refusal.
fn parse_reason(e: &ToolError) -> AssetsError {
    match e {
        ToolError::Parse { message, .. } => {
            AssetsError::Parse(format!("cannot read this ffuf JSON · {message}"))
        }
        other => AssetsError::Parse(other.to_string()),
    }
}

/// `bytes` as UTF-8 text (UTF-16 decoded), like a scan file.
fn text_of(bytes: &[u8]) -> AssetsResult<std::borrow::Cow<'_, [u8]>> {
    Ok(match text_encoding(bytes) {
        Encoding::Utf16 { big_endian } => std::borrow::Cow::Owned(
            decode_utf16(bytes, big_endian)
                .ok_or_else(|| AssetsError::Parse("broken UTF-16 text".to_owned()))?
                .into_bytes(),
        ),
        _ => std::borrow::Cow::Borrowed(bytes),
    })
}

/// The origins of `report`'s hits that match no service in `map`, the
/// biggest first.
fn unmatched_in(report: &FfufReport, map: &ServiceMap) -> Vec<UnmatchedOrigin> {
    let mut out: Vec<UnmatchedOrigin> = Vec::new();
    let mut at: HashMap<(String, u16), usize> = HashMap::new();
    for hit in &report.results {
        let Ok(u) = validate::http_url(&hit.url) else {
            continue;
        };
        let key = (u.host.clone(), u.port);
        if map.contains_key(&key) {
            continue;
        }
        match at.get(&key).and_then(|&i| out.get_mut(i)) {
            Some(o) => o.urls = o.urls.saturating_add(1),
            None => {
                at.insert(key, out.len());
                out.push(UnmatchedOrigin {
                    https: u.scheme.as_str() == "https",
                    host: u.host,
                    port: u.port,
                    urls: 1,
                });
            }
        }
    }
    out.sort_by(|a, b| b.urls.cmp(&a.urls).then_with(|| a.label().cmp(&b.label())));
    out
}

/// The origins an ffuf file's hits would need asked about: none for
/// anything that is not a new, readable ffuf report (the import itself
/// says why it refuses those).
pub(super) fn unmatched(
    inner: &Inner,
    bytes: &[u8],
    again: bool,
) -> AssetsResult<Vec<UnmatchedOrigin>> {
    if bytes.len() as u64 > inner.options.max_file {
        return Ok(Vec::new());
    }
    let Ok(text) = text_of(bytes) else {
        return Ok(Vec::new());
    };
    if sniff(&text) != Sniffed::Scan(ImportFormat::FfufJson) {
        return Ok(Vec::new());
    }
    let sha256: [u8; 32] = Sha256::digest(bytes).into();
    if !again && find_import(&lock(&inner.conn), &sha256)?.is_some() {
        return Ok(Vec::new());
    }
    // Parsed without the lock: other readers keep going meanwhile.
    let Ok(report) = parse_ffuf_json(&text) else {
        return Ok(Vec::new());
    };
    let mut conn = lock(&inner.conn);
    // Read only; dropped (rolled back) at the end.
    let tx = conn.transaction()?;
    let map = service_map(&tx)?;
    Ok(unmatched_in(&report, &map))
}

/// Imports an ffuf report (`text` is UTF-8; `sha256` the file's hash).
pub(super) fn import(
    inner: &Inner,
    source: ImportSource,
    text: &[u8],
    sha256: [u8; 32],
    policy: &OriginPolicy,
    again: bool,
) -> AssetsResult<Single> {
    let report = parse_ffuf_json(text).map_err(|e| parse_reason(&e))?;
    let add: HashSet<(String, u16)> = match policy {
        OriginPolicy::Decided { add } => add.iter().cloned().collect(),
        OriginPolicy::Ask => HashSet::new(),
    };
    let mut conn = lock(&inner.conn);
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let prev = find_import(&tx, &sha256)?;
    if let (Some(prev), false) = (&prev, again) {
        return Ok(Single::Done(Box::new(ImportOutcome::Duplicate(
            prev.clone(),
        ))));
    }
    let mut map = service_map(&tx)?;
    if *policy == OriginPolicy::Ask && !unmatched_in(&report, &map).is_empty() {
        return Ok(Single::Ask);
    }
    let now = now_trunc();
    let now_us = to_micros(now);
    let mut name = source.name;
    crate::tools::nmap_cut(&mut name, 1024);
    // Never store a secret ffuf was given inline (`-H 'Authorization: …'`,
    // `-b session=…`): masked like a job's command line.
    let args = source
        .args
        .or_else(|| report.commandline.as_deref().map(redact_ffuf_command_line))
        .map(|mut a| {
            crate::tools::nmap_cut(&mut a, inner.options.limits.max_field);
            a
        });
    // Imported again (`again`): the same row, its counts replaced.
    let import = match prev {
        Some(p) => {
            tx.execute(
                "UPDATE imports SET imported_us = ?, nmap_args = ? WHERE id = ?",
                params![now_us, args, p.id.0],
            )?;
            p.id.0
        }
        None => {
            tx.execute(
                "INSERT INTO imports (file_name, sha256, format, nmap_args, imported_us)
                 VALUES (?, ?, ?, ?, ?)",
                params![
                    name,
                    sha256.as_slice(),
                    ImportFormat::FfufJson.as_str(),
                    args,
                    now_us,
                ],
            )?;
            tx.last_insert_rowid()
        }
    };
    let mut counts = ImportCounts {
        urls_invalid: u32::try_from(report.rejected).unwrap_or(u32::MAX),
        urls_capped: u32::try_from(report.over_cap).unwrap_or(u32::MAX),
        ..ImportCounts::default()
    };
    let mut services: HashSet<i64> = HashSet::new();
    let mut kept: HashSet<(i64, String)> = HashSet::new();
    let mut url_counts = UrlCounts::new();
    let mut skipped: HashMap<String, u64> = HashMap::new();
    for hit in &report.results {
        let Ok(u) = validate::http_url(&hit.url) else {
            counts.urls_invalid = counts.urls_invalid.saturating_add(1);
            continue;
        };
        let key = (u.host.clone(), u.port);
        let service = match map.get(&key) {
            Some(&id) => Some(id),
            None if add.contains(&key) => {
                let id = add_service(&tx, &u, import, now_us, FFUF_SOURCE, &mut counts)?;
                if let Some(id) = id {
                    map.insert(key, id);
                }
                id
            }
            None => None,
        };
        let Some(service) = service else {
            counts.urls_skipped = counts.urls_skipped.saturating_add(1);
            let origin = UnmatchedOrigin {
                https: u.scheme.as_str() == "https",
                host: u.host.clone(),
                port: u.port,
                urls: 0,
            };
            *skipped.entry(origin.label()).or_default() += 1;
            continue;
        };
        let url = u.to_string();
        let row = UrlHit {
            url: &url,
            status: hit.status,
            length: hit.length,
            words: hit.words,
            lines: hit.lines,
            content_type: hit.content_type.as_deref(),
            redirect: hit.redirect.as_deref(),
        };
        if upsert_url(
            &tx,
            service,
            &row,
            (None, Some(import)),
            now_us,
            &mut url_counts,
        )? {
            // Distinct URLs: a report listing one twice files it once.
            if kept.insert((service, url)) {
                counts.urls_kept = counts.urls_kept.saturating_add(1);
            }
            services.insert(service);
        } else {
            counts.urls_capped = counts.urls_capped.saturating_add(1);
        }
    }
    counts.urls_services = u32::try_from(services.len()).unwrap_or(u32::MAX);
    let origins = OriginCount::top(skipped);
    debug_assert!(origins.len() <= MAX_NAMED_ORIGINS);
    tx.execute(
        "UPDATE imports SET hosts_new = ?, services_new = ?, urls_kept = ?, urls_services = ?,
             urls_invalid = ?, urls_skipped = ?, urls_capped = ?, origins_skipped = ?
         WHERE id = ?",
        params![
            counts.hosts_new,
            counts.services_new,
            counts.urls_kept,
            counts.urls_services,
            counts.urls_invalid,
            counts.urls_skipped,
            counts.urls_capped,
            to_json(&origins)?,
            import,
        ],
    )?;
    let record = find_import(&tx, &sha256)?.ok_or_else(|| corrupt("import row vanished"))?;
    tx.commit()?;
    tracing::info!(
        import,
        urls_kept = counts.urls_kept,
        services = counts.urls_services,
        invalid = counts.urls_invalid,
        skipped = counts.urls_skipped,
        capped = counts.urls_capped,
        hosts_new = counts.hosts_new,
        services_new = counts.services_new,
        "ffuf report imported"
    );
    Ok(Single::Done(Box::new(ImportOutcome::Imported(record))))
}

/// Adds `u`'s origin as a service of `source` ("Add as service"): on the host that
/// owns its address or validated name, else on a new host; `None` when
/// its host is neither an address nor a valid name (never, for a URL that
/// passed [`validate::http_url`]).
pub(super) fn add_service(
    tx: &Transaction<'_>,
    u: &HttpUrl,
    import: i64,
    now_us: i64,
    source: &str,
    counts: &mut ImportCounts,
) -> AssetsResult<Option<i64>> {
    let ip = validate::ip(&u.host).ok().map(|ip| ip.to_canonical());
    let name = match ip {
        Some(_) => None,
        None => match validate::hostname(&u.host) {
            Ok(n) => Some(n),
            Err(_) => return Ok(None),
        },
    };
    let key = match (&ip, &name) {
        (Some(ip), _) => format!("ip:{ip}"),
        (None, Some(n)) => format!("name:{n}"),
        (None, None) => return Ok(None),
    };
    let mut host = find_host(tx, &key, ip)?.map(|(id, _)| id);
    if let (None, Some(n)) = (host, &name) {
        host = tx
            .prepare_cached(
                "SELECT host FROM host_names WHERE name = ? AND validated = 1
                 ORDER BY host LIMIT 1",
            )?
            .query_row([n], |r| r.get(0))
            .optional()?;
    }
    let (host, last_import) = match host {
        Some(id) => {
            // Its scans still speak for it: the new service counts as
            // seen in the host's last import.
            let last: Option<i64> = tx
                .prepare_cached("SELECT last_import FROM hosts WHERE id = ?")?
                .query_row([id], |r| r.get(0))?;
            (id, last)
        }
        None => {
            // last_scan_us 0: any later scan of it is the newer word.
            tx.prepare_cached(
                "INSERT INTO hosts (key, state, first_seen_us, last_seen_us, last_import,
                     last_scan_us)
                 VALUES (?, 'up', ?, ?, ?, 0)",
            )?
            .execute(params![key, now_us, now_us, import])?;
            let id = tx.last_insert_rowid();
            match (&ip, &name) {
                (Some(ip), _) => {
                    tx.prepare_cached(
                        "INSERT OR IGNORE INTO host_addresses (host, addr) VALUES (?, ?)",
                    )?
                    .execute(params![id, ip.to_string()])?;
                }
                (None, Some(n)) => {
                    tx.prepare_cached(
                        "INSERT OR IGNORE INTO host_names (host, name, source, validated)
                         VALUES (?, ?, 'import', 1)",
                    )?
                    .execute(params![id, n])?;
                }
                (None, None) => {}
            }
            counts.hosts_new = counts.hosts_new.saturating_add(1);
            (id, Some(import))
        }
    };
    let https = u.scheme.as_str() == "https";
    let scheme = if https { "https" } else { "http" };
    let added = tx
        .prepare_cached(
            "INSERT OR IGNORE INTO services (host, proto, port, state, name, tunnel, cpe,
                 scripts, first_seen_us, last_seen_us, last_import, source)
             VALUES (?, 'tcp', ?, 'open', ?, ?, '[]', '[]', ?, ?, ?, ?)",
        )?
        .execute(params![
            host,
            u.port,
            scheme,
            https.then_some("ssl"),
            now_us,
            now_us,
            last_import,
            source,
        ])?;
    let id: i64 = tx
        .prepare_cached("SELECT id FROM services WHERE host = ? AND proto = 'tcp' AND port = ?")?
        .query_row(params![host, u.port], |r| r.get(0))?;
    if added == 1 {
        counts.services_new = counts.services_new.saturating_add(1);
        tx.prepare_cached(
            "INSERT INTO observations (import, service, state, name) VALUES (?, ?, 'open', ?)",
        )?
        .execute(params![import, id, scheme])?;
    }
    Ok(Some(id))
}
