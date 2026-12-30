//! [`AssetStore`]: the project's `assets.sqlite`.
//!
//! # Schema
//!
//! - `imports`: one row per imported file (name, SHA-256 `UNIQUE`, format,
//!   nmap version and args, scan start, counts).
//! - `hosts`: keyed by `key` (`ip:<addr>`, or `name:<validated name>` for
//!   a host without an IP); state, MAC, OS guess, host scripts (JSON),
//!   notes, first/last seen, last import. `host_addresses` and
//!   `host_names` (with source and `validated`) hang off it.
//! - `services`: `UNIQUE (host, proto, port)`; nmap fields, CPEs and
//!   scripts as JSON, first/last seen, last import.
//! - `observations`: what each import reported per service (never
//!   rewritten), the history behind a service's current fields.
//! - `jobs`: one row per job of the jobs manager (S4, [`crate::jobs`];
//!   v3 adds its state, label, target, hosts, blobs' codecs and the
//!   re-run spec). See `store/jobs.rs`.
//! - `discovered_urls`, `tls_results`: job results under their service
//!   (S5; v4 adds their times), written by [`AssetStore::finish_job`] in
//!   the job's own transaction. See `store/results.rs`.
//! - `smb_results` (v5, S7): nxc results under their service, filed the
//!   same way.
//! - v6 (L4): `imports` counts what an import skipped (down hosts, hosts
//!   without a usable address, zoned IPv6 hosts, bad ports); `jobs` counts
//!   what became of an ffuf run's hits (kept, invalid, another host, over
//!   a cap; [`UrlTally`]).
//! - v7 (L1): `jobs.asset_import` keeps what became of a finished nmap
//!   job's output ([`crate::jobs::JobImport`]).
//! - v8 (L8): ffuf JSON imports. `imports` counts what became of the
//!   hits and names skipped origins; `discovered_urls.import` names the
//!   import that filed a URL; `services.source` marks a service added
//!   from an ffuf report (`ffuf import`); `jobs.urls_foreign_hosts` names
//!   the hosts behind a run's "for another host".
//! - v11 (playtest F4): `job_hosts` links a finished job to the hosts its
//!   results were filed on ([`AssetStore::file_job_results`], `store/filed.rs`).
//!
//! **Store convergence (F5).** These tables live in the one engagement DB
//! (the traffic store, `PRAGMA application_id = "hxhi"`), alongside history and
//! findings; `AssetStore` opens its own connection on that shared file. No
//! assets table name collides with a history or findings table, so none is
//! renamed. The schema version is kept per-subsystem in a shared
//! `subsystem_schema(name, version)` table (history keeps `PRAGMA
//! user_version`), so the subsystems migrate independently. A pre-F5 standalone
//! `assets.sqlite` (`"hxas"`) is absorbed once (see
//! [`AssetStore::absorb_legacy`]) and then retired. A foreign or newer file is
//! refused, never migrated.
//!
//! A file is sniffed first ([`super::sniff`]): nmap's normal output and
//! other wrong files are refused with what to import instead, UTF-16 is
//! decoded. ffuf JSON (L8) is filed by origin under the services it
//! matches (`store/ffuf.rs`); [`AssetStore::import_spec`] imports a glob
//! or an `-oA` set as one batch. A finished nmap job's XML is imported the same way
//! ([`AssetStore::import_job_output`], L1) as `job #N nmap`.
//!
//! An import is read (≤ [`MAX_IMPORT_BYTES`]), hashed and parsed on the
//! blocking pool, then merged in **one** immediate transaction: a file that
//! fails to parse, or a database error halfway, leaves nothing behind.
//! Nothing is ever deleted: re-imports update fields, append observations
//! and mark ports the host's latest import did not list
//! ([`Service::seen_in_last_import`]). Every method needs a tokio runtime;
//! content never reaches the log, only ids, counts and error classes.
//!
//! # Merge rules
//!
//! - A host is found by its key (`ip:<canonical addr>`, see
//!   [`validate::ip`]: an IPv4-mapped address is the IPv4 host) or by an
//!   address it already owns; a host without an IP by its first validated
//!   name. A host that changes IP is a new host (the old one keeps its
//!   services); two hosts may share a name.
//! - "Latest" is by **scan time**, not import order: each host keeps the
//!   scan time of the import that last spoke for it (`last_scan_us`; the
//!   host's `endtime`, else `starttime`, else the run's `start`, else the
//!   import time — grepable files carry no Unix time, so they count as
//!   scanned when imported). An import whose scan is older than that only
//!   fills gaps (fields still unknown), widens first/last seen and appends
//!   observations; it never changes state, fields or `last_import`, so
//!   importing last week's scan after today's does not mark today's ports
//!   "not seen". Equal times count as newer.
//! - A newer import that reports a host down sets its state and
//!   `last_import` (none of its services is then seen in the last import);
//!   a down host we do not know is skipped.
//! - Grepable output only fills gaps in service fields and the OS name.
//! - A name reported without a type (grepable) is stored with source
//!   `scan` unless the host already has it; a typed name (`user`, `PTR`)
//!   replaces the same name's `scan` row.
//!
//! # Stored text
//!
//! Hostnames that fail [`validate::hostname`], banners, script output,
//! CPEs, OS names, the file name and nmap's `args` are stored **exactly as
//! reported** (cut at the parser's caps; invalid UTF-8 as U+FFFD), which
//! includes control characters, ESC/OSC sequences and NUL. The Services
//! view (S2) must render every such field through the C3 escape model and
//! may only feed `validated` names, [`Host::addresses`] and ports into
//! action templates (S3).

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Transaction};
use sha2::{Digest, Sha256};

use super::batch::{BatchOutcome, FileOutcome, OriginPolicy, SetOutcome, UnmatchedOrigin};
use super::gnmap::parse_gnmap_with;
use super::model::{
    Host, HostId, Hostname, HostnameSource, ImportCounts, ImportFormat, ImportId, ImportOutcome,
    ImportRecord, Observation, Proto, ScriptOutput, Service, ServiceId, Tunnel,
};
use super::sniff::{decode_utf16, sniff, text_encoding, Encoding, Sniffed};
use super::validate;
use crate::project::fsutil::{read_bounded, ReadError};
use crate::tools::{parse_nmap_xml_with, NmapLimits, NmapRun};

mod api;
mod ffuf;
mod filed;
mod fresh;
mod jobs;
mod remove;
mod results;
mod rtree;
pub use api::{api_server, ApiImport, ApiOperation, ApiOutcome, ApiSource, API_SOURCE};
pub use jobs::{FinishedJob, StoredBlob};
pub use remove::{
    Removal, RemoveTarget, StoredRemoval, MAX_LISTED_REMOVALS, MAX_REMOVED_RULES,
    MAX_REMOVE_TARGETS,
};
pub use results::{natural_cmp, UrlTally, MAX_SMB_RESULTS, MAX_TLS_RESULTS, MAX_URLS_PER_SERVICE};

/// File name of the assets database in a project directory.
pub const DB_FILE: &str = "assets.sqlite";
/// Largest file an import reads (256 MiB).
pub const MAX_IMPORT_BYTES: u64 = 256 * 1024 * 1024;
/// `PRAGMA application_id` of the one engagement DB (`"hxhi"`, the traffic
/// store) the assets tables now live in (F5 convergence). Stamped on the
/// shared file and on a fresh in-memory database.
const APPLICATION_ID: i32 = 0x6878_6869;
/// `PRAGMA application_id` of a pre-F5 standalone `assets.sqlite` (`"hxas"`).
/// Accepted on open (tolerated) and recognised by [`AssetStore::absorb_legacy`]
/// when folding such a file into the engagement DB.
const LEGACY_APPLICATION_ID: i32 = 0x6878_6173;
/// Name of this subsystem's row in the shared `subsystem_schema` table.
const SUBSYSTEM: &str = "assets";

/// Schema migrations; index `n` upgrades version `n` → `n + 1`.
const MIGRATIONS: &[&str] = &[
    // v1
    "CREATE TABLE imports (
        id               INTEGER PRIMARY KEY,
        file_name        TEXT    NOT NULL,
        sha256           BLOB    NOT NULL UNIQUE,
        format           TEXT    NOT NULL,
        scanner_version  TEXT,
        nmap_args        TEXT,
        started_us       INTEGER,
        imported_us      INTEGER NOT NULL,
        hosts_new        INTEGER NOT NULL DEFAULT 0,
        hosts_updated    INTEGER NOT NULL DEFAULT 0,
        hosts_skipped    INTEGER NOT NULL DEFAULT 0,
        services_new     INTEGER NOT NULL DEFAULT 0,
        services_updated INTEGER NOT NULL DEFAULT 0,
        services_seen    INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE hosts (
        id            INTEGER PRIMARY KEY,
        key           TEXT    NOT NULL UNIQUE,
        state         TEXT    NOT NULL,
        mac           TEXT,
        os            TEXT,
        os_accuracy   INTEGER,
        os_cpe        TEXT    NOT NULL DEFAULT '[]',
        scripts       TEXT    NOT NULL DEFAULT '[]',
        notes         TEXT    NOT NULL DEFAULT '',
        first_seen_us INTEGER NOT NULL,
        last_seen_us  INTEGER NOT NULL,
        last_import   INTEGER REFERENCES imports(id)
    );
    CREATE TABLE host_addresses (
        host INTEGER NOT NULL REFERENCES hosts(id) ON DELETE CASCADE,
        addr TEXT    NOT NULL UNIQUE,
        PRIMARY KEY (host, addr)
    ) WITHOUT ROWID;
    CREATE TABLE host_names (
        host      INTEGER NOT NULL REFERENCES hosts(id) ON DELETE CASCADE,
        name      TEXT    NOT NULL,
        source    TEXT    NOT NULL,
        validated INTEGER NOT NULL,
        PRIMARY KEY (host, name, source)
    ) WITHOUT ROWID;
    CREATE INDEX host_names_name ON host_names(name) WHERE validated = 1;
    CREATE TABLE services (
        id            INTEGER PRIMARY KEY,
        host          INTEGER NOT NULL REFERENCES hosts(id) ON DELETE CASCADE,
        proto         TEXT    NOT NULL,
        port          INTEGER NOT NULL,
        state         TEXT    NOT NULL,
        name          TEXT,
        product       TEXT,
        version       TEXT,
        extrainfo     TEXT,
        ostype        TEXT,
        tunnel        TEXT,
        cpe           TEXT    NOT NULL DEFAULT '[]',
        scripts       TEXT    NOT NULL DEFAULT '[]',
        first_seen_us INTEGER NOT NULL,
        last_seen_us  INTEGER NOT NULL,
        last_import   INTEGER REFERENCES imports(id),
        UNIQUE (host, proto, port)
    );
    CREATE TABLE observations (
        id      INTEGER PRIMARY KEY,
        import  INTEGER NOT NULL REFERENCES imports(id),
        service INTEGER NOT NULL REFERENCES services(id) ON DELETE CASCADE,
        state   TEXT    NOT NULL,
        name    TEXT,
        product TEXT,
        version TEXT
    );
    CREATE INDEX observations_service ON observations(service, import);
    CREATE TABLE jobs (
        id              INTEGER PRIMARY KEY,
        action_id       TEXT    NOT NULL,
        action_version  INTEGER NOT NULL,
        service         INTEGER REFERENCES services(id),
        host            INTEGER REFERENCES hosts(id),
        argv_redacted   TEXT    NOT NULL,
        display_command TEXT    NOT NULL,
        started_us      INTEGER NOT NULL,
        ended_us        INTEGER,
        exit_code       INTEGER,
        cancelled       INTEGER NOT NULL DEFAULT 0,
        scope_decision  TEXT    NOT NULL,
        scope_override  TEXT,
        output          BLOB,
        output_len      INTEGER NOT NULL DEFAULT 0,
        parsed          TEXT,
        truncated       INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX jobs_service ON jobs(service);
    CREATE INDEX jobs_host ON jobs(host);
    CREATE TABLE discovered_urls (
        id           INTEGER PRIMARY KEY,
        service      INTEGER NOT NULL REFERENCES services(id) ON DELETE CASCADE,
        url          TEXT    NOT NULL,
        status       INTEGER,
        length       INTEGER,
        words        INTEGER,
        lines        INTEGER,
        content_type TEXT,
        redirect     TEXT,
        job          INTEGER REFERENCES jobs(id),
        UNIQUE (service, url)
    );
    CREATE TABLE tls_results (
        id      INTEGER PRIMARY KEY,
        job     INTEGER NOT NULL REFERENCES jobs(id),
        service INTEGER NOT NULL REFERENCES services(id) ON DELETE CASCADE,
        body    TEXT    NOT NULL
    );
    CREATE INDEX tls_results_service ON tls_results(service);",
    // v2: scan time of the import that last spoke for a host (merge order).
    "ALTER TABLE hosts ADD COLUMN last_scan_us INTEGER;",
    // v3: the jobs manager (S4). `started_us` keeps the submit time (it is
    // NOT NULL since v1); `running_us` is when the process started. Blobs
    // name their codec (`zstd` or `raw`); `spec` (the command as submitted,
    // JSON) is kept only for jobs without secrets, for re-runs.
    "ALTER TABLE jobs ADD COLUMN label TEXT NOT NULL DEFAULT '';
    ALTER TABLE jobs ADD COLUMN tool TEXT NOT NULL DEFAULT '';
    ALTER TABLE jobs ADD COLUMN target TEXT NOT NULL DEFAULT '';
    ALTER TABLE jobs ADD COLUMN hosts TEXT NOT NULL DEFAULT '[]';
    ALTER TABLE jobs ADD COLUMN state TEXT NOT NULL DEFAULT 'done';
    ALTER TABLE jobs ADD COLUMN running_us INTEGER;
    ALTER TABLE jobs ADD COLUMN signal INTEGER;
    ALTER TABLE jobs ADD COLUMN timed_out INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE jobs ADD COLUMN error TEXT;
    ALTER TABLE jobs ADD COLUMN results INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE jobs ADD COLUMN output_codec TEXT NOT NULL DEFAULT 'raw';
    ALTER TABLE jobs ADD COLUMN transcript BLOB;
    ALTER TABLE jobs ADD COLUMN transcript_len INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE jobs ADD COLUMN transcript_codec TEXT NOT NULL DEFAULT 'raw';
    ALTER TABLE jobs ADD COLUMN spec TEXT;
    CREATE INDEX jobs_state ON jobs(state);",
    // v4: job results under their service (S5). `tls_results.body` is a
    // `TlsResult` as JSON.
    "ALTER TABLE discovered_urls ADD COLUMN first_seen_us INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE discovered_urls ADD COLUMN last_seen_us INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE tls_results ADD COLUMN at_us INTEGER NOT NULL DEFAULT 0;
    CREATE INDEX discovered_urls_job ON discovered_urls(job);",
    // v5: nxc SMB results under their service (S7). `body` is an
    // `SmbResult` as JSON.
    "CREATE TABLE smb_results (
        id      INTEGER PRIMARY KEY,
        job     INTEGER NOT NULL REFERENCES jobs(id),
        service INTEGER NOT NULL REFERENCES services(id) ON DELETE CASCADE,
        body    TEXT    NOT NULL,
        at_us   INTEGER NOT NULL
    );
    CREATE INDEX smb_results_service ON smb_results(service);",
    // v6 (L4): what an import dropped, and what an ffuf job's hits became
    // (kept, invalid, another host, over the cap; QA-176).
    "ALTER TABLE imports ADD COLUMN hosts_down INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE imports ADD COLUMN hosts_unaddressed INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE imports ADD COLUMN hosts_zoned INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE imports ADD COLUMN ports_skipped INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE jobs ADD COLUMN urls_kept INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE jobs ADD COLUMN urls_invalid INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE jobs ADD COLUMN urls_foreign INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE jobs ADD COLUMN urls_capped INTEGER NOT NULL DEFAULT 0;",
    // v7 (L1): what became of a finished nmap job's output in the assets
    // (a `JobImport` as JSON).
    "ALTER TABLE jobs ADD COLUMN asset_import TEXT;",
    // v8 (L8): ffuf JSON imports. What became of an import's hits (kept,
    // on how many services, invalid, on skipped origins, over a cap) and
    // the skipped origins; the hosts behind a job's "for another host";
    // which import filed a URL; where a service no scan reported came
    // from (`ffuf import`).
    "ALTER TABLE imports ADD COLUMN urls_kept INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE imports ADD COLUMN urls_services INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE imports ADD COLUMN urls_invalid INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE imports ADD COLUMN urls_skipped INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE imports ADD COLUMN urls_capped INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE imports ADD COLUMN origins_skipped TEXT NOT NULL DEFAULT '[]';
    ALTER TABLE jobs ADD COLUMN urls_foreign_hosts TEXT NOT NULL DEFAULT '[]';
    ALTER TABLE discovered_urls ADD COLUMN import INTEGER;
    ALTER TABLE services ADD COLUMN source TEXT;",
    // v9 (F5): index the on-demand entity graph's service pivot
    // (storage.md "for M9 pivots"). `services(host, proto, port)` is already
    // UNIQUE (host-scoped lookups), and host names/addresses are indexed, so
    // the missing pivot is "which hosts expose port N" — a cross-host port
    // scan the graph derives `host → service` edges from.
    "CREATE INDEX IF NOT EXISTS services_port ON services(port);",
    // v10 (playtest J1): what the user removed from the Map. Captured
    // traffic stays in history; a rule keeps the rows up to `cut` (a
    // history id) off the site map. NULL host, port or path is "every".
    "CREATE TABLE map_removed (
        id         INTEGER PRIMARY KEY,
        host       TEXT,
        port       INTEGER,
        path       TEXT,
        subtree    INTEGER NOT NULL DEFAULT 0,
        cut        INTEGER NOT NULL,
        removed_us INTEGER NOT NULL
    );
    CREATE INDEX map_removed_at ON map_removed(host, port, path);",
    // v11 (playtest F4): which finished job filed results on which host
    // (a subfinder name, an ffuf run's own target), so the host's card can
    // name the job. URLs, TLS and SMB rows carry their job already.
    "CREATE TABLE job_hosts (
        job  INTEGER NOT NULL REFERENCES jobs(id),
        host INTEGER NOT NULL REFERENCES hosts(id) ON DELETE CASCADE,
        PRIMARY KEY (job, host)
    ) WITHOUT ROWID;
    CREATE INDEX job_hosts_host ON job_hosts(host);",
    // v12 (MAP-SRC): the remote tree (shares, folders and files HEXE
    // learned about a service) and downloaded evidence. See `rtree::store`.
    crate::rtree::store::SCHEMA,
    // v13 (OPENAPI): what an API description says about a discovered URL.
    // See `store::api`.
    "CREATE TABLE api_operations (
        id      INTEGER PRIMARY KEY,
        url     INTEGER NOT NULL REFERENCES discovered_urls(id) ON DELETE CASCADE,
        method  TEXT    NOT NULL,
        summary TEXT    NOT NULL,
        sketch  TEXT    NOT NULL,
        UNIQUE (url, method)
    );",
];

/// Why an asset operation failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum AssetsError {
    /// The database file could not be opened or created.
    #[error("cannot open assets database {}: {source}", path.display())]
    Open {
        /// The file.
        path: PathBuf,
        /// Why.
        source: rusqlite::Error,
    },
    /// The file belongs to another application or a newer hexe.
    #[error("{} is not an assets database this hexe can use", path.display())]
    Foreign {
        /// The file.
        path: PathBuf,
    },
    /// Another process holds the database lock.
    #[error("assets database is locked by another process")]
    Locked,
    /// Any other SQLite error.
    #[error("assets database error: {0}")]
    Database(rusqlite::Error),
    /// File-system error.
    #[error("{} · {}", crate::project::fsutil::io_reason(source), path.display())]
    Io {
        /// The path.
        path: PathBuf,
        /// Why.
        source: io::Error,
    },
    /// The file to import does not exist.
    #[error("no such file · {}", .0.display())]
    NotFound(PathBuf),
    /// The path to import is a directory or device.
    #[error("not a regular file · {}", .0.display())]
    NotAFile(PathBuf),
    /// The file to import is over [`MAX_IMPORT_BYTES`].
    #[error("scan file is too large · {} (the limit is {})", mib(*size), mib(*max))]
    TooLarge {
        /// Its size.
        size: u64,
        /// The limit.
        max: u64,
    },
    /// Neither nmap XML, grepable output nor ffuf JSON.
    #[error("not a scan file · hexe reads nmap XML (-oX), grepable (-oG) or ffuf JSON (-of json)")]
    UnknownFormat,
    /// A glob matched no file (L8).
    #[error("no file matches · {}", .0.display())]
    NoMatch(PathBuf),
    /// A glob matched more files than one import takes (L8).
    #[error("{count} files match · one import takes at most {max}")]
    TooManyFiles {
        /// How many matched.
        count: usize,
        /// The limit ([`super::batch::MAX_BATCH_FILES`]).
        max: usize,
    },
    /// A path pattern hexe does not expand (L8).
    #[error("cannot use this pattern · {0}")]
    BadPattern(String),
    /// A file people pick by mistake (nmap's normal output, ffuf JSON, …):
    /// what it is and what to import instead (L4, QA-191).
    #[error("{}", .0.advice().unwrap_or("not a scan file"))]
    WrongFile(Sniffed),
    /// The file is malformed or over a cap; nothing was imported.
    #[error("{0} · nothing was imported")]
    Parse(String),
    /// The blocking task died or there is no runtime.
    #[error("assets task failed: {0}")]
    Worker(String),
    /// A stored row no longer decodes.
    #[error("assets database is damaged: {0}")]
    Corrupt(String),
    /// More things named than one removal takes (playtest J2).
    #[error("{count} entries match · one removal takes at most {max}")]
    TooManyToRemove {
        /// How many were named.
        count: usize,
        /// The limit ([`MAX_REMOVE_TARGETS`]).
        max: usize,
    },
    /// Something the last removal took exists again; nothing was restored
    /// (playtest J1).
    #[error("cannot restore · some of it came back since it was removed")]
    RestoreConflict,
}

impl From<rusqlite::Error> for AssetsError {
    fn from(e: rusqlite::Error) -> Self {
        match e.sqlite_error_code() {
            Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked) => {
                Self::Locked
            }
            _ => Self::Database(e),
        }
    }
}

/// `n` bytes in MiB for a message (`400.0 MiB`, `256 MiB`).
fn mib(n: u64) -> String {
    const MIB: u64 = 1024 * 1024;
    let whole = n / MIB;
    if n.is_multiple_of(MIB) {
        format!("{whole} MiB")
    } else {
        format!("{whole}.{} MiB", n % MIB * 10 / MIB)
    }
}

/// What a scan parser's error says, for the import's refusal: the
/// parser's message without the `cannot parse nmap output:` lead.
fn parse_reason(e: &crate::tools::ToolError) -> String {
    match e {
        crate::tools::ToolError::Parse { tool, message } if tool == "gnmap" => {
            format!("cannot read this grepable (-oG) file · {message}")
        }
        crate::tools::ToolError::Parse { message, .. } => {
            if message == crate::tools::NMAP_ENDS_EARLY {
                message.clone()
            } else {
                format!("cannot read this nmap XML · {message}")
            }
        }
        other => other.to_string(),
    }
}

/// Where an import's bytes came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ImportSource {
    /// The import's name (a file name, or `job #N nmap`).
    pub name: String,
    /// The command line to record instead of the file's own (a job's).
    pub args: Option<String>,
}

/// Result alias of this module.
pub type AssetsResult<T> = Result<T, AssetsError>;

/// Store settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetOptions {
    /// How long a statement waits for a lock before [`AssetsError::Locked`].
    pub busy_timeout: Duration,
    /// Parse caps for imported files.
    pub limits: NmapLimits,
    /// Largest file an import reads.
    pub max_file: u64,
}

impl Default for AssetOptions {
    fn default() -> Self {
        Self {
            busy_timeout: Duration::from_secs(5),
            limits: NmapLimits::default(),
            max_file: MAX_IMPORT_BYTES,
        }
    }
}

/// The asset database of one project. Cheap to clone (shared handle).
#[derive(Clone)]
pub struct AssetStore {
    inner: Arc<Inner>,
}

struct Inner {
    conn: Mutex<Connection>,
    path: Option<PathBuf>,
    options: AssetOptions,
    /// Change notifications ([`AssetStore::subscribe`]).
    events: tokio::sync::broadcast::Sender<AssetsEvent>,
    /// Moves on every committed write ([`AssetStore::generation`]).
    generation: crate::generation::Generation,
    /// What the last removal took, while its rows are still kept for
    /// [`AssetStore::restore_removed`] (this session only).
    undo: Mutex<Option<Removal>>,
    /// Moves whenever the Map's removal rules change
    /// ([`AssetStore::removed_version`]).
    removed_version: std::sync::atomic::AtomicU64,
}

/// Capacity of the [`AssetsEvent`] channel. The event is coarse, so a
/// receiver that lagged has lost nothing: it re-reads either way.
const EVENT_CAPACITY: usize = 64;

/// A change to the asset tables ([`AssetStore::subscribe`]). Sent after the
/// write committed and its connection lock was released.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum AssetsEvent {
    /// Hosts, services, discovered URLs or job results may have changed
    /// (an import, a job's results, an absorbed legacy file). Coarse on
    /// purpose: re-read what you show.
    Changed {
        /// [`AssetStore::generation`] after the write.
        generation: u64,
    },
}

/// Records a write and announces it when dropped. Every writer creates one
/// first thing **inside** its blocking closure, so it drops on the blocking
/// thread once the closure is done (the transaction committed or rolled
/// back), and also when the caller's future was dropped mid-await: the
/// closure still runs to the end, and a write that committed without moving
/// [`AssetStore::generation`] would let the entity-graph world serve stale
/// rows (EG2). It announces on an error too: a batch import may have
/// committed some files before one failed.
struct Announce(Arc<Inner>);

impl Announce {
    /// The guard for one write to `inner`.
    fn new(inner: &Arc<Inner>) -> Self {
        Self(Arc::clone(inner))
    }
}

impl Drop for Announce {
    fn drop(&mut self) {
        let generation = self.0.generation.bump();
        // No subscriber is fine.
        let _ = self.0.events.send(AssetsEvent::Changed { generation });
    }
}

impl fmt::Debug for AssetStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AssetStore")
            .field("path", &self.inner.path)
            .finish_non_exhaustive()
    }
}

impl AssetStore {
    /// Opens (creating if needed, 0600) the database file at `path`,
    /// enables WAL and migrates the schema.
    pub async fn open(path: impl Into<PathBuf>, options: AssetOptions) -> AssetsResult<Self> {
        let path = path.into();
        run_blocking(move || Self::open_file(path, options)).await
    }

    /// A private in-memory database (tests, throwaway sessions).
    pub async fn open_in_memory(options: AssetOptions) -> AssetsResult<Self> {
        run_blocking(move || {
            let mut conn = Connection::open_in_memory()?;
            configure(&conn, options.busy_timeout)?;
            migrate(&mut conn, Path::new(":memory:"))?;
            Ok(Self::from_parts(conn, None, options))
        })
        .await
    }

    fn open_file(path: PathBuf, options: AssetOptions) -> AssetsResult<Self> {
        ensure_private_file(&path).map_err(|source| AssetsError::Io {
            path: path.clone(),
            source,
        })?;
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let mut conn =
            Connection::open_with_flags(&path, flags).map_err(|source| AssetsError::Open {
                path: path.clone(),
                source,
            })?;
        configure(&conn, options.busy_timeout)?;
        // WAL: a crash never loses a committed import. SQLite gives the
        // -wal / -shm files the database file's mode (0600).
        let mode: String =
            conn.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get(0))?;
        if !mode.eq_ignore_ascii_case("wal") {
            tracing::warn!(mode = %mode, "assets database did not switch to WAL");
        }
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        migrate(&mut conn, &path)?;
        tracing::debug!("assets database opened");
        Ok(Self::from_parts(conn, Some(path), options))
    }

    fn from_parts(conn: Connection, path: Option<PathBuf>, options: AssetOptions) -> Self {
        Self {
            inner: Arc::new(Inner {
                conn: Mutex::new(conn),
                path,
                options,
                events: tokio::sync::broadcast::channel(EVENT_CAPACITY).0,
                generation: crate::generation::Generation::new(),
                undo: Mutex::new(None),
                removed_version: std::sync::atomic::AtomicU64::new(remove::next_removed_version()),
            }),
        }
    }

    /// The database file, or `None` in memory.
    pub fn path(&self) -> Option<&Path> {
        self.inner.path.as_deref()
    }

    /// Subscribes to change notifications. A receiver that lags should
    /// re-read (the event carries no detail to lose).
    pub fn subscribe(&self) -> tokio::sync::broadcast::Receiver<AssetsEvent> {
        self.inner.events.subscribe()
    }

    /// A number that moves on every committed write to this store (through
    /// this handle or a clone of it). Equal values mean nothing was written
    /// in between; values of two different stores are never equal.
    pub fn generation(&self) -> u64 {
        self.inner.generation.get()
    }

    /// Folds a pre-F5 standalone `assets.sqlite` (`"hxas"`) at `legacy` into
    /// this (engagement-DB) store, once (F5 convergence).
    ///
    /// Every import, host (with addresses and names), service, observation,
    /// job (output/transcript blobs byte-exact), discovered URL and nmap/nxc
    /// result row is copied with its ids and relationships intact, in one
    /// transaction. Returns [`LegacyAbsorb::absorbed`] true only when the copy
    /// happened, so the caller may then retire the old file. It is a no-op
    /// (and `absorbed` is false) when the legacy file is missing, is not an
    /// assets database, or this store already holds hosts or imports (so
    /// re-running never duplicates rows). No-op errors never touch either file.
    pub async fn absorb_legacy(&self, legacy: impl Into<PathBuf>) -> AssetsResult<LegacyAbsorb> {
        let legacy = legacy.into();
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let _announce = Announce::new(&inner);
            if !legacy.is_file() {
                return Ok(LegacyAbsorb::default());
            }
            let legacy_str = legacy.to_string_lossy().into_owned();
            let mut conn = lock(&inner.conn);
            // "Any assets-subsystem row present" is the pristine-subsystem test
            // for a one-time absorb. `jobs` is included alongside `hosts`/
            // `imports` because a legacy assets DB can hold Tools-tab jobs with
            // no host, service or scan import; checking only hosts/imports would
            // let a crash-before-retire re-attempt the copy and hit a
            // `jobs`/results primary-key conflict (QA-1190).
            let have: i64 = conn.query_row(
                "SELECT (SELECT count(*) FROM hosts)
                      + (SELECT count(*) FROM imports)
                      + (SELECT count(*) FROM jobs)",
                [],
                |r| r.get(0),
            )?;
            if have > 0 {
                return Ok(LegacyAbsorb::default());
            }
            conn.execute("ATTACH DATABASE ? AS legacy", [legacy_str])?;
            let out = absorb_assets(&mut conn);
            let _ = conn.execute("DETACH DATABASE legacy", []);
            out
        })
        .await
    }

    /// Imports the nmap XML or grepable file at `path` (read, hashed,
    /// parsed and merged off the async threads, in one transaction).
    /// ffuf hits on origins that match no service are skipped (see
    /// [`Self::import_spec`] to ask about them).
    pub async fn import_file(&self, path: impl Into<PathBuf>) -> AssetsResult<ImportOutcome> {
        let path = path.into();
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let _announce = Announce::new(&inner);
            let bytes = read_import(&inner, &path)?;
            import_blocking(&inner, ImportSource::file(&path), &bytes)
        })
        .await
    }

    /// Imports what `path` names (`~` already expanded; L8): one file, the
    /// files a glob in the file name matches, or an `-oA` set (see
    /// [`super::batch::expand`]), one file after another, each in its own
    /// transaction. With [`OriginPolicy::Ask`], ffuf hits on origins that
    /// match no service are counted first and returned as
    /// [`SetOutcome::Ask`] with nothing imported; call again with
    /// [`OriginPolicy::Decided`]. A single file's error is returned as
    /// is; in a batch each file's is kept in its [`FileOutcome`], and
    /// nmap's normal output is skipped with a note.
    pub async fn import_spec(
        &self,
        path: impl Into<PathBuf>,
        policy: OriginPolicy,
    ) -> AssetsResult<SetOutcome> {
        let path = path.into();
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let _announce = Announce::new(&inner);
            import_spec_blocking(&inner, &path, policy, false)
        })
        .await
    }

    /// [`Self::import_spec`], but an ffuf report imported before is
    /// imported again under its own Imports row (L8 UX review: "Already
    /// imported" › Import again): its origins that still match no service
    /// are asked about again, its hits filed again and the row's counts
    /// replaced. Scans imported before stay duplicates.
    pub async fn import_spec_again(
        &self,
        path: impl Into<PathBuf>,
        policy: OriginPolicy,
    ) -> AssetsResult<SetOutcome> {
        let path = path.into();
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let _announce = Announce::new(&inner);
            import_spec_blocking(&inner, &path, policy, true)
        })
        .await
    }

    /// Imports `bytes` as if read from a file called `file_name`.
    pub async fn import_bytes(
        &self,
        file_name: impl Into<String>,
        bytes: Vec<u8>,
    ) -> AssetsResult<ImportOutcome> {
        let name = file_name.into();
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let _announce = Announce::new(&inner);
            import_blocking(&inner, ImportSource { name, args: None }, &bytes)
        })
        .await
    }

    /// [`Self::import_bytes`] with a decided [`OriginPolicy`] for an ffuf
    /// report (the example project's seed, U9: one tool-found path filed
    /// through the same import a real report takes).
    pub async fn import_bytes_with(
        &self,
        file_name: impl Into<String>,
        bytes: Vec<u8>,
        policy: OriginPolicy,
    ) -> AssetsResult<ImportOutcome> {
        let name = file_name.into();
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let _announce = Announce::new(&inner);
            import_with(
                &inner,
                ImportSource { name, args: None },
                &bytes,
                &policy,
                false,
            )?
            .done()
        })
        .await
    }

    /// Imports the nmap XML a finished job wrote (L1) as `job #N nmap`,
    /// recording `command` (the job's redacted command line) as the scan's
    /// arguments. The same bytes twice are a no-op, like a file.
    pub async fn import_job_output(
        &self,
        job: crate::jobs::JobId,
        command: String,
        bytes: Vec<u8>,
    ) -> AssetsResult<ImportOutcome> {
        let inner = Arc::clone(&self.inner);
        let source = ImportSource {
            name: format!("job #{} nmap", job.0),
            args: Some(command).filter(|c| !c.is_empty()),
        };
        run_blocking(move || {
            let _announce = Announce::new(&inner);
            import_blocking(&inner, source, &bytes)
        })
        .await
    }

    /// Every host, ordered by address (hosts without one last, by name).
    pub async fn hosts(&self) -> AssetsResult<Vec<Host>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || load_hosts(&lock(&inner.conn), None)).await
    }

    /// One host.
    pub async fn host(&self, id: HostId) -> AssetsResult<Option<Host>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || Ok(load_hosts(&lock(&inner.conn), Some(id))?.into_iter().next())).await
    }

    /// The services of `host` (every service when `None`), by host, proto
    /// and port.
    pub async fn services(&self, host: Option<HostId>) -> AssetsResult<Vec<Service>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || load_services(&lock(&inner.conn), host)).await
    }

    /// The import history, oldest first.
    pub async fn imports(&self) -> AssetsResult<Vec<ImportRecord>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = lock(&inner.conn);
            let mut stmt = conn.prepare(&format!("{IMPORT_SELECT} ORDER BY id"))?;
            let rows = stmt.query_map([], import_row)?;
            rows.map(|r| r?).collect::<AssetsResult<Vec<_>>>()
        })
        .await
    }

    /// What each import reported for `service`, oldest first.
    pub async fn observations(&self, service: ServiceId) -> AssetsResult<Vec<Observation>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = lock(&inner.conn);
            let mut stmt = conn.prepare(
                "SELECT import, service, state, name, product, version FROM observations
                 WHERE service = ? ORDER BY import, id",
            )?;
            let rows = stmt.query_map([service.0], |r| {
                Ok(Observation {
                    import_id: ImportId(r.get(0)?),
                    service_id: ServiceId(r.get(1)?),
                    state: r.get(2)?,
                    name: r.get(3)?,
                    product: r.get(4)?,
                    version: r.get(5)?,
                })
            })?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .await
    }
}

// ---- import -------------------------------------------------------------------

/// The bytes of the file to import at `path` (at most the store's
/// `max_file`).
fn read_import(inner: &Inner, path: &Path) -> AssetsResult<Vec<u8>> {
    read_bounded(path, inner.options.max_file).map_err(|e| match e {
        ReadError::NotFound => AssetsError::NotFound(path.to_path_buf()),
        ReadError::NotAFile => AssetsError::NotAFile(path.to_path_buf()),
        ReadError::TooLarge(size) => AssetsError::TooLarge {
            size,
            max: inner.options.max_file,
        },
        ReadError::Io(source) => AssetsError::Io {
            path: path.to_path_buf(),
            source,
        },
    })
}

impl ImportSource {
    /// A file, named by its file name.
    fn file(path: &Path) -> Self {
        Self {
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            args: None,
        }
    }
}

fn import_spec_blocking(
    inner: &Inner,
    path: &Path,
    policy: OriginPolicy,
    again: bool,
) -> AssetsResult<SetOutcome> {
    let set = super::batch::expand(path)?;
    let single = set.is_single();
    if policy == OriginPolicy::Ask {
        // Read-only first pass: unknown origins over the whole batch. A
        // file that cannot be read or parsed is told in the second pass.
        let mut asked: Vec<UnmatchedOrigin> = Vec::new();
        // Indexed by origin: a batch may hold 64 × 10 000 of them, and a
        // linear search per origin was quadratic (QA-352).
        let mut at: std::collections::HashMap<(String, u16), usize> =
            std::collections::HashMap::new();
        for file in &set.files {
            let Ok(bytes) = read_import(inner, file) else {
                continue;
            };
            for o in ffuf::unmatched(inner, &bytes, again)? {
                match at.get(&o.key()).and_then(|&i| asked.get_mut(i)) {
                    Some(a) => a.urls = a.urls.saturating_add(o.urls),
                    None => {
                        at.insert(o.key(), asked.len());
                        asked.push(o);
                    }
                }
            }
        }
        if !asked.is_empty() {
            asked.sort_by(|a, b| b.urls.cmp(&a.urls).then_with(|| a.label().cmp(&b.label())));
            let total = asked.len();
            asked.truncate(super::batch::MAX_ASK_ORIGINS);
            return Ok(SetOutcome::Ask(super::batch::Asked {
                origins: asked,
                total,
            }));
        }
    }
    let policy = match policy {
        OriginPolicy::Ask => OriginPolicy::skip_all(),
        p => p,
    };
    let mut out = BatchOutcome::default();
    for file in &set.files {
        let source = ImportSource::file(file);
        let name = source.name.clone();
        let result = read_import(inner, file)
            .and_then(|bytes| import_with(inner, source, &bytes, &policy, again))
            .and_then(Single::done);
        out.files.push(match result {
            Ok(ImportOutcome::Imported(r)) => FileOutcome::Imported(r),
            Ok(ImportOutcome::Duplicate(r)) => FileOutcome::Duplicate(r),
            Err(e) if single => return Err(e),
            Err(AssetsError::WrongFile(Sniffed::NmapNormal)) => {
                FileOutcome::Skipped(super::batch::SkippedFile {
                    name,
                    why: super::batch::NORMAL_OUTPUT_NOTE.to_owned(),
                })
            }
            Err(e) => FileOutcome::Failed {
                name,
                reason: e.to_string(),
            },
        });
    }
    out.files
        .extend(set.skipped.into_iter().map(FileOutcome::Skipped));
    Ok(SetOutcome::Done(out))
}

/// Which parser a file needs, from its first non-blank bytes (see
/// [`sniff`] for what else it may be).
pub fn detect_format(bytes: &[u8]) -> Option<ImportFormat> {
    match sniff(bytes) {
        Sniffed::Scan(f) => Some(f),
        _ => None,
    }
}

/// What one file's import came to: done, or (ffuf, [`OriginPolicy::Ask`])
/// the origins to ask about first, nothing imported.
#[derive(Debug)]
enum Single {
    Done(Box<ImportOutcome>),
    Ask,
}

impl Single {
    /// The outcome; an `Ask` (never returned for a decided policy) reads
    /// as nothing imported.
    fn done(self) -> AssetsResult<ImportOutcome> {
        match self {
            Self::Done(o) => Ok(*o),
            Self::Ask => Err(AssetsError::Worker(
                "the import needs a decision about unknown origins".to_owned(),
            )),
        }
    }
}

fn import_blocking(
    inner: &Inner,
    source: ImportSource,
    bytes: &[u8],
) -> AssetsResult<ImportOutcome> {
    import_with(inner, source, bytes, &OriginPolicy::skip_all(), false)?.done()
}

fn import_with(
    inner: &Inner,
    source: ImportSource,
    bytes: &[u8],
    policy: &OriginPolicy,
    again: bool,
) -> AssetsResult<Single> {
    let max = inner.options.max_file;
    if bytes.len() as u64 > max {
        return Err(AssetsError::TooLarge {
            size: bytes.len() as u64,
            max,
        });
    }
    let sha256: [u8; 32] = Sha256::digest(bytes).into();
    // Cheap check first, so a repeated large file is not parsed again.
    // (`again`: an ffuf report imported before is read once more.)
    if let Some(prev) = find_import(&lock(&inner.conn), &sha256)? {
        if !(again && prev.format == ImportFormat::FfufJson) {
            return Ok(Single::Done(Box::new(ImportOutcome::Duplicate(prev))));
        }
    }
    // UTF-16 (a PowerShell `>` redirect) is read as the text it is
    // (QA-191); the hash stays the file's.
    let decoded = match text_encoding(bytes) {
        Encoding::Utf16 { big_endian } => Some(
            decode_utf16(bytes, big_endian)
                .ok_or_else(|| AssetsError::Parse("broken UTF-16 text".to_owned()))?
                .into_bytes(),
        ),
        _ => None,
    };
    let text = decoded.as_deref().unwrap_or(bytes);
    let format = match sniff(text) {
        Sniffed::Scan(f) => f,
        Sniffed::Unknown => return Err(AssetsError::UnknownFormat),
        other => return Err(AssetsError::WrongFile(other)),
    };
    let limits = &inner.options.limits;
    let run = match format {
        ImportFormat::NmapXml => parse_nmap_xml_with(text, limits),
        ImportFormat::Gnmap => parse_gnmap_with(text, limits),
        ImportFormat::FfufJson => {
            return ffuf::import(inner, source, text, sha256, policy, again);
        }
        // Never sniffed as a scan; it has its own import (`store::api`).
        ImportFormat::OpenApi => {
            return Err(AssetsError::WrongFile(Sniffed::ApiDescription));
        }
    }
    .map_err(|e| AssetsError::Parse(parse_reason(&e)))?;

    let mut conn = lock(&inner.conn);
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    // Again inside the transaction: another import may have won the race.
    if let Some(prev) = find_import(&tx, &sha256)? {
        return Ok(Single::Done(Box::new(ImportOutcome::Duplicate(prev))));
    }
    let now = now_trunc();
    let mut name = source.name;
    crate::tools::nmap_cut(&mut name, 1024);
    // A job's command line is redacted already; a file's own `args` may
    // carry `--script-args pass=…` and is masked the same way (QA, L1).
    let args = source
        .args
        .or_else(|| run.args.as_deref().map(crate::jobs::redact_command_line))
        .map(|mut a| {
            crate::tools::nmap_cut(&mut a, inner.options.limits.max_field);
            a
        });
    tx.execute(
        "INSERT INTO imports (file_name, sha256, format, scanner_version, nmap_args,
             started_us, imported_us)
         VALUES (?, ?, ?, ?, ?, ?, ?)",
        params![
            name,
            sha256.as_slice(),
            format.as_str(),
            run.version,
            args,
            run.start.map(secs_to_micros),
            to_micros(now),
        ],
    )?;
    let import = tx.last_insert_rowid();
    let counts = merge(&tx, &run, format, import, to_micros(now))?;
    tx.execute(
        "UPDATE imports SET hosts_new = ?, hosts_updated = ?, hosts_skipped = ?,
             services_new = ?, services_updated = ?, services_seen = ?, hosts_down = ?,
             hosts_unaddressed = ?, hosts_zoned = ?, ports_skipped = ?
         WHERE id = ?",
        params![
            counts.hosts_new,
            counts.hosts_updated,
            counts.hosts_skipped,
            counts.services_new,
            counts.services_updated,
            counts.services_seen,
            counts.hosts_down,
            counts.hosts_unaddressed,
            counts.hosts_zoned,
            counts.ports_skipped,
            import,
        ],
    )?;
    let record = find_import(&tx, &sha256)?.ok_or_else(|| corrupt("import row vanished"))?;
    tx.commit()?;
    tracing::info!(
        import,
        format = format.as_str(),
        hosts_new = counts.hosts_new,
        hosts_updated = counts.hosts_updated,
        services_new = counts.services_new,
        services_updated = counts.services_updated,
        hosts_down = counts.hosts_down,
        hosts_unaddressed = counts.hosts_unaddressed,
        hosts_zoned = counts.hosts_zoned,
        ports_skipped = counts.ports_skipped,
        "nmap scan imported"
    );
    Ok(Single::Done(Box::new(ImportOutcome::Imported(record))))
}

/// Current fields of a known service.
struct Known {
    id: i64,
    state: String,
    name: Option<String>,
    product: Option<String>,
    version: Option<String>,
    extrainfo: Option<String>,
    ostype: Option<String>,
    tunnel: Option<String>,
    cpe: String,
    scripts: String,
    last_import: Option<i64>,
}

/// Merges `run` into the database inside `tx` (see the module docs).
fn merge(
    tx: &Transaction<'_>,
    run: &NmapRun,
    format: ImportFormat,
    import: i64,
    now_us: i64,
) -> AssetsResult<ImportCounts> {
    let mut counts = ImportCounts {
        ports_skipped: u32::try_from(run.ports_skipped).unwrap_or(u32::MAX),
        ..ImportCounts::default()
    };
    for host in &run.hosts {
        if !host.is_up() {
            counts.hosts_down += 1;
        }
        let ip = host.ip().map(|ip| ip.to_canonical());
        let names: Vec<Hostname> = host
            .hostnames
            .iter()
            .map(|h| {
                let source = HostnameSource::from_nmap(h.kind.as_deref());
                match validate::hostname(&h.name) {
                    Ok(name) => Hostname {
                        name,
                        source,
                        validated: true,
                    },
                    Err(_) => Hostname {
                        name: h.name.clone(),
                        source,
                        validated: false,
                    },
                }
            })
            .collect();
        let key = match (ip, names.iter().find(|n| n.validated)) {
            (Some(ip), _) => format!("ip:{ip}"),
            (None, Some(n)) => format!("name:{}", n.name),
            (None, None) => {
                counts.hosts_skipped += 1;
                if host.is_up() {
                    // Only a scoped (link-local) IPv6 address, or none usable.
                    let zoned = host.addresses.iter().any(|a| {
                        a.addrtype != "mac"
                            && a.addr
                                .split_once('%')
                                .is_some_and(|(ip, _)| ip.parse::<std::net::Ipv6Addr>().is_ok())
                    });
                    if zoned {
                        counts.hosts_zoned += 1;
                    } else {
                        counts.hosts_unaddressed += 1;
                    }
                }
                continue;
            }
        };
        let seen = host
            .end
            .or(host.start)
            .or(run.start)
            .map_or(now_us, secs_to_micros);
        let existing = find_host(tx, &key, ip)?;
        // Whether this import is the latest word on the host (module docs).
        let newer = existing.is_none_or(|(_, last_scan)| seen >= last_scan);
        let state = host.state.clone().unwrap_or_else(|| "up".to_owned());
        if !host.is_up() {
            // A down host is news only about a host we know, and only if
            // this scan is not older than what we know.
            match existing {
                Some((id, _)) if newer => {
                    tx.prepare_cached(
                        "UPDATE hosts SET state = ?, last_import = ?, last_scan_us = ? WHERE id = ?",
                    )?
                    .execute(params![state, import, seen, id])?;
                    counts.hosts_updated += 1;
                }
                _ => counts.hosts_skipped += 1,
            }
            continue;
        }
        let host_id =
            match existing {
                Some((id, _)) if newer => {
                    tx.prepare_cached(
                        "UPDATE hosts SET state = ?, mac = coalesce(?, mac),
                         first_seen_us = min(first_seen_us, ?),
                         last_seen_us = max(last_seen_us, ?), last_import = ?,
                         last_scan_us = ?
                     WHERE id = ?",
                    )?
                    .execute(params![
                        state,
                        host.mac(),
                        seen,
                        seen,
                        import,
                        seen,
                        id
                    ])?;
                    counts.hosts_updated += 1;
                    id
                }
                Some((id, _)) => {
                    // An older scan: fill gaps and widen the seen range only.
                    tx.prepare_cached(
                        "UPDATE hosts SET mac = coalesce(mac, ?),
                         first_seen_us = min(first_seen_us, ?),
                         last_seen_us = max(last_seen_us, ?)
                     WHERE id = ?",
                    )?
                    .execute(params![host.mac(), seen, seen, id])?;
                    counts.hosts_updated += 1;
                    id
                }
                None => {
                    tx.prepare_cached(
                    "INSERT INTO hosts (key, state, mac, first_seen_us, last_seen_us, last_import,
                         last_scan_us)
                     VALUES (?, ?, ?, ?, ?, ?, ?)",
                )?
                .execute(params![key, state, host.mac(), seen, seen, import, seen])?;
                    counts.hosts_new += 1;
                    tx.last_insert_rowid()
                }
            };
        // Grepable output has only the OS name: like an older scan, it
        // fills a gap and never replaces an XML match (accuracy, CPEs).
        let fill_only = !newer || format == ImportFormat::Gnmap;
        if let Some(os) = &host.os {
            let sql = if fill_only {
                "UPDATE hosts SET os = ?, os_accuracy = ?, os_cpe = ? WHERE id = ? AND os IS NULL"
            } else {
                "UPDATE hosts SET os = ?, os_accuracy = ?, os_cpe = ? WHERE id = ?"
            };
            tx.prepare_cached(sql)?.execute(params![
                os.name,
                os.accuracy,
                to_json(&os.cpe)?,
                host_id
            ])?;
        }
        if !host.scripts.is_empty() {
            // Merged by id, like service scripts (L1).
            let known: String = tx
                .prepare_cached("SELECT scripts FROM hosts WHERE id = ?")?
                .query_row([host_id], |r| r.get(0))?;
            let merged = merge_scripts(&known, &host.scripts, newer)?;
            tx.prepare_cached("UPDATE hosts SET scripts = ? WHERE id = ?")?
                .execute(params![merged, host_id])?;
        }
        for a in host.addresses.iter().filter(|a| a.addrtype != "mac") {
            if let Ok(addr) = validate::ip(&a.addr) {
                // An address another host owns already stays with it.
                tx.prepare_cached(
                    "INSERT OR IGNORE INTO host_addresses (host, addr) VALUES (?, ?)",
                )?
                .execute(params![host_id, addr.to_string()])?;
            }
        }
        for n in &names {
            if n.source == HostnameSource::Scan {
                // Untyped (grepable): only a name the host does not have.
                tx.prepare_cached(
                    "INSERT OR IGNORE INTO host_names (host, name, source, validated)
                     SELECT ?1, ?2, ?3, ?4
                     WHERE NOT EXISTS (SELECT 1 FROM host_names WHERE host = ?1 AND name = ?2)",
                )?
                .execute(params![
                    host_id,
                    n.name,
                    n.source.as_str(),
                    n.validated
                ])?;
            } else {
                tx.prepare_cached(
                    "DELETE FROM host_names WHERE host = ? AND name = ? AND source = 'scan'",
                )?
                .execute(params![host_id, n.name])?;
                tx.prepare_cached(
                    "INSERT OR IGNORE INTO host_names (host, name, source, validated)
                     VALUES (?, ?, ?, ?)",
                )?
                .execute(params![
                    host_id,
                    n.name,
                    n.source.as_str(),
                    n.validated
                ])?;
            }
        }
        let how = Merge {
            format,
            import,
            seen,
            newer,
        };
        for port in &host.ports {
            let Some(proto) = Proto::parse(&port.protocol) else {
                counts.ports_skipped += 1;
                continue;
            };
            if validate::port(u32::from(port.port)).is_err() {
                counts.ports_skipped += 1;
                continue;
            }
            merge_service(tx, host_id, proto, port, &how, &mut counts)?;
        }
    }
    Ok(counts)
}

/// The host `key` names, or the one already owning `ip`, with its last
/// scan time.
fn find_host(
    tx: &Transaction<'_>,
    key: &str,
    ip: Option<IpAddr>,
) -> AssetsResult<Option<(i64, i64)>> {
    let row = |r: &rusqlite::Row<'_>| Ok((r.get(0)?, r.get(1)?));
    let by_key = tx
        .prepare_cached("SELECT id, coalesce(last_scan_us, last_seen_us) FROM hosts WHERE key = ?")?
        .query_row([key], row)
        .optional()?;
    if by_key.is_some() {
        return Ok(by_key);
    }
    let Some(ip) = ip else {
        return Ok(None);
    };
    Ok(tx
        .prepare_cached(
            "SELECT h.id, coalesce(h.last_scan_us, h.last_seen_us)
             FROM host_addresses a JOIN hosts h ON h.id = a.host WHERE a.addr = ?",
        )?
        .query_row([ip.to_string()], row)
        .optional()?)
}

/// How one host of an import merges.
struct Merge {
    format: ImportFormat,
    import: i64,
    /// Scan time of the host in this import (µs).
    seen: i64,
    /// Whether this import is the latest word on the host.
    newer: bool,
}

fn merge_service(
    tx: &Transaction<'_>,
    host_id: i64,
    proto: Proto,
    port: &crate::tools::NmapPort,
    how: &Merge,
    counts: &mut ImportCounts,
) -> AssetsResult<()> {
    let Merge {
        format,
        import,
        seen,
        newer,
    } = *how;
    let tunnel = port
        .tunnel
        .as_deref()
        .and_then(Tunnel::parse)
        .map(|t| t.as_str().to_owned());
    let cpe = (!port.cpe.is_empty())
        .then(|| to_json(&port.cpe))
        .transpose()?;
    let scripts = (!port.scripts.is_empty())
        .then(|| to_json(&scripts_of(&port.scripts)))
        .transpose()?;
    let known = tx
        .prepare_cached(
            "SELECT id, state, name, product, version, extrainfo, ostype, tunnel, cpe, scripts,
                 last_import
             FROM services WHERE host = ? AND proto = ? AND port = ?",
        )?
        .query_row(params![host_id, proto.as_str(), port.port], |r| {
            Ok(Known {
                id: r.get(0)?,
                state: r.get(1)?,
                name: r.get(2)?,
                product: r.get(3)?,
                version: r.get(4)?,
                extrainfo: r.get(5)?,
                ostype: r.get(6)?,
                tunnel: r.get(7)?,
                cpe: r.get(8)?,
                scripts: r.get(9)?,
                last_import: r.get(10)?,
            })
        })
        .optional()?;
    let service_id = match known {
        Some(k) => {
            // A later scan wins where it says something; a field it does
            // not report (no -sV, no scripts) keeps what is known. An older
            // scan only fills gaps; so does grepable output, which has only
            // one version text.
            let wins = newer && format == ImportFormat::NmapXml;
            let fill = |new: &Option<String>, old: &Option<String>| {
                if wins {
                    new.clone().or_else(|| old.clone())
                } else {
                    old.clone().or_else(|| new.clone())
                }
            };
            let state = if port.state.is_empty() || !newer {
                k.state.clone()
            } else {
                port.state.clone()
            };
            // A name nmap only looked up by port number (`method="table"`,
            // an NSE run without -sV) never replaces a known one (L1).
            let guessed = port.method.as_deref() == Some("table");
            let name = if newer && !(guessed && k.name.is_some()) {
                port.service.clone().or_else(|| k.name.clone())
            } else {
                k.name.clone().or_else(|| port.service.clone())
            };
            let product = fill(&port.product, &k.product);
            let version = fill(&port.version, &k.version);
            let extrainfo = fill(&port.extrainfo, &k.extrainfo);
            let ostype = fill(&port.ostype, &k.ostype);
            let tunnel = if newer {
                tunnel.or_else(|| k.tunnel.clone())
            } else {
                k.tunnel.clone().or(tunnel)
            };
            let cpe = match cpe {
                Some(c) if newer || k.cpe == "[]" => c,
                _ => k.cpe.clone(),
            };
            // Scripts merge by id (L1): an NSE run adds its results to
            // what -sC found; a newer run replaces only the same scripts.
            let scripts = match scripts {
                Some(_) => merge_scripts(&k.scripts, &port.scripts, newer)?,
                None => k.scripts.clone(),
            };
            let last_import = if newer { Some(import) } else { k.last_import };
            let changed = state != k.state
                || name != k.name
                || product != k.product
                || version != k.version
                || extrainfo != k.extrainfo
                || ostype != k.ostype
                || tunnel != k.tunnel
                || cpe != k.cpe
                || scripts != k.scripts;
            tx.prepare_cached(
                "UPDATE services SET state = ?, name = ?, product = ?, version = ?,
                     extrainfo = ?, ostype = ?, tunnel = ?, cpe = ?, scripts = ?,
                     first_seen_us = min(first_seen_us, ?),
                     last_seen_us = max(last_seen_us, ?), last_import = ?
                 WHERE id = ?",
            )?
            .execute(params![
                state,
                name,
                product,
                version,
                extrainfo,
                ostype,
                tunnel,
                cpe,
                scripts,
                seen,
                seen,
                last_import,
                k.id
            ])?;
            if changed {
                counts.services_updated += 1;
            }
            k.id
        }
        None => {
            tx.prepare_cached(
                "INSERT INTO services (host, proto, port, state, name, product, version,
                     extrainfo, ostype, tunnel, cpe, scripts, first_seen_us, last_seen_us,
                     last_import)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )?
            .execute(params![
                host_id,
                proto.as_str(),
                port.port,
                port.state,
                port.service,
                port.product,
                port.version,
                port.extrainfo,
                port.ostype,
                tunnel,
                cpe.unwrap_or_else(|| "[]".to_owned()),
                scripts.unwrap_or_else(|| "[]".to_owned()),
                seen,
                seen,
                import,
            ])?;
            counts.services_new += 1;
            tx.last_insert_rowid()
        }
    };
    counts.services_seen += 1;
    tx.prepare_cached(
        "INSERT INTO observations (import, service, state, name, product, version)
         VALUES (?, ?, ?, ?, ?, ?)",
    )?
    .execute(params![
        import,
        service_id,
        port.state,
        port.service,
        port.product,
        port.version
    ])?;
    Ok(())
}

/// `known` (stored JSON) with `new` merged in by script id: a newer scan
/// replaces a script it reports again (in place) and appends the rest; an
/// older one only adds scripts not known yet, up to
/// [`MAX_MERGED_SCRIPTS`]. Stored JSON.
fn merge_scripts(
    known: &str,
    new: &[crate::tools::NmapScript],
    newer: bool,
) -> AssetsResult<String> {
    let mut out: Vec<ScriptOutput> = from_json(known)?;
    for s in scripts_of(new) {
        match out.iter().position(|o| o.id == s.id) {
            Some(i) if newer => {
                if let Some(o) = out.get_mut(i) {
                    *o = s;
                }
            }
            Some(_) => {}
            None if out.len() < MAX_MERGED_SCRIPTS => out.push(s),
            None => {}
        }
    }
    to_json(&out)
}

/// Most scripts kept on one host or service across merged imports (the
/// parser's per-element cap; QA, L1: distinct ids from many imports must
/// not grow the row without bound).
pub(super) const MAX_MERGED_SCRIPTS: usize = 256;

fn scripts_of(scripts: &[crate::tools::NmapScript]) -> Vec<ScriptOutput> {
    scripts
        .iter()
        .map(|s| ScriptOutput {
            id: s.id.clone(),
            output: s.output.clone(),
            truncated: s.truncated,
        })
        .collect()
}

// ---- reading ------------------------------------------------------------------

const IMPORT_SELECT: &str = "SELECT id, file_name, sha256, format, scanner_version, nmap_args,
        started_us, imported_us, hosts_new, hosts_updated, hosts_skipped, services_new,
        services_updated, services_seen, hosts_down, hosts_unaddressed, hosts_zoned,
        ports_skipped, urls_kept, urls_services, urls_invalid, urls_skipped, urls_capped,
        origins_skipped
    FROM imports";

fn import_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<AssetsResult<ImportRecord>> {
    let sha: Vec<u8> = r.get(2)?;
    let format: String = r.get(3)?;
    let started: Option<i64> = r.get(6)?;
    let count =
        |i: usize| -> rusqlite::Result<u32> { Ok(u32::try_from(r.get::<_, i64>(i)?).unwrap_or(0)) };
    let counts = ImportCounts {
        hosts_new: count(8)?,
        hosts_updated: count(9)?,
        hosts_skipped: count(10)?,
        services_new: count(11)?,
        services_updated: count(12)?,
        services_seen: count(13)?,
        hosts_down: count(14)?,
        hosts_unaddressed: count(15)?,
        hosts_zoned: count(16)?,
        ports_skipped: count(17)?,
        urls_kept: count(18)?,
        urls_services: count(19)?,
        urls_invalid: count(20)?,
        urls_skipped: count(21)?,
        urls_capped: count(22)?,
    };
    // Only shown: an unreadable list is left out.
    let skipped_origins = serde_json::from_str(&r.get::<_, String>(23)?).unwrap_or_default();
    let (Ok(sha256), Some(format)) = (<[u8; 32]>::try_from(sha), ImportFormat::parse(&format))
    else {
        return Ok(Err(corrupt("bad import row")));
    };
    Ok(Ok(ImportRecord {
        id: ImportId(r.get(0)?),
        file_name: r.get(1)?,
        sha256,
        format,
        scanner_version: r.get(4)?,
        nmap_args: r.get(5)?,
        started: started.map(from_micros),
        imported_at: from_micros(r.get(7)?),
        counts,
        skipped_origins,
    }))
}

fn find_import(conn: &Connection, sha256: &[u8; 32]) -> AssetsResult<Option<ImportRecord>> {
    conn.query_row(
        &format!("{IMPORT_SELECT} WHERE sha256 = ?"),
        [sha256.as_slice()],
        import_row,
    )
    .optional()?
    .transpose()
}

fn load_hosts(conn: &Connection, only: Option<HostId>) -> AssetsResult<Vec<Host>> {
    let filter = if only.is_some() {
        "WHERE id = ?1"
    } else {
        "WHERE ?1 IS NULL"
    };
    let id = only.map(|h| h.0);
    let mut hosts: Vec<Host> = {
        let mut stmt = conn.prepare(&format!(
            "SELECT id, state, mac, os, os_accuracy, os_cpe, scripts, notes, first_seen_us,
                 last_seen_us, last_import
             FROM hosts {filter}"
        ))?;
        let rows = stmt.query_map([id], |r| {
            let os_cpe: String = r.get(5)?;
            let scripts: String = r.get(6)?;
            let accuracy: Option<i64> = r.get(4)?;
            Ok((
                Host {
                    id: HostId(r.get(0)?),
                    addresses: Vec::new(),
                    mac: r.get(2)?,
                    hostnames: Vec::new(),
                    os: r.get(3)?,
                    os_accuracy: accuracy.and_then(|a| u8::try_from(a).ok()),
                    os_cpe: Vec::new(),
                    state: r.get(1)?,
                    scripts: Vec::new(),
                    first_seen: from_micros(r.get(8)?),
                    last_seen: from_micros(r.get(9)?),
                    last_import: r.get::<_, Option<i64>>(10)?.map(ImportId),
                    notes: r.get(7)?,
                },
                os_cpe,
                scripts,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (mut host, os_cpe, scripts) = row?;
            host.os_cpe = from_json(&os_cpe)?;
            host.scripts = from_json(&scripts)?;
            out.push(host);
        }
        out
    };
    let at: HashMap<i64, usize> = hosts.iter().enumerate().map(|(i, h)| (h.id.0, i)).collect();
    {
        let mut stmt =
            conn.prepare("SELECT host, addr FROM host_addresses WHERE ?1 IS NULL OR host = ?1")?;
        let rows = stmt.query_map([id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
        for row in rows {
            let (host, addr) = row?;
            let addr: IpAddr = addr.parse().map_err(|_| corrupt("bad stored address"))?;
            if let Some(h) = at.get(&host).and_then(|&i| hosts.get_mut(i)) {
                h.addresses.push(addr);
            }
        }
    }
    {
        let mut stmt = conn.prepare(
            "SELECT host, name, source, validated FROM host_names
             WHERE ?1 IS NULL OR host = ?1 ORDER BY host, source, name",
        )?;
        let rows = stmt.query_map([id], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, bool>(3)?,
            ))
        })?;
        for row in rows {
            let (host, name, source, validated) = row?;
            let source =
                HostnameSource::parse(&source).ok_or_else(|| corrupt("bad name source"))?;
            if let Some(h) = at.get(&host).and_then(|&i| hosts.get_mut(i)) {
                h.hostnames.push(Hostname {
                    name,
                    source,
                    validated,
                });
            }
        }
    }
    for h in &mut hosts {
        h.addresses.sort();
        // User-given names first, then PTR, scan, certificate.
        h.hostnames.sort_by_key(|n| {
            let rank = match n.source {
                HostnameSource::User => 0,
                HostnameSource::Ptr => 1,
                HostnameSource::Scan => 2,
                HostnameSource::Cert => 3,
                HostnameSource::Import | HostnameSource::Job => 2,
            };
            (rank, n.name.clone())
        });
    }
    hosts.sort_by(|a, b| match (a.addresses.first(), b.addresses.first()) {
        (Some(x), Some(y)) => x.cmp(y),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => a.label().cmp(&b.label()),
    });
    Ok(hosts)
}

fn load_services(conn: &Connection, host: Option<HostId>) -> AssetsResult<Vec<Service>> {
    let mut stmt = conn.prepare(
        "SELECT s.id, s.host, s.proto, s.port, s.state, s.name, s.product, s.version,
             s.extrainfo, s.ostype, s.tunnel, s.cpe, s.scripts, s.first_seen_us,
             s.last_seen_us, s.last_import, s.last_import IS h.last_import, s.source
         FROM services s JOIN hosts h ON h.id = s.host
         WHERE ?1 IS NULL OR s.host = ?1
         ORDER BY s.host, s.proto, s.port",
    )?;
    let rows = stmt.query_map([host.map(|h| h.0)], |r| {
        let proto: String = r.get(2)?;
        let port: i64 = r.get(3)?;
        let tunnel: Option<String> = r.get(10)?;
        let cpe: String = r.get(11)?;
        let scripts: String = r.get(12)?;
        Ok((
            Service {
                id: ServiceId(r.get(0)?),
                host_id: HostId(r.get(1)?),
                proto: Proto::Tcp,
                port: 0,
                state: r.get(4)?,
                name: r.get(5)?,
                product: r.get(6)?,
                version: r.get(7)?,
                extrainfo: r.get(8)?,
                ostype: r.get(9)?,
                tunnel: tunnel.as_deref().and_then(Tunnel::parse),
                cpe: Vec::new(),
                scripts: Vec::new(),
                first_seen: from_micros(r.get(13)?),
                last_seen: from_micros(r.get(14)?),
                last_import: r.get::<_, Option<i64>>(15)?.map(ImportId),
                seen_in_last_import: r.get(16)?,
                source: r.get(17)?,
            },
            proto,
            port,
            cpe,
            scripts,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (mut s, proto, port, cpe, scripts) = row?;
        s.proto = Proto::parse(&proto).ok_or_else(|| corrupt("bad service proto"))?;
        s.port = u16::try_from(port).map_err(|_| corrupt("bad service port"))?;
        s.cpe = from_json(&cpe)?;
        s.scripts = from_json(&scripts)?;
        out.push(s);
    }
    Ok(out)
}

// ---- plumbing -----------------------------------------------------------------

fn to_json<T: serde::Serialize + ?Sized>(v: &T) -> AssetsResult<String> {
    serde_json::to_string(v).map_err(|e| corrupt_owned(format!("cannot encode: {e}")))
}

fn from_json<T: serde::de::DeserializeOwned>(s: &str) -> AssetsResult<T> {
    serde_json::from_str(s).map_err(|e| corrupt_owned(format!("cannot decode: {e}")))
}

fn configure(conn: &Connection, busy_timeout: Duration) -> AssetsResult<()> {
    conn.busy_timeout(busy_timeout)?;
    // Every statement of a merge stays prepared across hosts and ports.
    conn.set_prepared_statement_cache_capacity(32);
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    Ok(())
}

/// Checks ownership and brings the schema up to date in one transaction.
///
/// F5 (dual-mode). When the file is the one engagement DB (already stamped
/// `"hxhi"` — history opens and stamps it first), the assets tables are added
/// alongside the traffic tables and this subsystem's schema version is kept in
/// a shared `subsystem_schema(name, version)` table (history keeps `PRAGMA
/// user_version`). Otherwise the file is a standalone assets DB — a fresh file
/// or a tolerated pre-F5 `"hxas"` file opened directly — and the classic
/// `PRAGMA user_version` scheme (stamped `"hxas"`) is used, so a standalone
/// file still opens and migrates exactly as before convergence.
fn migrate(conn: &mut Connection, path: &Path) -> AssetsResult<()> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let app: i32 = tx.pragma_query_value(None, "application_id", |r| r.get(0))?;
    let known = MIGRATIONS.len() as i64;
    let foreign = || AssetsError::Foreign {
        path: path.to_path_buf(),
    };
    if app != 0 && app != APPLICATION_ID && app != LEGACY_APPLICATION_ID {
        return Err(foreign());
    }
    if app == APPLICATION_ID {
        // Shared engagement DB: per-subsystem version; leave `"hxhi"` stamped.
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS subsystem_schema (
                name    TEXT    PRIMARY KEY,
                version INTEGER NOT NULL
            );",
        )?;
        let version: i64 = tx
            .query_row(
                "SELECT version FROM subsystem_schema WHERE name = ?",
                [SUBSYSTEM],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(0);
        if version > known {
            return Err(foreign());
        }
        let start = usize::try_from(version).unwrap_or(0);
        for (step, sql) in MIGRATIONS.iter().enumerate().skip(start) {
            tx.execute_batch(sql)?;
            tx.execute(
                "INSERT INTO subsystem_schema (name, version) VALUES (?, ?)
                 ON CONFLICT(name) DO UPDATE SET version = excluded.version",
                params![SUBSYSTEM, step as i64 + 1],
            )?;
            tracing::info!(to = step + 1, "assets schema migrated");
        }
    } else {
        // Standalone assets DB (fresh or pre-F5 `"hxas"`): classic scheme.
        let version: i64 = tx.pragma_query_value(None, "user_version", |r| r.get(0))?;
        // An unstamped file is adopted only when empty.
        if app == 0 {
            let tables: i64 = tx.query_row(
                "SELECT count(*) FROM sqlite_schema WHERE type = 'table'",
                [],
                |r| r.get(0),
            )?;
            if tables > 0 || version != 0 {
                return Err(foreign());
            }
        }
        if version > known {
            return Err(foreign());
        }
        let start = usize::try_from(version).unwrap_or(0);
        for (step, sql) in MIGRATIONS.iter().enumerate().skip(start) {
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", step as i64 + 1)?;
            tracing::info!(to = step + 1, "assets schema migrated");
        }
        tx.pragma_update(None, "application_id", LEGACY_APPLICATION_ID)?;
    }
    tx.commit()?;
    Ok(())
}

/// Outcome of [`AssetStore::absorb_legacy`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LegacyAbsorb {
    /// True when a legacy file was copied in (the caller should retire it).
    pub absorbed: bool,
    /// Hosts copied.
    pub hosts: u64,
    /// Services copied.
    pub services: u64,
    /// Jobs copied.
    pub jobs: u64,
}

/// Copies every assets table from the attached `legacy` schema into `main`
/// (F5). Ids and relationships are preserved (verbatim column copy); job
/// output/transcript blobs are byte-exact. The legacy file must be a `"hxas"`
/// assets DB.
fn absorb_assets(conn: &mut Connection) -> AssetsResult<LegacyAbsorb> {
    let app: i32 = conn.query_row("PRAGMA legacy.application_id", [], |r| r.get(0))?;
    if app != LEGACY_APPLICATION_ID && app != APPLICATION_ID {
        return Ok(LegacyAbsorb::default());
    }
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    // Parents before children (foreign_keys = ON). Every name is qualified
    // because both schemas carry the same assets tables.
    tx.execute_batch(
        "INSERT INTO main.imports         SELECT * FROM legacy.imports;
         INSERT INTO main.hosts           SELECT * FROM legacy.hosts;
         INSERT INTO main.host_addresses  SELECT * FROM legacy.host_addresses;
         INSERT INTO main.host_names      SELECT * FROM legacy.host_names;
         INSERT INTO main.services        SELECT * FROM legacy.services;
         INSERT INTO main.observations    SELECT * FROM legacy.observations;
         INSERT INTO main.jobs            SELECT * FROM legacy.jobs;
         INSERT INTO main.discovered_urls SELECT * FROM legacy.discovered_urls;
         INSERT INTO main.tls_results     SELECT * FROM legacy.tls_results;
         INSERT INTO main.smb_results     SELECT * FROM legacy.smb_results;",
    )?;
    let hosts: i64 = tx.query_row("SELECT count(*) FROM main.hosts", [], |r| r.get(0))?;
    let services: i64 = tx.query_row("SELECT count(*) FROM main.services", [], |r| r.get(0))?;
    let jobs: i64 = tx.query_row("SELECT count(*) FROM main.jobs", [], |r| r.get(0))?;
    tx.commit()?;
    Ok(LegacyAbsorb {
        absorbed: true,
        hosts: hosts.max(0) as u64,
        services: services.max(0) as u64,
        jobs: jobs.max(0) as u64,
    })
}

/// Creates `path` empty with mode 0600 if missing and tightens an existing
/// file to 0600. A symlink or other non-file is refused.
fn ensure_private_file(path: &Path) -> io::Result<()> {
    // Its `-wal` and `-shm` too: SQLite writes through a link there.
    if crate::project::fsutil::irregular_database_file(path).is_some() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let file = opts.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = file.metadata()?.permissions().mode() & 0o777;
        if mode != 0o600 {
            file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
    }
    drop(file);
    Ok(())
}

fn corrupt(what: &str) -> AssetsError {
    AssetsError::Corrupt(what.to_owned())
}

fn corrupt_owned(what: String) -> AssetsError {
    AssetsError::Corrupt(what)
}

/// Now, cut to whole microseconds (what the database keeps).
fn now_trunc() -> SystemTime {
    from_micros(to_micros(SystemTime::now()))
}

/// Microseconds since the Unix epoch (negative before it, saturating).
fn to_micros(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_micros()).unwrap_or(i64::MAX),
        Err(e) => i64::try_from(e.duration().as_micros()).map_or(i64::MIN, |m| -m),
    }
}

/// Unix seconds (from a scan file) to microseconds, saturating.
fn secs_to_micros(s: i64) -> i64 {
    s.saturating_mul(1_000_000)
}

/// Inverse of [`to_micros`].
fn from_micros(us: i64) -> SystemTime {
    let d = Duration::from_micros(us.unsigned_abs());
    if us >= 0 {
        UNIX_EPOCH.checked_add(d).unwrap_or(UNIX_EPOCH)
    } else {
        UNIX_EPOCH.checked_sub(d).unwrap_or(UNIX_EPOCH)
    }
}

/// Runs `f` on the blocking pool.
async fn run_blocking<T, F>(f: F) -> AssetsResult<T>
where
    T: Send + 'static,
    F: FnOnce() -> AssetsResult<T> + Send + 'static,
{
    let handle =
        tokio::runtime::Handle::try_current().map_err(|e| AssetsError::Worker(e.to_string()))?;
    handle
        .spawn_blocking(f)
        .await
        .map_err(|e| AssetsError::Worker(e.to_string()))?
}

/// Locks a mutex; poisoning only means a closure panicked mid-operation
/// (its transaction rolled back on drop), so the data is consistent.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}
