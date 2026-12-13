//! Loads the message bytes of a history database, strictly read-only.
//!
//! The file is opened through rusqlite with a `file:` URI,
//! `mode=ro&immutable=1` and `SQLITE_OPEN_READ_ONLY`: SQLite takes no
//! lock, creates no `-wal`/`-shm`/journal sibling and writes nothing. The
//! store's own `open`/`migrate` are never called, so a database is never
//! upgraded by being measured.
//!
//! **Confidentiality.** A database may hold real client traffic. Nothing
//! read here is printed, logged or written anywhere: errors and warnings
//! name counts, sizes and schema numbers only.

use std::collections::HashMap;
use std::path::Path;

use hexe_core::pieces::{decode_recipe, unpack_exact, Codec};
use rusqlite::{Connection, OpenFlags, OptionalExtension};

use super::Res;

/// `PRAGMA application_id` of hexe history files (`"hxhi"`).
const APPLICATION_ID: i64 = 0x6878_6869;
/// Schema versions this tool reads: 7 and 8 keep whole messages in
/// `blobs`, 9 keeps them as recipes over pieces (put back together here).
const SCHEMAS: [i64; 3] = [7, 8, 9];
/// The first schema version of the piece store.
const PIECES: i64 = 9;
/// Most pieces one stored recipe may name.
const MAX_RECIPE_PIECES: usize = 1 << 22;

/// One history row's messages, as indexes into [`Corpus::blobs`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    /// The entry id.
    pub id: i64,
    /// The request.
    pub req: u32,
    /// The response, if the row has one.
    pub resp: Option<u32>,
}

/// The message bytes of one input, held in memory.
#[derive(Debug, Default)]
pub struct Corpus {
    /// What to call the input in the output (never a path of a database
    /// given by the user).
    pub label: String,
    /// The bytes may be real traffic: needles and anything derived from
    /// the bytes must not be shown.
    pub confidential: bool,
    /// The database file the corpus was loaded from, if it was.
    pub path: Option<std::path::PathBuf>,
    /// The distinct whole messages, in first-use order (today's `blobs`).
    pub blobs: Vec<Vec<u8>>,
    /// The rows, in id order.
    pub rows: Vec<Row>,
    /// Rows left out because the byte budget was reached.
    pub rows_skipped: u64,
    /// Rows left out because a blob they name is missing.
    pub rows_dangling: u64,
    /// The file's schema version.
    pub schema: i64,
    /// Things the reader should know (counts and sizes only).
    pub warnings: Vec<String>,
}

impl Corpus {
    /// The bytes of blob `index` (empty for an unknown index).
    pub fn blob(&self, index: u32) -> &[u8] {
        self.blobs.get(index as usize).map_or(&[], Vec::as_slice)
    }

    /// Total bytes of the distinct messages.
    pub fn blob_bytes(&self) -> u64 {
        self.blobs.iter().map(|b| b.len() as u64).sum()
    }
}

/// The `file:` URI that opens `path` read-only and immutable.
fn read_only_uri(path: &Path) -> Res<String> {
    let abs = std::path::absolute(path).map_err(|e| format!("cannot resolve the path: {e}"))?;
    #[cfg(unix)]
    let bytes = {
        use std::os::unix::ffi::OsStrExt as _;
        abs.as_os_str().as_bytes().to_vec()
    };
    #[cfg(not(unix))]
    let bytes = abs.to_string_lossy().replace('\\', "/").into_bytes();
    let mut uri = String::from("file:");
    for b in bytes {
        // Everything but the unreserved path characters is escaped, so a
        // `?`, `#` or `%` in a file name cannot change the URI's meaning.
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'_' | b'-' | b'~') {
            uri.push(char::from(b));
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    uri.push_str("?mode=ro&immutable=1");
    Ok(uri)
}

/// Opens `path` so that nothing can be written to it.
pub fn open_read_only(path: &Path) -> Res<Connection> {
    if !path.is_file() {
        return Err("the database file does not exist".to_owned());
    }
    let conn = Connection::open_with_flags(
        read_only_uri(path)?,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|e| format!("cannot open the database read-only: {}", class(&e)))?;
    // Belt and braces: the connection itself refuses writes too.
    conn.pragma_update(None, "query_only", "ON")
        .map_err(|e| format!("cannot set query_only: {}", class(&e)))?;
    Ok(conn)
}

/// An SQLite error as its class only: messages can quote SQL or values.
fn class(e: &rusqlite::Error) -> String {
    match e.sqlite_error_code() {
        Some(code) => format!("SQLite error {code:?}"),
        None => "SQLite error".to_owned(),
    }
}

/// True when a non-empty `-wal` file sits beside `path`.
fn has_wal(path: &Path) -> bool {
    let mut name = path.as_os_str().to_owned();
    name.push("-wal");
    std::fs::metadata(name).is_ok_and(|m| m.len() > 0)
}

/// Puts one message of a piece-store file (schema 9) back together from
/// its recipe; `None` when a piece it names is not in the file. `len` is
/// the message's recorded length: nothing longer is built.
fn reassemble(conn: &Connection, recipe: &[u8], len: u64) -> Res<Option<Vec<u8>>> {
    let sql = |e: rusqlite::Error| format!("cannot read the database: {}", class(&e));
    let damaged = || "a stored message of the database is damaged".to_owned();
    let (ids, heads) = decode_recipe(recipe, MAX_RECIPE_PIECES).map_err(|_| damaged())?;
    let len = usize::try_from(len).map_err(|_| damaged())?;
    let mut head = conn
        .prepare_cached("SELECT bytes FROM head_pieces WHERE id = ?")
        .map_err(sql)?;
    let mut body = conn
        .prepare_cached("SELECT codec, len, bytes FROM pieces WHERE id = ?")
        .map_err(sql)?;
    let mut out = Vec::with_capacity(len.min(1 << 20));
    for (at, id) in ids.into_iter().enumerate() {
        let id = i64::try_from(id).map_err(|_| damaged())?;
        if at < heads {
            let line: Option<Vec<u8>> =
                head.query_row([id], |r| r.get(0)).optional().map_err(sql)?;
            let Some(line) = line else { return Ok(None) };
            out.extend_from_slice(&line);
        } else {
            let piece: Option<(u8, i64, Vec<u8>)> = body
                .query_row([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .optional()
                .map_err(sql)?;
            let Some((codec, raw_len, stored)) = piece else {
                return Ok(None);
            };
            // 0 raw, 1 zstd, 2 raw and not packed yet.
            let codec = match codec {
                0 | 2 => Codec::Raw,
                1 => Codec::Zstd,
                _ => return Err(damaged()),
            };
            let raw_len = usize::try_from(raw_len).map_err(|_| damaged())?;
            if raw_len > len.saturating_sub(out.len()) {
                return Err(damaged());
            }
            let raw = unpack_exact(&stored, codec, raw_len).map_err(|_| damaged())?;
            out.extend_from_slice(&raw);
        }
        if out.len() > len {
            return Err(damaged());
        }
    }
    if out.len() != len {
        return Err(damaged());
    }
    Ok(Some(out))
}

/// Loads the messages of the history database at `path`, in row order,
/// until `max_bytes` of distinct message bytes are held. `label` names the
/// input in the output; `confidential` marks real traffic.
pub fn load_db(path: &Path, label: &str, confidential: bool, max_bytes: u64) -> Res<Corpus> {
    let conn = open_read_only(path)?;
    let sql = |e: rusqlite::Error| format!("cannot read the database: {}", class(&e));
    let app_id: i64 = conn
        .pragma_query_value(None, "application_id", |r| r.get(0))
        .map_err(sql)?;
    let schema: i64 = conn
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .map_err(sql)?;
    if app_id != APPLICATION_ID {
        return Err(format!(
            "not a hexe history database (application_id {app_id:#x})"
        ));
    }
    if !SCHEMAS.contains(&schema) {
        return Err(format!(
            "history schema version {schema} is not supported (this tool reads 7 to 9)"
        ));
    }
    let mut corpus = Corpus {
        label: label.to_owned(),
        confidential,
        path: Some(path.to_path_buf()),
        schema,
        ..Corpus::default()
    };
    if has_wal(path) {
        corpus.warnings.push(
            "a non-empty -wal file sits beside the database: rows only in the WAL are not measured"
                .to_owned(),
        );
    }

    let mut index: HashMap<Vec<u8>, u32> = HashMap::new();
    let mut held = 0u64;
    let mut full = false;
    let pieces = schema >= PIECES;
    // The key of a message: its hash (blobs) or its recipe (pieces; equal
    // messages have equal recipes). The lengths come with the row in the
    // piece store.
    let mut rows = conn
        .prepare(if pieces {
            "SELECT m.id, m.req_recipe, m.resp_recipe, e.req_len, e.resp_len \
             FROM messages m JOIN entries e ON e.id = m.id ORDER BY m.id"
        } else {
            "SELECT id, req_hash, resp_hash, NULL, NULL FROM messages ORDER BY id"
        })
        .map_err(sql)?;
    let mut size = (!pieces)
        .then(|| conn.prepare("SELECT length(bytes) FROM blobs WHERE hash = ?"))
        .transpose()
        .map_err(sql)?;
    let mut bytes = (!pieces)
        .then(|| conn.prepare("SELECT bytes FROM blobs WHERE hash = ?"))
        .transpose()
        .map_err(sql)?;
    // `None`: the blob is missing; `Err(true)`: the budget is spent.
    let mut resolve = |key: Vec<u8>,
                       recorded: Option<i64>,
                       corpus: &mut Corpus,
                       held: &mut u64|
     -> Res<Result<Option<u32>, bool>> {
        if let Some(&i) = index.get(&key) {
            return Ok(Ok(Some(i)));
        }
        let len: Option<i64> = match size.as_mut() {
            Some(size) => size
                .query_row([&key], |r| r.get(0))
                .optional()
                .map_err(sql)?,
            None => recorded,
        };
        let Some(len) = len else {
            return Ok(Ok(None));
        };
        let len = u64::try_from(len).unwrap_or(0);
        if held.saturating_add(len) > max_bytes {
            return Ok(Err(true));
        }
        let blob: Vec<u8> = match bytes.as_mut() {
            Some(bytes) => bytes.query_row([&key], |r| r.get(0)).map_err(sql)?,
            None => match reassemble(&conn, &key, len)? {
                Some(blob) => blob,
                None => return Ok(Ok(None)),
            },
        };
        let hash = key;
        let Ok(i) = u32::try_from(corpus.blobs.len()) else {
            return Ok(Err(true));
        };
        *held += blob.len() as u64;
        corpus.blobs.push(blob);
        index.insert(hash, i);
        Ok(Ok(Some(i)))
    };
    let mut query = rows.query([]).map_err(sql)?;
    while let Some(r) = query.next().map_err(sql)? {
        if full {
            corpus.rows_skipped += 1;
            continue;
        }
        let id: i64 = r.get(0).map_err(sql)?;
        let req: Vec<u8> = r.get(1).map_err(sql)?;
        let resp: Option<Vec<u8>> = r.get(2).map_err(sql)?;
        let req_len: Option<i64> = r.get(3).map_err(sql)?;
        let resp_len: Option<i64> = r.get(4).map_err(sql)?;
        let req = match resolve(req, req_len, &mut corpus, &mut held)? {
            Ok(Some(i)) => i,
            Ok(None) => {
                corpus.rows_dangling += 1;
                continue;
            }
            Err(_) => {
                full = true;
                corpus.rows_skipped += 1;
                continue;
            }
        };
        let resp = match resp {
            None => None,
            Some(hash) => match resolve(hash, resp_len, &mut corpus, &mut held)? {
                Ok(Some(i)) => Some(i),
                Ok(None) => {
                    corpus.rows_dangling += 1;
                    continue;
                }
                Err(_) => {
                    full = true;
                    corpus.rows_skipped += 1;
                    continue;
                }
            },
        };
        corpus.rows.push(Row { id, req, resp });
    }
    if corpus.rows_skipped > 0 {
        corpus.warnings.push(format!(
            "byte budget reached: the first {} rows are measured, {} later rows are not (raise --max-bytes)",
            corpus.rows.len(),
            corpus.rows_skipped
        ));
    }
    if corpus.rows_dangling > 0 {
        corpus.warnings.push(format!(
            "{} rows name a blob that is not in the file and are left out",
            corpus.rows_dangling
        ));
    }
    Ok(corpus)
}
