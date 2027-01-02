//! Connection setup (pragmas, SQL functions) and schema migrations.
//!
//! The schema version lives in `PRAGMA user_version`; [`MIGRATIONS`]`[n]`
//! upgrades version `n` to `n + 1`, and the step after the last of them
//! (v9, the piece store) is Rust ([`super::migrate_pieces::run`]: it cuts,
//! hashes and packs). All pending steps, SQL and Rust alike, run in one
//! immediate transaction, so a failed upgrade leaves the file untouched.
//! A file that holds messages is copied beside itself before the v9 step
//! ([`super::migrate_pieces::backup`]). Files are stamped with
//! [`APPLICATION_ID`] so a foreign SQLite file is refused rather than
//! migrated.
//!
//! [`TEXT_HIT`](super::textsearch::TEXT_HIT) is how a text filter reaches SQL: the store works out the
//! matching rows before the statement ([`super::textsearch`]) and the
//! statement tests membership.

use std::path::Path;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use rusqlite::functions::FunctionFlags;
use rusqlite::{Connection, TransactionBehavior};

use super::entry::find_ci;
use super::migrate_pieces::{self, Progress};
use super::{HistoryError, HistoryResult};
use crate::net::Scheme;
use crate::scope::{SharedScope, UrlParts};

/// `PRAGMA application_id` of hexe history files (`"hxhi"`).
pub(crate) const APPLICATION_ID: i32 = 0x6878_6869;

/// The SQL schema migrations; index `n` upgrades version `n` → `n + 1`.
/// The step after the last one is [`PIECES_STEP`].
pub(crate) const MIGRATIONS: &[&str] = &[
    // v1: entries (metadata), messages (raw bytes), entries_fts (heads).
    "CREATE TABLE entries (
        id             INTEGER PRIMARY KEY AUTOINCREMENT,
        source         TEXT    NOT NULL,
        exchange_id    INTEGER,
        started_us     INTEGER NOT NULL,
        completed_us   INTEGER,
        connect_us     INTEGER,
        tls_us         INTEGER,
        ttfb_us        INTEGER,
        total_us       INTEGER,
        client_addr    TEXT,
        scheme         TEXT    NOT NULL,
        host           TEXT    NOT NULL,
        port           INTEGER NOT NULL,
        method         TEXT    NOT NULL,
        url            TEXT    NOT NULL,
        http_version   TEXT,
        status         INTEGER,
        req_len        INTEGER NOT NULL,
        resp_len       INTEGER,
        mime           TEXT,
        media_type     TEXT,
        title          TEXT,
        has_params     INTEGER NOT NULL,
        tls            INTEGER NOT NULL,
        outcome        TEXT    NOT NULL,
        error          TEXT,
        req_truncated  INTEGER NOT NULL,
        resp_truncated INTEGER NOT NULL,
        oversize       INTEGER NOT NULL,
        comment        TEXT,
        highlight      TEXT
    );
    CREATE INDEX entries_host    ON entries(host);
    CREATE INDEX entries_status  ON entries(status);
    CREATE INDEX entries_mime    ON entries(mime);
    CREATE INDEX entries_source  ON entries(source);
    CREATE INDEX entries_started ON entries(started_us);
    CREATE TABLE messages (
        id       INTEGER PRIMARY KEY REFERENCES entries(id) ON DELETE CASCADE,
        request  BLOB NOT NULL,
        response BLOB
    );
    CREATE VIRTUAL TABLE entries_fts USING fts5(url, host, heads, tokenize = 'trigram');",
    // v2 (B5): WebSocket connections and messages, linked to the upgrade
    // exchange's row (see `history::websocket`).
    "CREATE TABLE ws_connections (
        entry_id   INTEGER PRIMARY KEY REFERENCES entries(id) ON DELETE CASCADE,
        url        TEXT    NOT NULL,
        opened_us  INTEGER NOT NULL,
        closed_us  INTEGER,
        error      TEXT,
        kept       INTEGER NOT NULL DEFAULT 0,
        dropped    INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE websocket (
        id         INTEGER PRIMARY KEY AUTOINCREMENT,
        entry_id   INTEGER NOT NULL REFERENCES ws_connections(entry_id) ON DELETE CASCADE,
        seq        INTEGER NOT NULL,
        direction  TEXT    NOT NULL,
        time_us    INTEGER NOT NULL,
        opcode     INTEGER NOT NULL,
        length     INTEGER NOT NULL,
        wire_len   INTEGER NOT NULL,
        raw        BLOB    NOT NULL,
        payload    BLOB    NOT NULL,
        original   BLOB,
        compressed INTEGER NOT NULL,
        decoded    INTEGER NOT NULL,
        truncated  INTEGER NOT NULL,
        edited     INTEGER NOT NULL,
        dropped    INTEGER NOT NULL,
        note       TEXT
    );
    CREATE INDEX websocket_entry ON websocket(entry_id, id);",
    // v3: the Repeater tool was renamed Recast; its rows are tagged
    // `recast` from now on, so `source IN (…)` filters and source sorting
    // see one tag (`ToolSource::from_db` still reads `repeater`).
    "UPDATE entries SET source = 'recast' WHERE source = 'repeater';",
    // v4: the Intruder tool was renamed Ritual; same retagging as v3
    // (`ToolSource::from_db` still reads `intruder`).
    "UPDATE entries SET source = 'ritual' WHERE source = 'intruder';",
    // v5: the host filter compares `host = ? COLLATE NOCASE` (site map
    // origins, L7 request templates); `entries_host` is BINARY and cannot
    // serve it, so a NOCASE index does (L7 QA).
    "CREATE INDEX IF NOT EXISTS entries_host_nocase ON entries(host COLLATE NOCASE);",
    // v6 (R6): the Chromium `history-only` image policy looks a response up
    // by its exact request URL (`url = ?` plus host/port/scheme), so the
    // path+query column needs its own index (design §8.6).
    "CREATE INDEX IF NOT EXISTS entries_url ON entries(url);",
    // v7 (F1): transaction store v2. Lineage/audit columns on `entries`
    // (`parent_id`, `origin_ref`, `session_id`, `listener_port`) plus a
    // stable per-row `uuid`; content-addressed, deduped request/response
    // bodies in a `blobs` table that `messages` now references by hash.
    // `hexe_sha256` (registered in `migrate`) hashes the old inline blobs
    // once during the rewrite; afterwards the store hashes in Rust. All new
    // columns are nullable so existing hxhi files migrate with no backfill
    // beyond the generated uuid (spec §3 "Transaction row").
    "ALTER TABLE entries ADD COLUMN uuid          TEXT;
     ALTER TABLE entries ADD COLUMN parent_id     INTEGER;
     ALTER TABLE entries ADD COLUMN origin_ref    TEXT;
     ALTER TABLE entries ADD COLUMN session_id    TEXT;
     ALTER TABLE entries ADD COLUMN listener_port INTEGER;
     CREATE INDEX entries_parent_id ON entries(parent_id);
     CREATE INDEX entries_origin    ON entries(origin_ref);
     CREATE INDEX entries_session   ON entries(session_id);
     CREATE INDEX entries_listener  ON entries(listener_port);
     UPDATE entries SET uuid = lower(
         hex(randomblob(4)) || '-' || hex(randomblob(2)) || '-4' ||
         substr(hex(randomblob(2)), 2) || '-' ||
         substr('89ab', abs(random()) % 4 + 1, 1) ||
         substr(hex(randomblob(2)), 2) || '-' || hex(randomblob(6))
     ) WHERE uuid IS NULL;
     CREATE UNIQUE INDEX entries_uuid ON entries(uuid);
     CREATE TABLE blobs (
         hash     BLOB    PRIMARY KEY,
         len      INTEGER NOT NULL,
         bytes    BLOB    NOT NULL,
         refcount INTEGER NOT NULL
     );
     CREATE TABLE messages_v2 (
         id        INTEGER PRIMARY KEY REFERENCES entries(id) ON DELETE CASCADE,
         req_hash  BLOB    NOT NULL,
         resp_hash BLOB
     );
     INSERT INTO blobs (hash, len, bytes, refcount)
         SELECT hash, length(bytes), bytes, count(*) FROM (
             SELECT hexe_sha256(request) AS hash, request AS bytes FROM messages
             UNION ALL
             SELECT hexe_sha256(response), response FROM messages
                 WHERE response IS NOT NULL
         ) GROUP BY hash;
     INSERT INTO messages_v2 (id, req_hash, resp_hash)
         SELECT id, hexe_sha256(request),
                CASE WHEN response IS NULL THEN NULL ELSE hexe_sha256(response) END
         FROM messages;
     DROP TABLE messages;
     ALTER TABLE messages_v2 RENAME TO messages;
     CREATE INDEX messages_req_hash  ON messages(req_hash);
     CREATE INDEX messages_resp_hash ON messages(resp_hash);",
    // v8 (F5): indexes for the on-demand entity graph's pivots (storage.md
    // "for M9 pivots"). `host`/`status`/`url`/`source`/`origin_ref`/`parent_id`/
    // `session_id` already have single-column indexes (v1/v6/v7); the graph
    // additionally pivots on host+authority (`host, port` → service node) and
    // host+method (request-shape grouping), which these composites serve
    // without scanning. The findings↔entries and assets↔host joins resolve on
    // `host` (both sides indexed here and in their subsystem tables).
    "CREATE INDEX IF NOT EXISTS entries_host_port   ON entries(host, port);
     CREATE INDEX IF NOT EXISTS entries_host_method ON entries(host, method);",
];

/// The table of request originals (MR): one row per history row whose
/// request a match-and-replace rule changed; `rules` holds the rule ids,
/// comma-separated, `original` the bytes the client sent.
pub(crate) const REWRITES: &str = "CREATE TABLE IF NOT EXISTS rewrites (
        entry_id INTEGER PRIMARY KEY REFERENCES entries(id) ON DELETE CASCADE,
        rules    TEXT NOT NULL,
        original BLOB NOT NULL
    );";

/// What happened on the wire that a row's messages do not show
/// ([`crate::proxy::WireFacts::to_text`]); only rows with something to tell.
pub(crate) const WIRE_FACTS: &str = "CREATE TABLE IF NOT EXISTS wire_facts (
        entry_id INTEGER PRIMARY KEY REFERENCES entries(id) ON DELETE CASCADE,
        facts    TEXT NOT NULL
    );";

/// The step (0-based: it upgrades v8 → v9) that turns the `blobs` of
/// whole messages into recipes of pieces; Rust, not SQL.
pub(crate) const PIECES_STEP: usize = MIGRATIONS.len();

/// Newest schema version this build understands.
pub(crate) const SCHEMA_VERSION: i64 = PIECES_STEP as i64 + 1;

/// Name of the ASCII case-insensitive byte-substring SQL function.
pub(crate) const ICONTAINS: &str = "hexe_icontains";

/// Name of the "row is in the target scope" SQL function
/// (`hexe_in_scope(scheme, host, port, url)`, B6/G1).
pub(crate) const IN_SCOPE: &str = "hexe_in_scope";

/// The scope `in_scope_only` queries read: none attached (every row
/// matches), or a live scope plus whether an empty one means everything.
pub(crate) type ScopeSlot = Arc<RwLock<Option<(SharedScope, bool)>>>;

/// Registers [`IN_SCOPE`] on `conn`, reading `slot` on every call so scope
/// edits apply to the next query. Not deterministic: the answer changes
/// with the scope.
pub(crate) fn register_in_scope(conn: &Connection, slot: ScopeSlot) -> HistoryResult<()> {
    conn.create_scalar_function(IN_SCOPE, 4, FunctionFlags::SQLITE_UTF8, move |ctx| {
        let attached = slot.read().unwrap_or_else(PoisonError::into_inner).clone();
        let Some((shared, empty_means_everything)) = attached else {
            return Ok(true);
        };
        let scope = shared.get();
        if empty_means_everything && scope.has_no_enabled_rule() {
            return Ok(true);
        }
        let text = |i: usize| ctx.get_raw(i).as_str().ok();
        let scheme = text(0).and_then(|s| Scheme::from_bytes(s.as_bytes()));
        let port = ctx
            .get_raw(2)
            .as_i64()
            .ok()
            .and_then(|p| u16::try_from(p).ok());
        Ok(match (scheme, text(1), port, text(3)) {
            (Some(scheme), Some(host), Some(port), Some(url)) => {
                let url = UrlParts::new(scheme, host, port, url);
                if empty_means_everything {
                    scope.in_scope_or_everything(&url)
                } else {
                    scope.is_in_scope(&url)
                }
            }
            _ => false,
        })
    })?;
    Ok(())
}

/// Name of the SQL function hashing a BLOB to its 32-byte SHA-256, used by
/// the v7 migration to content-address the old inline message bodies.
pub(crate) const SHA256: &str = "hexe_sha256";

/// Registers [`SHA256`] on `conn`. Deterministic: the same bytes always hash
/// to the same value, so the migration's `GROUP BY hash` dedupes correctly.
pub(crate) fn register_sha256(conn: &Connection) -> HistoryResult<()> {
    use sha2::{Digest, Sha256};
    conn.create_scalar_function(
        SHA256,
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            let bytes = ctx
                .get_raw(0)
                .as_bytes_or_null()
                .ok()
                .flatten()
                .unwrap_or_default();
            Ok(Sha256::digest(bytes).to_vec())
        },
    )?;
    Ok(())
}

/// Pragmas and functions common to every connection.
pub(crate) fn configure(conn: &Connection, busy_timeout: Duration) -> HistoryResult<()> {
    conn.busy_timeout(busy_timeout)?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    conn.pragma_update(None, "cache_size", -16_384)?;
    conn.create_scalar_function(
        ICONTAINS,
        2,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            let hay = ctx.get_raw(0).as_bytes_or_null().ok().flatten();
            let needle = ctx.get_raw(1).as_bytes_or_null().ok().flatten();
            Ok(match (hay, needle) {
                (Some(h), Some(n)) => find_ci(h, n).is_some(),
                _ => false,
            })
        },
    )?;
    Ok(())
}

/// Switches a file database to WAL with `synchronous = NORMAL` (durable
/// across application crashes; an OS crash may lose the last commits).
pub(crate) fn enable_wal(conn: &Connection) -> HistoryResult<()> {
    let mode: String = conn.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get(0))?;
    if !mode.eq_ignore_ascii_case("wal") {
        tracing::warn!(mode = %mode, "history database did not switch to WAL");
    }
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    Ok(())
}

/// What [`migrate_with`] did.
#[derive(Debug, Default)]
pub(crate) struct Migrated {
    /// Rows the piece-store step rewrote (0: nothing to compact).
    pub rewritten: u64,
    /// The copy kept beside the file, if one was made or found.
    pub backup: Option<std::path::PathBuf>,
}

/// Checks ownership and brings the schema up to [`SCHEMA_VERSION`].
pub(crate) fn migrate(conn: &mut Connection) -> HistoryResult<()> {
    migrate_with(conn, None, &mut |_| {}).map(|_| ())
}

/// The file's `application_id` and schema version, refused when it is not
/// ours or newer than this build.
fn ownership(conn: &Connection) -> HistoryResult<(i32, i64)> {
    let app_id: i32 = conn.pragma_query_value(None, "application_id", |r| r.get(0))?;
    let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if app_id != 0 && app_id != APPLICATION_ID {
        return Err(HistoryError::ForeignDatabase(app_id));
    }
    // An unstamped file is only adopted if it is empty: hexe stamps the
    // application_id in the same transaction as the first migration, so an
    // unstamped file with a schema version or tables belongs to someone else.
    if app_id == 0 {
        let tables: i64 = conn.query_row(
            "SELECT count(*) FROM sqlite_schema WHERE type = 'table'",
            [],
            |r| r.get(0),
        )?;
        if tables > 0 || version != 0 {
            return Err(HistoryError::ForeignDatabase(0));
        }
    }
    if version > SCHEMA_VERSION {
        return Err(HistoryError::SchemaTooNew {
            found: version,
            supported: SCHEMA_VERSION,
        });
    }
    Ok((app_id, version))
}

/// [`migrate`] for the database file `file` (`None`: in memory, no copy),
/// reporting the piece-store step's progress.
///
/// Before the transaction, a file of ours below v9 that holds message rows
/// is copied beside itself ([`migrate_pieces::backup`]); if that fails,
/// nothing is migrated. Then every pending step runs in one immediate
/// transaction: any failure rolls all of them back.
/// Whether `conn` holds a file of ours from before the piece store (its
/// next open is the one-time upgrade). False when that cannot be read.
pub(crate) fn needs_pieces_upgrade(conn: &Connection) -> bool {
    pieces_upgrade_due(conn) == Some(true)
}

/// [`needs_pieces_upgrade`], or `None` when SQLite cannot read the file.
pub(crate) fn pieces_upgrade_due(conn: &Connection) -> Option<bool> {
    ownership(conn)
        .ok()
        .map(|(app_id, version)| before_pieces(app_id, version))
}

/// [`needs_pieces_upgrade`] from the file's header, for when SQLite cannot
/// read it (a read-only folder refuses the files a read needs). The header
/// holds the user version at byte 60 and the application id at byte 68.
pub(crate) fn header_needs_pieces_upgrade(path: &Path) -> bool {
    use std::io::Read;
    let mut header = [0u8; 72];
    let read = std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut header));
    if read.is_err() || !header.starts_with(b"SQLite format 3\0") {
        return false;
    }
    let at = |i: usize| {
        header
            .get(i..i + 4)
            .and_then(|b| <[u8; 4]>::try_from(b).ok())
            .map_or(0, i32::from_be_bytes)
    };
    before_pieces(at(68), i64::from(at(60)))
}

/// Ours, and at a schema version the piece-store step still has to run on.
fn before_pieces(app_id: i32, version: i64) -> bool {
    app_id == APPLICATION_ID
        && usize::try_from(version).is_ok_and(|v| (1..=PIECES_STEP).contains(&v))
}

pub(crate) fn migrate_with(
    conn: &mut Connection,
    file: Option<&Path>,
    progress: Progress<'_>,
) -> HistoryResult<Migrated> {
    // The v7 migration rewrites the inline message bodies into
    // content-addressed blobs with this function; register it here so a
    // bare `migrate` call (e.g. a plan test) works without `configure`.
    register_sha256(conn)?;
    let mut out = Migrated::default();
    // A file of ours from before the piece store: every error from here
    // on is an upgrade failure, never a damaged file (QA-PS3-1).
    let mut upgrading = false;
    if let Some(file) = file {
        // `messages` exists from v1 on; from v7 on its bytes are in `blobs`
        // (older files reach v8 first, in the same transaction).
        upgrading = needs_pieces_upgrade(conn);
        if upgrading {
            let rows: bool = conn
                .query_row("SELECT EXISTS (SELECT 1 FROM messages)", [], |r| r.get(0))
                .map_err(|e| migrate_pieces::upgrade_failed(e.into()))?;
            if rows {
                out.backup = Some(migrate_pieces::backup(conn, file, progress)?);
            }
            // Before the rewrite, so the compaction after it lays the file
            // out for incremental vacuuming (it takes effect at `VACUUM`).
            conn.pragma_update(None, "auto_vacuum", "INCREMENTAL")
                .map_err(|e| migrate_pieces::upgrade_failed(e.into()))?;
        }
    }
    let done = (|| -> HistoryResult<u64> {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (_, version) = ownership(&tx)?;
        let start = usize::try_from(version).unwrap_or(0);
        let mut rewritten = 0;
        for step in start..=PIECES_STEP {
            match MIGRATIONS.get(step) {
                Some(sql) => tx.execute_batch(sql)?,
                None => rewritten = migrate_pieces::run(&tx, progress)?,
            }
            tx.pragma_update(None, "user_version", step as i64 + 1)?;
            tracing::info!(to = step + 1, "history schema migrated");
        }
        // MR: the original of a request a match-and-replace rule changed.
        // A side table with no version step, so a file stays readable by
        // the builds before it (they never look at it; a row deleted there
        // still takes its original along, foreign keys being on).
        tx.execute_batch(REWRITES)?;
        tx.execute_batch(WIRE_FACTS)?;
        tx.execute_batch(super::tags::TAGS)?;
        tx.pragma_update(None, "application_id", APPLICATION_ID)?;
        tx.commit()?;
        Ok(rewritten)
    })();
    match done {
        Ok(rewritten) => {
            out.rewritten = rewritten;
            Ok(out)
        }
        Err(e) if upgrading => Err(migrate_pieces::upgrade_failed(e)),
        Err(e) => Err(e),
    }
}
