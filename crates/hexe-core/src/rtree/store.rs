//! The remote tree's tables and every statement on them.
//!
//! The tables are part of the assets schema (they hang under `services`),
//! so they live in the one engagement DB and are written on the assets
//! store's connection: [`SCHEMA`] is one of its migrations, [`apply`],
//! [`file_shares`] and [`record_download`] run inside the transaction that
//! stores the job that produced them, and the reads are wrapped by
//! `AssetStore::rtree_*`. Nothing here blocks on anything but SQLite.
//!
//! Each root has one **top** node (no parent, empty name) standing for its
//! top directory, so "was it listed, by whom, did it fail" is kept the
//! same way for a share's root as for any folder.

use std::collections::HashMap;

use rusqlite::{params, Connection, OptionalExtension, Row};

use super::interest::{self, Interest};
use super::merge::{self, Known, Mark, Mode, Presence, Step};
use super::model::{
    valid_segment, Access, Change, Diff, Download, Downloaded, EntryKind, Hit, Listing,
    ListingInfo, Node, NodeId, Outcome, Root, RootId, RootKind, MAX_DEPTH, MAX_NAME,
};
use crate::assets::{ServiceId, SmbShare};
use crate::jobs::JobId;

/// Most children kept for one directory (later new ones are refused,
/// which makes the listing partial).
pub const MAX_CHILDREN: usize = 20_000;
/// Most nodes kept under one root.
pub const MAX_NODES_PER_ROOT: usize = 500_000;
/// Most roots kept for one service.
pub const MAX_ROOTS_PER_SERVICE: usize = 1024;
/// Longest stored error or remark, in bytes.
pub const MAX_TEXT: usize = 256;

/// `change` column: not drawn any more (gone before the last re-list).
const HIDDEN: i64 = 4;
/// Added to `change` for a node set aside because its name is of another
/// kind now, and for everything under it (RT4): in the store, never drawn
/// or counted, and back when the name has its old kind again.
const ASIDE: i64 = 10;

/// The tables (assets migration v-next).
pub const SCHEMA: &str = "
CREATE TABLE rt_roots (
    id            INTEGER PRIMARY KEY,
    service       INTEGER NOT NULL REFERENCES services(id) ON DELETE CASCADE,
    kind          TEXT    NOT NULL,
    name          TEXT    NOT NULL,
    name_key      TEXT    NOT NULL,
    share_type    TEXT,
    remark        TEXT,
    first_seen_us INTEGER NOT NULL,
    last_seen_us  INTEGER NOT NULL,
    UNIQUE (service, kind, name_key)
);
CREATE TABLE rt_access (
    root     INTEGER NOT NULL REFERENCES rt_roots(id) ON DELETE CASCADE,
    identity TEXT    NOT NULL,
    read     INTEGER NOT NULL,
    write    INTEGER NOT NULL,
    at_us    INTEGER NOT NULL,
    job      INTEGER,
    PRIMARY KEY (root, identity)
);
CREATE TABLE rt_listings (
    id        INTEGER PRIMARY KEY,
    root      INTEGER NOT NULL REFERENCES rt_roots(id) ON DELETE CASCADE,
    dir       INTEGER,
    tool      TEXT    NOT NULL,
    identity  TEXT,
    job       INTEGER,
    source    INTEGER,
    at_us     INTEGER NOT NULL,
    outcome   TEXT    NOT NULL,
    error     TEXT,
    entries   INTEGER NOT NULL DEFAULT 0,
    refused   INTEGER NOT NULL DEFAULT 0,
    n_new     INTEGER NOT NULL DEFAULT 0,
    n_gone    INTEGER NOT NULL DEFAULT 0,
    n_changed INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX rt_listings_root ON rt_listings(root);
CREATE TABLE rt_nodes (
    id                INTEGER PRIMARY KEY,
    root              INTEGER NOT NULL REFERENCES rt_roots(id) ON DELETE CASCADE,
    parent            INTEGER REFERENCES rt_nodes(id) ON DELETE CASCADE,
    name              TEXT    NOT NULL,
    name_key          TEXT    NOT NULL,
    kind              INTEGER NOT NULL,
    size              INTEGER,
    mtime_s           INTEGER,
    first_listing     INTEGER,
    last_listing      INTEGER,
    listed            INTEGER,
    baseline_identity TEXT,
    baseline_listing  INTEGER,
    listed_mtime_s    INTEGER,
    denied            TEXT,
    change            INTEGER NOT NULL DEFAULT 0,
    was_size          INTEGER,
    was_mtime_s       INTEGER,
    interest          INTEGER NOT NULL DEFAULT 0,
    UNIQUE (root, parent, name_key)
);
CREATE INDEX rt_nodes_parent ON rt_nodes(parent, kind, name_key);
CREATE INDEX rt_nodes_marked ON rt_nodes(root) WHERE change IN (1, 2, 3);
CREATE INDEX rt_nodes_interest ON rt_nodes(root) WHERE interest != 0;
CREATE INDEX rt_nodes_unopened ON rt_nodes(root) WHERE kind = 0 AND listed IS NULL;
CREATE TABLE rt_downloads (
    id       INTEGER PRIMARY KEY,
    root     INTEGER NOT NULL REFERENCES rt_roots(id) ON DELETE CASCADE,
    node     INTEGER REFERENCES rt_nodes(id) ON DELETE SET NULL,
    path     TEXT    NOT NULL,
    size     INTEGER NOT NULL,
    sha256   TEXT    NOT NULL,
    file     TEXT    NOT NULL,
    identity TEXT,
    job      INTEGER,
    at_us    INTEGER NOT NULL
);
CREATE INDEX rt_downloads_node ON rt_downloads(node);
";

type Sql<T> = rusqlite::Result<T>;

/// `s` without control characters, cut to [`MAX_TEXT`] bytes.
fn text(s: &str) -> String {
    let mut out: String = s.chars().filter(|c| !c.is_control()).collect();
    let mut end = out.len().min(MAX_TEXT);
    while !out.is_char_boundary(end) {
        end -= 1;
    }
    out.truncate(end);
    out
}

fn as_i64(v: usize) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

fn opt_u64(v: Option<i64>) -> Option<u64> {
    v.and_then(|n| u64::try_from(n).ok())
}

fn opt_i64(v: Option<u64>) -> Option<i64> {
    v.map(|n| i64::try_from(n).unwrap_or(i64::MAX))
}

/// The root `name` of `kind` on `service`, made if it is not known (with
/// its top node). `None`: the name is not a valid root name, or the
/// service is at [`MAX_ROOTS_PER_SERVICE`].
pub fn ensure_root(
    conn: &Connection,
    service: ServiceId,
    kind: RootKind,
    name: &str,
    at_us: i64,
) -> Sql<Option<RootId>> {
    // Each kind names its root its own way (SMB: one segment; NFS: the
    // export path; FTP: `/`; HTTP: the empty name).
    if !super::model::valid_root(kind, name) {
        return Ok(None);
    }
    let key = kind.fold(name);
    let known: Option<i64> = conn
        .prepare_cached("SELECT id FROM rt_roots WHERE service = ? AND kind = ? AND name_key = ?")?
        .query_row(params![service.0, kind.as_str(), key], |r| r.get(0))
        .optional()?;
    if let Some(id) = known {
        conn.prepare_cached(
            "UPDATE rt_roots SET last_seen_us = max(last_seen_us, ?) WHERE id = ?",
        )?
        .execute(params![at_us, id])?;
        return Ok(Some(RootId(id)));
    }
    let count: i64 = conn
        .prepare_cached("SELECT count(*) FROM rt_roots WHERE service = ?")?
        .query_row([service.0], |r| r.get(0))?;
    if count >= as_i64(MAX_ROOTS_PER_SERVICE) {
        return Ok(None);
    }
    conn.prepare_cached(
        "INSERT INTO rt_roots (service, kind, name, name_key, first_seen_us, last_seen_us)
         VALUES (?, ?, ?, ?, ?, ?)",
    )?
    .execute(params![service.0, kind.as_str(), name, key, at_us, at_us])?;
    let id = conn.last_insert_rowid();
    conn.prepare_cached(
        "INSERT INTO rt_nodes (root, parent, name, name_key, kind) VALUES (?, NULL, '', '', 0)",
    )?
    .execute([id])?;
    Ok(Some(RootId(id)))
}

/// Files a share table (`nxc --shares`) as roots of `service` with what
/// `identity` may do on each. Returns how many shares were kept.
pub fn file_shares(
    conn: &Connection,
    service: ServiceId,
    shares: &[SmbShare],
    identity: &str,
    job: Option<JobId>,
    at_us: i64,
) -> Sql<usize> {
    let mut kept = 0;
    for s in shares {
        if file_root(
            conn,
            service,
            RootKind::SmbShare,
            (&s.name, s.remark.as_deref(), s.kind.as_deref()),
            (identity, s.read, s.write),
            job,
            at_us,
        )? {
            kept += 1;
        }
    }
    Ok(kept)
}

/// Files the roots a tool listed on `service` (NFS exports, the FTP
/// root), with what `identity` may do on each: the same rows a share
/// table makes ([`file_shares`]). Returns how many were kept.
pub fn file_roots(
    conn: &Connection,
    service: ServiceId,
    kind: RootKind,
    roots: &[super::model::RootInfo],
    identity: &str,
    job: Option<JobId>,
    at_us: i64,
) -> Sql<usize> {
    let mut kept = 0;
    for r in roots {
        if file_root(
            conn,
            service,
            kind,
            (&r.name, r.remark.as_deref(), None),
            (identity, r.read, r.write),
            job,
            at_us,
        )? {
            kept += 1;
        }
    }
    Ok(kept)
}

/// One root with one account's access. `false`: the name was refused or
/// the service is at its cap.
fn file_root(
    conn: &Connection,
    service: ServiceId,
    kind: RootKind,
    (name, remark, share_type): (&str, Option<&str>, Option<&str>),
    (identity, read, write): (&str, bool, bool),
    job: Option<JobId>,
    at_us: i64,
) -> Sql<bool> {
    {
        let Some(root) = ensure_root(conn, service, kind, name, at_us)? else {
            return Ok(false);
        };
        conn.prepare_cached(
            "UPDATE rt_roots SET remark = ?, share_type = coalesce(?, share_type) WHERE id = ?",
        )?
        .execute(params![remark.map(text), share_type.map(text), root.0])?;
        conn.prepare_cached(
            "INSERT INTO rt_access (root, identity, read, write, at_us, job)
             VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT (root, identity) DO UPDATE SET read = excluded.read,
                 write = excluded.write, at_us = excluded.at_us, job = excluded.job",
        )?
        .execute(params![
            root.0,
            text(identity),
            read,
            write,
            at_us,
            job.map(|j| j.0)
        ])?;
    }
    Ok(true)
}

fn root_kind(conn: &Connection, root: RootId) -> Sql<Option<(RootKind, i64)>> {
    let row: Option<(String, i64)> = conn
        .prepare_cached(
            "SELECT r.kind, n.id FROM rt_roots r JOIN rt_nodes n
                 ON n.root = r.id AND n.parent IS NULL
             WHERE r.id = ?",
        )?
        .query_row([root.0], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    Ok(row.and_then(|(k, top)| RootKind::parse(&k).map(|k| (k, top))))
}

fn child_id(conn: &Connection, parent: i64, key: &str) -> Sql<Option<i64>> {
    conn.prepare_cached("SELECT id FROM rt_nodes WHERE parent = ? AND name_key = ?")?
        .query_row(params![parent, key], |r| r.get(0))
        .optional()
}

fn node_count(conn: &Connection, root: RootId) -> Sql<usize> {
    let n: i64 = conn
        .prepare_cached("SELECT count(*) FROM rt_nodes WHERE root = ?")?
        .query_row([root.0], |r| r.get(0))?;
    Ok(usize::try_from(n).unwrap_or(usize::MAX))
}

/// Merges one listing into `root` (the rules: [`merge`]). `job` is the
/// job that ran it, `source` the history id of the body it was read from
/// (link extraction). A listing whose directory is deeper than
/// [`MAX_DEPTH`], names an invalid segment or would grow the tree past its
/// caps changes nothing and reports its entries as refused.
pub fn apply(
    conn: &Connection,
    root: RootId,
    listing: &Listing,
    job: Option<JobId>,
    source: Option<i64>,
    at_us: i64,
) -> Sql<Diff> {
    let refuse_all = || Diff {
        refused: u32::try_from(listing.entries.len()).unwrap_or(u32::MAX),
        ..Diff::default()
    };
    let Some((kind, top)) = root_kind(conn, root)? else {
        return Ok(refuse_all());
    };
    if listing.dir.len() > MAX_DEPTH || !listing.dir.iter().all(|s| valid_segment(s, MAX_NAME)) {
        return Ok(refuse_all());
    }
    conn.prepare_cached(
        "INSERT INTO rt_listings (root, tool, identity, job, source, at_us, outcome, error,
             entries, refused)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )?
    .execute(params![
        root.0,
        text(&listing.tool),
        listing.identity.as_deref().map(text),
        job.map(|j| j.0),
        source,
        at_us,
        listing.outcome.as_str(),
        listing.error.as_deref().map(text),
        as_i64(listing.entries.len()),
        i64::from(listing.refused),
    ])?;
    let lid = conn.last_insert_rowid();
    // Folders the listing names without HEXE having seen them become
    // directories nobody has opened.
    let mut dir = top;
    let mut room = MAX_NODES_PER_ROOT.saturating_sub(node_count(conn, root)?);
    for seg in &listing.dir {
        let key = kind.fold(seg);
        dir = match child_id(conn, dir, &key)? {
            Some(id) => id,
            None => {
                if room == 0 {
                    conn.execute("DELETE FROM rt_listings WHERE id = ?", [lid])?;
                    return Ok(refuse_all());
                }
                room -= 1;
                conn.prepare_cached(
                    "INSERT INTO rt_nodes (root, parent, name, name_key, kind, first_listing,
                         last_listing)
                     VALUES (?, ?, ?, ?, 0, ?, ?)",
                )?
                .execute(params![root.0, dir, seg, key, lid, lid])?;
                conn.last_insert_rowid()
            }
        };
    }
    conn.prepare_cached("UPDATE rt_listings SET dir = ? WHERE id = ?")?
        .execute(params![dir, lid])?;
    conn.prepare_cached("UPDATE rt_roots SET last_seen_us = max(last_seen_us, ?) WHERE id = ?")?
        .execute(params![at_us, root.0])?;
    if !listing.outcome.listed() {
        // A failure keeps the old children and says so on the folder.
        let why = listing
            .error
            .as_deref()
            .map_or_else(|| listing.outcome.as_str().to_owned(), text);
        conn.prepare_cached("UPDATE rt_nodes SET denied = ? WHERE id = ?")?
            .execute(params![why, dir])?;
        return Ok(Diff::default());
    }
    let identity = listing.identity.as_deref().map(text).unwrap_or_default();
    let (baseline, baseline_listing): (Option<String>, Option<i64>) = conn
        .prepare_cached("SELECT baseline_identity, baseline_listing FROM rt_nodes WHERE id = ?")?
        .query_row([dir], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let known: Vec<Known> = {
        let mut stmt = conn.prepare_cached(
            "SELECT n.id, n.name_key, n.kind, n.size, n.mtime_s, n.change, n.last_listing,
                 (SELECT l.identity FROM rt_listings l WHERE l.id = n.last_listing)
             FROM rt_nodes n WHERE n.parent = ? AND n.change < 10",
        )?;
        let rows = stmt.query_map([dir], |r| {
            Ok(Known {
                id: r.get(0)?,
                key: r.get(1)?,
                kind: EntryKind::from_code(r.get(2)?),
                size: opt_u64(r.get(3)?),
                mtime: r.get(4)?,
                presence: match r.get::<_, i64>(5)? {
                    2 => Presence::Gone,
                    HIDDEN => Presence::Hidden,
                    _ => Presence::Live,
                },
                since_baseline: match (r.get::<_, Option<i64>>(6)?, baseline_listing) {
                    (Some(last), Some(base)) => last >= base,
                    _ => false,
                },
                same_identity: r.get::<_, Option<String>>(7)?.unwrap_or_default() == identity,
            })
        })?;
        rows.collect::<Sql<_>>()?
    };
    let mode = Mode {
        kind,
        baseline: baseline.as_deref() == Some(identity.as_str()),
        complete: listing.outcome == Outcome::Complete && listing.refused == 0,
        // What is gone is a record, not a child: it takes no room here
        // (only the root's, RT12).
        room: room.min(
            MAX_CHILDREN.saturating_sub(
                known
                    .iter()
                    .filter(|k| k.presence == Presence::Live)
                    .count(),
            ),
        ),
    };
    let plan = merge::plan(&known, &listing.entries, mode);
    let by_id: HashMap<i64, &Known> = known.iter().map(|k| (k.id, k)).collect();
    for step in &plan.steps {
        match *step {
            Step::Insert { entry, new } => {
                let Some(e) = listing.entries.get(entry) else {
                    continue;
                };
                conn.prepare_cached(
                    "INSERT INTO rt_nodes (root, parent, name, name_key, kind, size, mtime_s,
                         first_listing, last_listing, change, interest)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                )?
                .execute(params![
                    root.0,
                    dir,
                    e.name,
                    kind.fold(&e.name),
                    e.kind.code(),
                    opt_i64(e.size),
                    e.mtime,
                    lid,
                    lid,
                    i64::from(new),
                    interest_code(e.kind, &e.name),
                ])?;
            }
            Step::Update {
                id,
                entry,
                mark,
                retyped,
            } => {
                let Some(e) = listing.entries.get(entry) else {
                    continue;
                };
                let was = by_id.get(&id);
                let id = if retyped {
                    swap_kind(conn, root, dir, id, &kind.fold(&e.name), e, lid)?
                } else {
                    id
                };
                let (change, was_size, was_mtime) = match mark {
                    Mark::None => (0, None, None),
                    Mark::New => (1, None, None),
                    Mark::Changed => (
                        3,
                        was.and_then(|k| opt_i64(k.size)),
                        was.and_then(|k| k.mtime),
                    ),
                };
                conn.prepare_cached(
                    "UPDATE rt_nodes SET name = ?, kind = ?, size = ?, mtime_s = ?,
                         last_listing = ?, change = ?, was_size = ?, was_mtime_s = ?,
                         interest = ?
                     WHERE id = ?",
                )?
                .execute(params![
                    e.name,
                    e.kind.code(),
                    opt_i64(e.size),
                    e.mtime,
                    lid,
                    change,
                    was_size,
                    was_mtime,
                    interest_code(e.kind, &e.name),
                    id,
                ])?;
            }
            Step::Gone { id } => {
                conn.prepare_cached("UPDATE rt_nodes SET change = 2 WHERE id = ?")?
                    .execute([id])?;
            }
            Step::Hide { id } => {
                conn.prepare_cached("UPDATE rt_nodes SET change = ? WHERE id = ?")?
                    .execute(params![HIDDEN, id])?;
            }
        }
    }
    let whole = mode.complete && plan.diff.refused == 0;
    conn.prepare_cached(
        "UPDATE rt_nodes SET listed = ?1, listed_mtime_s = mtime_s, denied = NULL,
             baseline_identity = CASE WHEN ?2 THEN ?3 ELSE baseline_identity END,
             baseline_listing = CASE WHEN ?2 THEN ?1 ELSE baseline_listing END
         WHERE id = ?4",
    )?
    .execute(params![lid, whole, identity, dir])?;
    let outcome = if whole {
        Outcome::Complete
    } else {
        Outcome::Partial
    };
    conn.prepare_cached(
        "UPDATE rt_listings SET outcome = ?, refused = refused + ?, n_new = ?, n_gone = ?,
             n_changed = ?
         WHERE id = ?",
    )?
    .execute(params![
        outcome.as_str(),
        i64::from(plan.diff.refused),
        i64::from(plan.diff.new),
        i64::from(plan.diff.gone),
        i64::from(plan.diff.changed),
        lid,
    ])?;
    Ok(plan.diff)
}

/// Adds `by` to `change` of `node` and of everything under it.
fn shift_change(conn: &Connection, node: i64, by: i64) -> Sql<()> {
    conn.prepare_cached(
        "WITH RECURSIVE sub(id) AS (
             SELECT ?1 UNION ALL SELECT n.id FROM rt_nodes n JOIN sub ON n.parent = sub.id
         )
         UPDATE rt_nodes SET change = change + ?2 WHERE id IN (SELECT id FROM sub)",
    )?
    .execute(params![node, by])?;
    Ok(())
}

/// The name of `node` (key `key` in `dir`) is of another kind now (`e`):
/// `node` is set aside with everything under it, its listings and
/// downloads kept, and the node to use for `e` is returned: the one set
/// aside earlier with that kind, else a new one.
fn swap_kind(
    conn: &Connection,
    root: RootId,
    dir: i64,
    node: i64,
    key: &str,
    e: &super::model::Entry,
    lid: i64,
) -> Sql<i64> {
    let earlier: Option<i64> = conn
        .prepare_cached(
            "SELECT id FROM rt_nodes
             WHERE parent = ?1 AND kind = ?2 AND change >= 10
                 AND substr(name_key, 1, length(?3) + 1) = ?3 || '/'
             ORDER BY last_listing DESC LIMIT 1",
        )?
        .query_row(params![dir, e.kind.code(), key], |r| r.get(0))
        .optional()?;
    shift_change(conn, node, ASIDE)?;
    // No name holds a `/`, so the key can clash with no entry.
    conn.prepare_cached("UPDATE rt_nodes SET name_key = ? WHERE id = ?")?
        .execute(params![format!("{key}/{node}"), node])?;
    if let Some(id) = earlier {
        conn.prepare_cached("UPDATE rt_nodes SET name_key = ? WHERE id = ?")?
            .execute(params![key, id])?;
        shift_change(conn, id, -ASIDE)?;
        return Ok(id);
    }
    conn.prepare_cached(
        "INSERT INTO rt_nodes (root, parent, name, name_key, kind, first_listing, last_listing)
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )?
    .execute(params![root.0, dir, e.name, key, e.kind.code(), lid, lid])?;
    Ok(conn.last_insert_rowid())
}

fn interest_code(kind: EntryKind, name: &str) -> i64 {
    if kind == EntryKind::Dir {
        return 0;
    }
    interest::of(name).map_or(0, Interest::code)
}

/// The node at `dir` (segments from the root's top), if the store has it.
pub fn resolve(conn: &Connection, root: RootId, dir: &[String]) -> Sql<Option<NodeId>> {
    let Some((kind, top)) = root_kind(conn, root)? else {
        return Ok(None);
    };
    if dir.len() > MAX_DEPTH + 1 {
        return Ok(None);
    }
    let mut at = top;
    for seg in dir {
        match child_id(conn, at, &kind.fold(seg))? {
            Some(id) => at = id,
            None => return Ok(None),
        }
    }
    Ok(Some(NodeId(at)))
}

/// The segments from the root's top down to `node` (empty for the top).
pub fn path(conn: &Connection, node: NodeId) -> Sql<Vec<String>> {
    let mut out = Vec::new();
    let mut at = node.0;
    // Bounded: a tree is never deeper than MAX_DEPTH + 1 names.
    for _ in 0..=MAX_DEPTH + 1 {
        let row: Option<(Option<i64>, String)> = conn
            .prepare_cached("SELECT parent, name FROM rt_nodes WHERE id = ?")?
            .query_row([at], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        match row {
            Some((Some(parent), name)) => {
                out.push(name);
                at = parent;
            }
            _ => break,
        }
    }
    out.reverse();
    Ok(out)
}

/// Records a downloaded file under `service` and returns its root, if the
/// share is known or can be made.
pub fn record_download(
    conn: &Connection,
    service: ServiceId,
    d: &Downloaded,
    job: Option<JobId>,
    at_us: i64,
) -> Sql<Option<RootId>> {
    let ok = d.path.len() <= MAX_DEPTH + 1
        && !d.path.is_empty()
        && d.path.iter().all(|s| valid_segment(s, MAX_NAME))
        && d.sha256.len() == 64
        && d.sha256.bytes().all(|b| b.is_ascii_hexdigit());
    if !ok {
        return Ok(None);
    }
    let Some(root) = ensure_root(conn, service, d.tree, &d.root, at_us)? else {
        return Ok(None);
    };
    let node = resolve(conn, root, &d.path)?;
    conn.prepare_cached(
        "INSERT INTO rt_downloads (root, node, path, size, sha256, file, identity, job, at_us)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )?
    .execute(params![
        root.0,
        node.map(|n| n.0),
        serde_json::to_string(&d.path).unwrap_or_default(),
        opt_i64(Some(d.len)),
        d.sha256.to_ascii_lowercase(),
        // HEXE built it from safe components: whole, or it names nothing.
        d.file,
        d.identity.as_deref().map(text),
        job.map(|j| j.0),
        at_us,
    ])?;
    Ok(Some(root))
}

const NODE_COLS: &str = "n.id, n.root, n.parent, n.name, n.kind, n.size, n.mtime_s,
    n.listed_mtime_s, n.denied, n.change, n.was_size, n.was_mtime_s, n.interest,
    f.tool, f.identity, f.at_us, f.outcome, f.job,
    l.tool, l.identity, l.at_us, l.outcome, l.job,
    o.tool, o.identity, o.at_us, o.outcome, o.job,
    (SELECT count(*) FROM rt_nodes c WHERE c.parent = n.id AND c.change < 4),
    d.sha256, d.size, d.file, d.identity, d.at_us";

const NODE_FROM: &str = "rt_nodes n
    LEFT JOIN rt_listings f ON f.id = n.first_listing
    LEFT JOIN rt_listings l ON l.id = n.last_listing
    LEFT JOIN rt_listings o ON o.id = n.listed
    LEFT JOIN rt_downloads d ON d.id = (SELECT max(id) FROM rt_downloads WHERE node = n.id)";

fn listing_info(r: &Row<'_>, at: usize) -> Sql<Option<ListingInfo>> {
    let Some(tool) = r.get::<_, Option<String>>(at)? else {
        return Ok(None);
    };
    Ok(Some(ListingInfo {
        tool,
        identity: r.get(at + 1)?,
        at_us: r.get(at + 2)?,
        outcome: Outcome::parse(&r.get::<_, String>(at + 3)?),
        job: r.get::<_, Option<i64>>(at + 4)?.map(JobId),
    }))
}

fn node_row(r: &Row<'_>) -> Sql<Node> {
    let download = match r.get::<_, Option<String>>(29)? {
        Some(sha256) => Some(Download {
            sha256,
            len: opt_u64(r.get(30)?).unwrap_or(0),
            file: r.get(31)?,
            identity: r.get(32)?,
            at_us: r.get(33)?,
        }),
        None => None,
    };
    Ok(Node {
        id: NodeId(r.get(0)?),
        root: RootId(r.get(1)?),
        parent: r.get::<_, Option<i64>>(2)?.map(NodeId),
        name: r.get(3)?,
        kind: EntryKind::from_code(r.get(4)?),
        size: opt_u64(r.get(5)?),
        mtime: r.get(6)?,
        listed_mtime: r.get(7)?,
        denied: r.get(8)?,
        change: match r.get::<_, i64>(9)? {
            1 => Some(Change::New),
            2 => Some(Change::Gone),
            c if c >= HIDDEN => Some(Change::Gone),
            3 => Some(Change::Changed),
            _ => None,
        },
        was_size: opt_u64(r.get(10)?),
        was_mtime: r.get(11)?,
        interest: Interest::from_code(r.get(12)?),
        first_seen: listing_info(r, 13)?,
        last_seen: listing_info(r, 18)?,
        listed: listing_info(r, 23)?,
        children: opt_u64(r.get(28)?).unwrap_or(0),
        download,
    })
}

/// The node `id`.
pub fn node(conn: &Connection, id: NodeId) -> Sql<Option<Node>> {
    conn.prepare_cached(&format!(
        "SELECT {NODE_COLS} FROM {NODE_FROM} WHERE n.id = ?"
    ))?
    .query_row([id.0], node_row)
    .optional()
}

/// A window of the children of `dir`: directories first, then by name;
/// hidden (long gone) ones left out.
pub fn children(conn: &Connection, dir: NodeId, offset: usize, limit: usize) -> Sql<Vec<Node>> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT {NODE_COLS} FROM {NODE_FROM}
         WHERE n.parent = ? AND n.change < 4
         ORDER BY n.kind != 0, n.name_key, n.id LIMIT ? OFFSET ?"
    ))?;
    let rows = stmt.query_map(params![dir.0, as_i64(limit), as_i64(offset)], node_row)?;
    rows.collect()
}

fn root_row(r: &Row<'_>) -> Sql<Option<Root>> {
    let Some(kind) = RootKind::parse(&r.get::<_, String>(2)?) else {
        return Ok(None);
    };
    Ok(Some(Root {
        id: RootId(r.get(0)?),
        service: ServiceId(r.get(1)?),
        kind,
        name: r.get(3)?,
        share_type: r.get(4)?,
        remark: r.get(5)?,
        first_seen_us: r.get(6)?,
        last_seen_us: r.get(7)?,
        top: NodeId(r.get(8)?),
        changed: opt_u64(r.get(9)?).unwrap_or(0),
        interesting: opt_u64(r.get(10)?).unwrap_or(0),
        unopened: opt_u64(r.get(11)?).unwrap_or(0),
        listed: r.get::<_, i64>(12)? != 0,
        access: Vec::new(),
    }))
}

const ROOT_SELECT: &str = "SELECT r.id, r.service, r.kind, r.name, r.share_type, r.remark,
        r.first_seen_us, r.last_seen_us, t.id,
        (SELECT count(*) FROM rt_nodes n WHERE n.root = r.id AND n.change IN (1, 2, 3)),
        (SELECT count(*) FROM rt_nodes n WHERE n.root = r.id AND n.interest != 0
             AND n.change IN (0, 1, 3)),
        (SELECT count(*) FROM rt_nodes n WHERE n.root = r.id AND n.kind = 0
             AND n.listed IS NULL AND n.parent IS NOT NULL AND n.change IN (0, 1, 3)),
        t.listed IS NOT NULL
     FROM rt_roots r JOIN rt_nodes t ON t.root = r.id AND t.parent IS NULL";

fn with_access(conn: &Connection, mut roots: Vec<Root>) -> Sql<Vec<Root>> {
    let mut stmt = conn.prepare_cached(
        "SELECT identity, read, write, at_us FROM rt_access WHERE root = ?
         ORDER BY at_us DESC, identity",
    )?;
    for root in &mut roots {
        let rows = stmt.query_map([root.id.0], |r| {
            Ok(Access {
                identity: r.get(0)?,
                read: r.get(1)?,
                write: r.get(2)?,
                at_us: r.get(3)?,
            })
        })?;
        root.access = rows.collect::<Sql<_>>()?;
    }
    Ok(roots)
}

/// The roots of `service` (or of every service), by name.
pub fn roots(conn: &Connection, service: Option<ServiceId>) -> Sql<Vec<Root>> {
    let mut stmt = conn.prepare_cached(&format!(
        "{ROOT_SELECT} WHERE (?1 IS NULL OR r.service = ?1) ORDER BY r.service, r.name_key"
    ))?;
    let rows = stmt.query_map([service.map(|s| s.0)], root_row)?;
    let roots: Vec<Root> = rows
        .collect::<Sql<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect();
    with_access(conn, roots)
}

/// The root `id`.
pub fn root(conn: &Connection, id: RootId) -> Sql<Option<Root>> {
    let found = conn
        .prepare_cached(&format!("{ROOT_SELECT} WHERE r.id = ?"))?
        .query_row([id.0], root_row)
        .optional()?
        .flatten();
    Ok(with_access(conn, found.into_iter().collect())?.pop())
}

/// What a flat answer shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Filter {
    /// Everything carrying a `+ − ~` mark in one root.
    Changed(RootId),
    /// Every interesting name in one root.
    Interesting(RootId),
    /// Every directory of one root nobody has listed.
    NotOpened(RootId),
    /// Names containing this text, in every root of the project.
    Find(String),
}

/// `q` as a `LIKE` pattern matching it anywhere (`\` escapes).
fn like(q: &str) -> String {
    let mut out = String::with_capacity(q.len() + 2);
    out.push('%');
    for c in q.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('%');
    out
}

/// The nodes `filter` selects, at most `limit`, each with where it is.
/// Reads the store only; a find is a scan of the names (fine to a few
/// hundred thousand nodes).
pub fn flat(conn: &Connection, filter: &Filter, limit: usize) -> Sql<Vec<Hit>> {
    let order = "ORDER BY n.root, n.parent, n.kind != 0, n.name_key LIMIT ?";
    let nodes: Vec<Node> = match filter {
        Filter::Changed(root) => conn
            .prepare_cached(&format!(
                "SELECT {NODE_COLS} FROM {NODE_FROM}
                 WHERE n.root = ? AND n.change IN (1, 2, 3) {order}"
            ))?
            .query_map(params![root.0, as_i64(limit)], node_row)?
            .collect::<Sql<_>>()?,
        Filter::Interesting(root) => conn
            .prepare_cached(&format!(
                "SELECT {NODE_COLS} FROM {NODE_FROM}
                 WHERE n.root = ? AND n.interest != 0 AND n.change IN (0, 1, 3) {order}"
            ))?
            .query_map(params![root.0, as_i64(limit)], node_row)?
            .collect::<Sql<_>>()?,
        Filter::NotOpened(root) => conn
            .prepare_cached(&format!(
                "SELECT {NODE_COLS} FROM {NODE_FROM}
                 WHERE n.root = ? AND n.kind = 0 AND n.listed IS NULL
                     AND n.parent IS NOT NULL AND n.change IN (0, 1, 3) {order}"
            ))?
            .query_map(params![root.0, as_i64(limit)], node_row)?
            .collect::<Sql<_>>()?,
        Filter::Find(q) => {
            let q: String = q.chars().filter(|c| !c.is_control()).take(256).collect();
            if q.is_empty() {
                return Ok(Vec::new());
            }
            conn.prepare_cached(&format!(
                "SELECT {NODE_COLS} FROM {NODE_FROM}
                 WHERE n.parent IS NOT NULL AND n.change < 4
                     AND n.name_key LIKE ? ESCAPE '\\' {order}"
            ))?
            .query_map(params![like(&q.to_lowercase()), as_i64(limit)], node_row)?
            .collect::<Sql<_>>()?
        }
    };
    let mut names: HashMap<RootId, (String, ServiceId)> = HashMap::new();
    let mut dirs: HashMap<NodeId, Vec<String>> = HashMap::new();
    let mut out = Vec::with_capacity(nodes.len());
    for node in nodes {
        let (root_name, service) = match names.get(&node.root) {
            Some(v) => v.clone(),
            None => {
                let v: (String, i64) = conn
                    .prepare_cached("SELECT name, service FROM rt_roots WHERE id = ?")?
                    .query_row([node.root.0], |r| Ok((r.get(0)?, r.get(1)?)))?;
                let v = (v.0, ServiceId(v.1));
                names.insert(node.root, v.clone());
                v
            }
        };
        let dir = match node.parent {
            Some(p) => match dirs.get(&p) {
                Some(d) => d.clone(),
                None => {
                    let d = path(conn, p)?;
                    dirs.insert(p, d.clone());
                    d
                }
            },
            None => Vec::new(),
        };
        out.push(Hit {
            node,
            root_name,
            service,
            dir,
        });
    }
    Ok(out)
}
