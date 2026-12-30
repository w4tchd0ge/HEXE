//! Removing hosts, services and paths from the Map (playtest J1, J2).
//!
//! [`AssetStore::remove`] deletes the asset rows of what the user named
//! (a host with its addresses, names, services and their observations,
//! discovered URLs, TLS and SMB results; a service; the discovered URLs at
//! or below a path) and files a [`RemovedRule`] per name so the traffic
//! captured so far stays off the site map (it is **not** deleted from
//! history; see [`super::super::removed`]). A host a later scan reports or
//! a later request reaches comes back: a scan file whose hosts were
//! removed imports again (its duplicate guard is lifted), and a request
//! made after the removal has an id above the rule's cut.
//!
//! # One undo
//!
//! The rows of the last removal are kept in `TEMP` tables on the store's
//! connection, so [`AssetStore::restore_removed`] can put them back for as
//! long as the project stays open: one level, gone with the session. A
//! restore is refused whole ([`AssetsError::RestoreConflict`]) when
//! something it would put back exists again (a scan re-reported the host
//! meanwhile).
//!
//! Everything runs in one transaction on the blocking pool.

use std::sync::Arc;

use rusqlite::{params, Transaction};

use super::super::removed::{host_key, path_key, RemovedRule, RemovedSet};
use super::super::validate;
use super::{
    lock, now_trunc, run_blocking, to_micros, Announce, AssetStore, AssetsError, AssetsResult,
    HostId, Inner, ServiceId,
};

/// Most things one [`AssetStore::remove`] takes.
pub const MAX_REMOVE_TARGETS: usize = 100_000;
/// Most rules the store keeps; past it the oldest path rules go (their
/// paths would show again only if the history still holds them).
pub const MAX_REMOVED_RULES: usize = 200_000;

/// Most stored removals [`AssetStore::removals`] lists.
pub const MAX_LISTED_REMOVALS: usize = 500;

/// One removal as stored: the rules filed together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredRemoval {
    /// When it was filed (µs since the epoch; also its key for
    /// [`AssetStore::lift_removals`]).
    pub removed_us: i64,
    /// How many rules it filed.
    pub rules: u64,
    /// Its first rule (what the list names it by).
    pub first: RemovedRule,
}

/// One thing to remove from the Map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoveTarget {
    /// Every host, service and path.
    Everything,
    /// A host: its asset rows (when a scan or import reported it) and the
    /// traffic under its names.
    Host {
        /// The asset host.
        asset: Option<HostId>,
        /// The names and addresses traffic reaches it by.
        names: Vec<String>,
    },
    /// One service of a host.
    Service {
        /// The asset service.
        asset: Option<ServiceId>,
        /// The names and addresses traffic reaches its host by.
        names: Vec<String>,
        /// Its port.
        port: u16,
    },
    /// A path under a service (`""` is `/`).
    Path {
        /// The names and addresses traffic reaches its host by.
        names: Vec<String>,
        /// The service's port.
        port: u16,
        /// The path, as the site map spells it.
        path: String,
        /// With everything below it.
        subtree: bool,
    },
}

/// What a removal took (or would take).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Removal {
    /// Asset hosts deleted.
    pub hosts: u64,
    /// Asset services deleted.
    pub services: u64,
    /// Discovered URLs deleted.
    pub urls: u64,
    /// TLS and SMB results deleted.
    pub facts: u64,
    /// Rules filed for the traffic captured so far.
    pub rules: u64,
}

impl Removal {
    /// True when nothing was deleted and no rule was filed.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// The asset tables whose rows an undo keeps, parents first.
const UNDO_TABLES: &[&str] = &[
    "hosts",
    "host_addresses",
    "host_names",
    "services",
    "observations",
    "discovered_urls",
    "api_operations",
    "tls_results",
    "smb_results",
    "rt_roots",
    "rt_access",
    "rt_listings",
    "rt_nodes",
    "rt_downloads",
];

impl AssetStore {
    /// The rules of everything removed so far, for the site map.
    pub async fn removed_set(&self) -> AssetsResult<RemovedSet> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = lock(&inner.conn);
            let mut stmt =
                conn.prepare("SELECT host, port, path, subtree, cut FROM map_removed ORDER BY id")?;
            let rows = stmt.query_map([], |r| {
                Ok(RemovedRule {
                    host: r.get(0)?,
                    port: r
                        .get::<_, Option<i64>>(1)?
                        .and_then(|p| u16::try_from(p).ok()),
                    path: r.get(2)?,
                    subtree: r.get(3)?,
                    cut: r.get(4)?,
                })
            })?;
            let mut set = RemovedSet::default();
            for rule in rows {
                set.add(rule?);
            }
            Ok(set)
        })
        .await
    }

    /// What [`AssetStore::remove`] would take, without taking it.
    pub async fn remove_preview(&self, targets: Vec<RemoveTarget>) -> AssetsResult<Removal> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let mut conn = lock(&inner.conn);
            let tx = conn.transaction()?;
            let out = mark(&tx, &targets)?.0;
            // Nothing was changed outside the TEMP marks; roll back anyway.
            drop(tx);
            Ok(out)
        })
        .await
    }

    /// Removes `targets` from the Map. `cut` is the newest history id at
    /// the time (0 without history): traffic up to it stays hidden, later
    /// traffic brings the asset back. The removal replaces the one
    /// [`AssetStore::restore_removed`] could undo.
    pub async fn remove(&self, targets: Vec<RemoveTarget>, cut: i64) -> AssetsResult<Removal> {
        if targets.len() > MAX_REMOVE_TARGETS {
            return Err(AssetsError::TooManyToRemove {
                count: targets.len(),
                max: MAX_REMOVE_TARGETS,
            });
        }
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let _announce = Announce::new(&inner);
            remove_blocking(&inner, &targets, cut)
        })
        .await
    }

    /// The stored removals (playtest J1/J2 follow-up), newest first, at
    /// most [`MAX_LISTED_REMOVALS`]: the rules one removal filed, grouped
    /// by when it was filed. They outlive the session, so this is how a
    /// removal is lifted after a restart.
    pub async fn removals(&self) -> AssetsResult<Vec<StoredRemoval>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = lock(&inner.conn);
            let mut stmt = conn.prepare(
                "SELECT removed_us, count(*), min(id) FROM map_removed
                 GROUP BY removed_us ORDER BY removed_us DESC LIMIT ?",
            )?;
            let groups: Vec<(i64, i64, i64)> = stmt
                .query_map(
                    [i64::try_from(MAX_LISTED_REMOVALS).unwrap_or(i64::MAX)],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?
                .collect::<Result<_, _>>()?;
            let mut first = conn
                .prepare("SELECT host, port, path, subtree, cut FROM map_removed WHERE id = ?")?;
            let mut out = Vec::with_capacity(groups.len());
            for (at, n, id) in groups {
                let rule = first.query_row([id], |r| {
                    Ok(RemovedRule {
                        host: r.get(0)?,
                        port: r
                            .get::<_, Option<i64>>(1)?
                            .and_then(|p| u16::try_from(p).ok()),
                        path: r.get(2)?,
                        subtree: r.get(3)?,
                        cut: r.get(4)?,
                    })
                })?;
                out.push(StoredRemoval {
                    removed_us: at,
                    rules: u64::try_from(n).unwrap_or(0),
                    first: rule,
                });
            }
            Ok(out)
        })
        .await
    }

    /// Lifts the stored removal filed at `removed_us` (`None`: every one),
    /// so the traffic it hid shows on the Map again. Returns the rules
    /// lifted. The session's one undo is dropped (it would file them
    /// again). Asset rows a removal deleted are not brought back: a scan
    /// re-imported, or a later request, does that.
    pub async fn lift_removals(&self, removed_us: Option<i64>) -> AssetsResult<u64> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let _announce = Announce::new(&inner);
            let conn = lock(&inner.conn);
            let n = match removed_us {
                Some(at) => conn.execute("DELETE FROM map_removed WHERE removed_us = ?", [at])?,
                None => conn.execute("DELETE FROM map_removed", [])?,
            };
            if n > 0 {
                rules_moved(&inner);
                *lock(&inner.undo) = None;
                forget(&conn);
            }
            Ok(u64::try_from(n).unwrap_or(u64::MAX))
        })
        .await
    }

    /// A number that moves whenever the removal rules change (a removal, a
    /// restore, a lift), so a reader re-reads [`AssetStore::removed_set`]
    /// only then. Unique across the stores of the process (a reader that
    /// moves to another project's store never sees an old value again);
    /// never 0.
    pub fn removed_version(&self) -> u64 {
        self.inner
            .removed_version
            .load(std::sync::atomic::Ordering::Acquire)
    }

    /// Whether a removal of this session can still be restored.
    pub fn can_restore_removed(&self) -> bool {
        lock(&self.inner.undo).is_some()
    }

    /// Puts back what the last [`AssetStore::remove`] took and lifts its
    /// rules. `Ok(None)` when there is nothing to restore.
    pub async fn restore_removed(&self) -> AssetsResult<Option<Removal>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let Some(what) = lock(&inner.undo).take() else {
                return Ok(None);
            };
            let _announce = Announce::new(&inner);
            match restore_blocking(&inner) {
                Ok(()) => Ok(Some(what)),
                Err(e) => {
                    // Rolled back, the kept rows are still there: it can
                    // be tried again, unless something came back.
                    if !matches!(e, AssetsError::RestoreConflict) {
                        *lock(&inner.undo) = Some(what);
                    }
                    Err(e)
                }
            }
        })
        .await
    }
}

/// Fills the `TEMP` mark tables (`rm_hosts`, `rm_services`, `rm_urls`)
/// with the ids `targets` name; returns the counts and the rules to file
/// (their `cut` unset).
fn mark(
    tx: &Transaction<'_>,
    targets: &[RemoveTarget],
) -> AssetsResult<(Removal, Vec<RemovedRule>)> {
    tx.execute_batch(
        "CREATE TEMP TABLE IF NOT EXISTS rm_hosts (id INTEGER PRIMARY KEY);
         CREATE TEMP TABLE IF NOT EXISTS rm_services (id INTEGER PRIMARY KEY);
         CREATE TEMP TABLE IF NOT EXISTS rm_urls (id INTEGER PRIMARY KEY);
         DELETE FROM temp.rm_hosts; DELETE FROM temp.rm_services; DELETE FROM temp.rm_urls;",
    )?;
    let mut rules = Vec::new();
    // The path targets as a set, asked once per stored URL below.
    let mut paths = RemovedSet::default();
    let rule =
        |host: Option<&str>, port: Option<u16>, path: Option<&str>, subtree: bool| RemovedRule {
            host: host.map(host_key),
            port,
            path: path.map(str::to_owned),
            subtree,
            cut: 0,
        };
    for t in targets {
        match t {
            RemoveTarget::Everything => {
                tx.execute_batch(
                    "INSERT OR IGNORE INTO temp.rm_hosts SELECT id FROM main.hosts;
                     INSERT OR IGNORE INTO temp.rm_services SELECT id FROM main.services;
                     INSERT OR IGNORE INTO temp.rm_urls SELECT id FROM main.discovered_urls;",
                )?;
                rules.push(rule(None, None, None, false));
            }
            RemoveTarget::Host { asset, names } => {
                let mut all: Vec<String> = names.iter().map(|n| host_key(n)).collect();
                if let Some(id) = asset {
                    tx.execute("INSERT OR IGNORE INTO temp.rm_hosts VALUES (?)", [id.0])?;
                    all.extend(names_of(tx, id.0)?);
                }
                all.sort();
                all.dedup();
                for n in &all {
                    rules.push(rule(Some(n.as_str()), None, None, false));
                }
            }
            RemoveTarget::Service { asset, names, port } => {
                let mut all: Vec<String> = names.iter().map(|n| host_key(n)).collect();
                if let Some(id) = asset {
                    tx.execute("INSERT OR IGNORE INTO temp.rm_services VALUES (?)", [id.0])?;
                    let host: Option<i64> = tx
                        .query_row("SELECT host FROM main.services WHERE id = ?", [id.0], |r| {
                            r.get(0)
                        })
                        .ok();
                    if let Some(h) = host {
                        all.extend(names_of(tx, h)?);
                    }
                }
                all.sort();
                all.dedup();
                for n in &all {
                    rules.push(rule(Some(n.as_str()), Some(*port), None, false));
                }
            }
            RemoveTarget::Path {
                names,
                port,
                path,
                subtree,
            } => {
                let mut all: Vec<String> = names.iter().map(|n| host_key(n)).collect();
                all.sort();
                all.dedup();
                for n in &all {
                    let r = rule(Some(n.as_str()), Some(*port), Some(path.as_str()), *subtree);
                    paths.add(RemovedRule {
                        cut: i64::MAX,
                        ..r.clone()
                    });
                    rules.push(r);
                }
            }
        }
    }
    tx.execute_batch(
        "INSERT OR IGNORE INTO temp.rm_services
             SELECT id FROM main.services WHERE host IN (SELECT id FROM temp.rm_hosts);
         INSERT OR IGNORE INTO temp.rm_urls
             SELECT id FROM main.discovered_urls
             WHERE service IN (SELECT id FROM temp.rm_services);",
    )?;
    if !paths.is_empty() {
        let mut hit = Vec::new();
        {
            let mut stmt = tx.prepare(
                "SELECT id, url FROM main.discovered_urls
                 WHERE id NOT IN (SELECT id FROM temp.rm_urls)",
            )?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
            for row in rows {
                let (id, url) = row?;
                // A stored URL that no longer validates is on no Map row.
                let Ok(u) = validate::http_url(&url) else {
                    continue;
                };
                if paths.hides(&u.host, u.port, path_key(&u.target), 1) {
                    hit.push(id);
                }
            }
        }
        let mut ins = tx.prepare("INSERT OR IGNORE INTO temp.rm_urls VALUES (?)")?;
        for id in hit {
            ins.execute([id])?;
        }
    }
    let count = |sql: &str| -> AssetsResult<u64> {
        let n: i64 = tx.query_row(sql, [], |r| r.get(0))?;
        Ok(u64::try_from(n).unwrap_or(0))
    };
    let out = Removal {
        hosts: count("SELECT count(*) FROM temp.rm_hosts")?,
        services: count("SELECT count(*) FROM temp.rm_services")?,
        urls: count("SELECT count(*) FROM temp.rm_urls")?,
        facts: count(
            "SELECT (SELECT count(*) FROM main.tls_results
                     WHERE service IN (SELECT id FROM temp.rm_services))
                  + (SELECT count(*) FROM main.smb_results
                     WHERE service IN (SELECT id FROM temp.rm_services))",
        )?,
        rules: u64::try_from(rules.len()).unwrap_or(u64::MAX),
    };
    Ok((out, rules))
}

/// The addresses and validated names of asset host `id` (the names its
/// traffic joins by).
fn names_of(tx: &Transaction<'_>, id: i64) -> AssetsResult<Vec<String>> {
    let mut out = Vec::new();
    let mut stmt = tx.prepare(
        "SELECT addr FROM main.host_addresses WHERE host = ?1
         UNION SELECT name FROM main.host_names WHERE host = ?1 AND validated = 1",
    )?;
    for name in stmt.query_map([id], |r| r.get::<_, String>(0))? {
        out.push(host_key(&name?));
    }
    Ok(out)
}

fn remove_blocking(inner: &Inner, targets: &[RemoveTarget], cut: i64) -> AssetsResult<Removal> {
    let mut conn = lock(&inner.conn);
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let (mut out, mut rules) = mark(&tx, targets)?;
    // Without history there is no traffic to keep off the Map.
    if cut < 1 {
        rules.clear();
    }
    out.rules = u64::try_from(rules.len()).unwrap_or(u64::MAX);
    if out.is_empty() {
        return Ok(out);
    }
    // The undo: the rows about to go, the pointers about to be cleared.
    for t in UNDO_TABLES {
        let cond = match *t {
            "hosts" => "id IN (SELECT id FROM temp.rm_hosts)",
            "host_addresses" | "host_names" => "host IN (SELECT id FROM temp.rm_hosts)",
            "services" => "id IN (SELECT id FROM temp.rm_services)",
            "discovered_urls" => "id IN (SELECT id FROM temp.rm_urls)",
            // Gone with its URL (ON DELETE CASCADE), and back with it.
            "api_operations" => "url IN (SELECT id FROM temp.rm_urls)",
            // MAP-SRC: the remote tree goes with its service's roots
            // (ON DELETE CASCADE) and comes back with them.
            "rt_access" | "rt_listings" | "rt_nodes" | "rt_downloads" => {
                "root IN (SELECT id FROM main.rt_roots
                          WHERE service IN (SELECT id FROM temp.rm_services))"
            }
            _ => "service IN (SELECT id FROM temp.rm_services)",
        };
        tx.execute_batch(&format!(
            "DROP TABLE IF EXISTS temp.undo_{t};
             CREATE TEMP TABLE undo_{t} AS SELECT * FROM main.{t} WHERE {cond};"
        ))?;
    }
    tx.execute_batch(
        "DROP TABLE IF EXISTS temp.undo_jobs;
         CREATE TEMP TABLE undo_jobs AS SELECT id, service, host FROM main.jobs
             WHERE service IN (SELECT id FROM temp.rm_services)
                OR host IN (SELECT id FROM temp.rm_hosts);
         DROP TABLE IF EXISTS temp.undo_imports;
         CREATE TEMP TABLE undo_imports AS SELECT id, sha256 FROM main.imports
             WHERE id IN (SELECT last_import FROM main.hosts
                          WHERE id IN (SELECT id FROM temp.rm_hosts))
                OR id IN (SELECT import FROM main.observations
                          WHERE service IN (SELECT id FROM temp.rm_services))
                OR id IN (SELECT import FROM main.discovered_urls
                          WHERE id IN (SELECT id FROM temp.rm_urls) AND import IS NOT NULL);
         DROP TABLE IF EXISTS temp.undo_rules_old;
         CREATE TEMP TABLE undo_rules_old AS SELECT * FROM main.map_removed WHERE 0;
         DROP TABLE IF EXISTS temp.undo_rules_new;
         CREATE TEMP TABLE undo_rules_new (id INTEGER PRIMARY KEY);",
    )?;
    // A job keeps its row and its output; it no longer points at what went.
    tx.execute_batch(
        "UPDATE main.jobs SET service = NULL
             WHERE service IN (SELECT id FROM temp.rm_services);
         UPDATE main.jobs SET host = NULL WHERE host IN (SELECT id FROM temp.rm_hosts);
         DELETE FROM main.discovered_urls WHERE id IN (SELECT id FROM temp.rm_urls);
         DELETE FROM main.services WHERE id IN (SELECT id FROM temp.rm_services);
         DELETE FROM main.hosts WHERE id IN (SELECT id FROM temp.rm_hosts);",
    )?;
    // The same scan file imports again: without this its hosts could not
    // come back from the file that reported them.
    {
        let ids: Vec<(i64, Vec<u8>)> = {
            let mut stmt = tx.prepare("SELECT id, sha256 FROM temp.undo_imports")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<Result<_, _>>()?
        };
        for (id, sha) in ids {
            use sha2::{Digest, Sha256};
            let mut h = Sha256::new();
            h.update(b"hexe removed import\0");
            h.update(id.to_le_bytes());
            h.update(&sha);
            tx.execute(
                "UPDATE OR IGNORE main.imports SET sha256 = ? WHERE id = ?",
                params![h.finalize().as_slice(), id],
            )?;
        }
    }
    file_rules(&tx, &rules, cut)?;
    tx.commit()?;
    rules_moved(inner);
    *lock(&inner.undo) = Some(out);
    Ok(out)
}

/// Files `rules` with `cut`, dropping the older rules each one covers
/// (kept for the undo).
fn file_rules(tx: &Transaction<'_>, rules: &[RemovedRule], cut: i64) -> AssetsResult<()> {
    if rules.is_empty() {
        return Ok(());
    }
    let now = to_micros(now_trunc());
    // One statement pair per shape of rule, so each uses the index.
    const SHAPES: [&str; 4] = [
        "1",
        "host = ?1",
        "host = ?1 AND port = ?2",
        "host = ?1 AND port = ?2 AND path = ?3 AND subtree <= ?4",
    ];
    let mut ins = tx.prepare(
        "INSERT INTO main.map_removed (host, port, path, subtree, cut, removed_us)
         VALUES (?, ?, ?, ?, ?, ?)",
    )?;
    let mut new = tx.prepare("INSERT INTO temp.undo_rules_new VALUES (?)")?;
    for r in rules {
        let port = r.port.map(i64::from);
        let shape = match (&r.host, r.port, &r.path) {
            (None, _, _) => 0,
            (Some(_), None, _) => 1,
            (Some(_), Some(_), None) => 2,
            (Some(_), Some(_), Some(_)) => 3,
        };
        let cond = SHAPES.get(shape).copied().unwrap_or("0");
        // Every statement names all four parameters, whatever its shape.
        let all = "(?1 IS ?1) AND (?2 IS ?2) AND (?3 IS ?3) AND (?4 IS ?4)";
        let mut keep = tx.prepare_cached(&format!(
            "INSERT INTO temp.undo_rules_old SELECT * FROM main.map_removed
             WHERE {cond} AND {all}
               AND id NOT IN (SELECT id FROM temp.undo_rules_new)"
        ))?;
        keep.execute(params![r.host, port, r.path, r.subtree])?;
        let mut covered = tx.prepare_cached(&format!(
            "DELETE FROM main.map_removed WHERE {cond} AND {all}"
        ))?;
        covered.execute(params![r.host, port, r.path, r.subtree])?;
        ins.execute(params![r.host, port, r.path, r.subtree, cut, now])?;
        new.execute([tx.last_insert_rowid()])?;
    }
    // Bounded: the oldest path rules go first.
    let total: i64 = tx.query_row("SELECT count(*) FROM main.map_removed", [], |r| r.get(0))?;
    let over = total - i64::try_from(MAX_REMOVED_RULES).unwrap_or(i64::MAX);
    if over > 0 {
        tx.execute(
            "DELETE FROM main.map_removed WHERE id IN (
                 SELECT id FROM main.map_removed WHERE path IS NOT NULL ORDER BY id LIMIT ?)",
            [over],
        )?;
    }
    Ok(())
}

/// The kept tables whose rows have ids, each with the kept columns that
/// hold one.
const UNDO_IDS: &[(&str, &[(&str, &str)])] = &[
    (
        "hosts",
        &[
            ("host_addresses", "host"),
            ("host_names", "host"),
            ("services", "host"),
            ("jobs", "host"),
        ],
    ),
    (
        "services",
        &[
            ("observations", "service"),
            ("discovered_urls", "service"),
            ("tls_results", "service"),
            ("smb_results", "service"),
            ("rt_roots", "service"),
            ("jobs", "service"),
        ],
    ),
    ("observations", &[]),
    ("discovered_urls", &[("api_operations", "url")]),
    ("api_operations", &[]),
    ("tls_results", &[]),
    ("smb_results", &[]),
    (
        "rt_roots",
        &[
            ("rt_access", "root"),
            ("rt_listings", "root"),
            ("rt_nodes", "root"),
            ("rt_downloads", "root"),
        ],
    ),
    (
        "rt_listings",
        &[
            ("rt_nodes", "first_listing"),
            ("rt_nodes", "last_listing"),
            ("rt_nodes", "listed"),
            ("rt_nodes", "baseline_listing"),
        ],
    ),
    (
        "rt_nodes",
        &[
            ("rt_nodes", "parent"),
            ("rt_listings", "dir"),
            ("rt_downloads", "node"),
        ],
    ),
    ("rt_downloads", &[]),
];

/// Gives the kept rows ids nothing else has (RT5). SQLite hands the id of
/// a deleted last row out again, so what was filed since the removal can
/// hold the kept rows' ids. A table with such a clash is moved up as a
/// whole, which keeps its order, and with it every kept column that points
/// into it.
fn free_ids(tx: &Transaction<'_>) -> AssetsResult<()> {
    for (table, refs) in UNDO_IDS {
        let up: i64 = tx.query_row(
            &format!(
                "SELECT CASE WHEN EXISTS (SELECT 1 FROM main.{table}
                         WHERE id IN (SELECT id FROM temp.undo_{table}))
                     THEN (SELECT max(id) FROM main.{table}) ELSE 0 END"
            ),
            [],
            |r| r.get(0),
        )?;
        if up == 0 {
            continue;
        }
        for (from, col) in *refs {
            // Only what points at a kept row: a service of a host that was
            // not removed keeps its host.
            tx.execute(
                &format!(
                    "UPDATE temp.undo_{from} SET {col} = {col} + ?
                     WHERE {col} IN (SELECT id FROM temp.undo_{table})"
                ),
                [up],
            )?;
        }
        tx.execute(&format!("UPDATE temp.undo_{table} SET id = id + ?"), [up])?;
    }
    Ok(())
}

fn restore_blocking(inner: &Inner) -> AssetsResult<()> {
    let mut conn = lock(&inner.conn);
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    // Refused whole when something came back meanwhile: the keys of the
    // kept rows must all be free. Their ids need not be ([`free_ids`]).
    let clash: i64 = tx.query_row(
        "SELECT (SELECT count(*) FROM main.hosts WHERE key IN (SELECT key FROM temp.undo_hosts))
              + (SELECT count(*) FROM main.host_addresses
                 WHERE addr IN (SELECT addr FROM temp.undo_host_addresses))
              + (SELECT count(*) FROM main.services s
                 WHERE EXISTS (SELECT 1 FROM temp.undo_services u
                               WHERE u.host NOT IN (SELECT id FROM temp.undo_hosts)
                                 AND u.host = s.host AND u.proto = s.proto AND u.port = s.port))
              + (SELECT count(*) FROM main.discovered_urls d
                 WHERE EXISTS (SELECT 1 FROM temp.undo_discovered_urls u
                               WHERE u.service NOT IN (SELECT id FROM temp.undo_services)
                                 AND u.service = d.service AND u.url = d.url))
              + (SELECT count(*) FROM temp.undo_services u
                 WHERE u.host NOT IN (SELECT id FROM main.hosts)
                   AND u.host NOT IN (SELECT id FROM temp.undo_hosts))
              + (SELECT count(*) FROM temp.undo_discovered_urls u
                 WHERE u.service NOT IN (SELECT id FROM main.services)
                   AND u.service NOT IN (SELECT id FROM temp.undo_services))",
        [],
        |r| r.get(0),
    )?;
    if clash > 0 {
        drop(tx);
        forget(&conn);
        return Err(AssetsError::RestoreConflict);
    }
    free_ids(&tx)?;
    for t in UNDO_TABLES {
        tx.execute_batch(&format!(
            "INSERT INTO main.{t} SELECT * FROM temp.undo_{t};"
        ))?;
    }
    tx.execute_batch(
        "UPDATE main.jobs SET
             service = (SELECT u.service FROM temp.undo_jobs u WHERE u.id = jobs.id),
             host = (SELECT u.host FROM temp.undo_jobs u WHERE u.id = jobs.id)
         WHERE id IN (SELECT id FROM temp.undo_jobs);
         UPDATE OR IGNORE main.imports SET
             sha256 = (SELECT u.sha256 FROM temp.undo_imports u WHERE u.id = imports.id)
         WHERE id IN (SELECT id FROM temp.undo_imports);
         DELETE FROM main.map_removed WHERE id IN (SELECT id FROM temp.undo_rules_new);
         INSERT OR IGNORE INTO main.map_removed SELECT * FROM temp.undo_rules_old;",
    )?;
    tx.commit()?;
    rules_moved(inner);
    forget(&conn);
    Ok(())
}

/// Notes a committed change of the removal rules.
fn rules_moved(inner: &Inner) {
    inner
        .removed_version
        .store(next_removed_version(), std::sync::atomic::Ordering::Release);
}

/// A fresh removal-rules version, unique in the process.
pub(super) fn next_removed_version() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Drops the undo's `TEMP` tables.
fn forget(conn: &rusqlite::Connection) {
    let mut sql = String::new();
    for t in UNDO_TABLES
        .iter()
        .copied()
        .chain(["jobs", "imports", "rules_old", "rules_new"])
    {
        sql.push_str(&format!("DROP TABLE IF EXISTS temp.undo_{t};"));
    }
    if let Err(e) = conn.execute_batch(&sql) {
        tracing::debug!(error = %e, "the removal undo was not dropped");
    }
}
