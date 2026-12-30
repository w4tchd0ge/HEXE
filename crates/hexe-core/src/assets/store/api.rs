//! API descriptions (OPENAPI) filed as discovered URLs.
//!
//! There is no second list of endpoints. Each path of a description is an
//! ordinary `discovered_urls` row under the service of the address the user
//! chose, written the way it stands in the file (`/users/{id}`), so the Map
//! shows it as found and not yet seen. `api_operations` only adds what a
//! found URL cannot say: which methods the file names there and the example
//! values a request opens with. A URL ffuf already found keeps its status
//! and its job; the operation joins it.
//!
//! Importing is an upsert: the same file on the same address changes
//! nothing, a newer file updates its operations, another address files them
//! there too. Nothing is sent and no scope rule is touched.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use rusqlite::{params, OptionalExtension};
use sha2::{Digest, Sha256};

use super::ffuf::{add_service, service_map};
use super::results::MAX_URLS_PER_SERVICE;
use super::{
    corrupt, find_import, lock, now_trunc, run_blocking, to_micros, Announce, AssetStore,
    AssetsError, AssetsResult, Inner,
};
use crate::apispec::{self, ApiDescription, Sketch};
use crate::assets::model::{ImportCounts, ImportFormat, ImportId, ImportRecord, ServiceId};
use crate::assets::validate::{self, HttpUrl, ValueError};
use crate::http::decode::{decode_body, DecodeLimits};
use crate::http::HttpMessage;
use crate::project::fsutil::{read_bounded, ReadError};

/// What a service added for an API description is marked with.
const API_SERVICE_SOURCE: &str = "API import";
/// What the Map says found a URL that only a description names.
pub const API_SOURCE: &str = "API description";

/// A description as it was read, with where from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiSource {
    /// The file's name, or the URL it was read from.
    pub name: String,
    /// The SHA-256 of its bytes.
    pub sha256: [u8; 32],
    /// The URL that served it, when it came from traffic.
    pub served_from: Option<String>,
    /// What it says.
    pub description: Arc<ApiDescription>,
}

impl ApiSource {
    /// Reads `bytes` (blocking: run it off the UI thread).
    pub fn read(name: String, served_from: Option<String>, bytes: &[u8]) -> AssetsResult<Self> {
        let d = apispec::parse(bytes).map_err(|e| AssetsError::Parse(e.to_string()))?;
        Ok(Self {
            name,
            sha256: Sha256::digest(bytes).into(),
            served_from,
            description: Arc::new(d),
        })
    }

    /// Reads the file at `path`, at most [`apispec::MAX_FILE`] bytes
    /// (blocking).
    pub fn file(path: &Path) -> AssetsResult<Self> {
        let max = u64::try_from(apispec::MAX_FILE).unwrap_or(u64::MAX);
        let bytes = read_bounded(path, max).map_err(|e| match e {
            ReadError::NotFound => AssetsError::NotFound(path.to_path_buf()),
            ReadError::NotAFile => AssetsError::NotAFile(path.to_path_buf()),
            ReadError::TooLarge(_) => {
                AssetsError::Parse(apispec::ApiSpecError::TooLarge.to_string())
            }
            ReadError::Io(source) => AssetsError::Io {
                path: path.to_path_buf(),
                source,
            },
        })?;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        Self::read(name, None, &bytes)
    }

    /// Reads the body of `response`, served at `url` (blocking).
    pub fn response(url: String, response: &HttpMessage) -> AssetsResult<Self> {
        let limits = DecodeLimits {
            // One more, so a longer body is refused and not cut.
            max_output: u64::try_from(apispec::MAX_FILE)
                .unwrap_or(u64::MAX)
                .saturating_add(1),
        };
        let body = decode_body(response, &limits);
        Self::read(url.clone(), Some(url), &body.bytes)
    }

    /// The addresses to offer, best first ([`apispec::server_choices`]).
    pub fn servers(&self) -> Vec<String> {
        apispec::server_choices(&self.description.servers, self.served_from.as_deref())
    }
}

/// One description to file.
#[derive(Debug, Clone)]
pub struct ApiImport {
    /// The description.
    pub source: ApiSource,
    /// The server address its paths go under ([`api_server`]).
    pub server: String,
}

/// What [`AssetStore::import_api`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiOutcome {
    /// The import's row.
    pub import: ImportRecord,
    /// The service the operations are under.
    pub service: ServiceId,
    /// Operations that were not known.
    pub new: usize,
    /// Known ones whose summary or example values changed.
    pub updated: usize,
    /// Known ones the file says the same about.
    pub unchanged: usize,
    /// Operations whose URL is not usable (too long).
    pub invalid: usize,
    /// Operations over the service's URL limit.
    pub capped: usize,
}

/// One operation filed at a URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiOperation {
    /// The URL as stored, `{parameters}` in place.
    pub url: String,
    /// The method.
    pub method: String,
    /// The file's summary (untrusted), or empty.
    pub summary: String,
    /// The values its request opens with.
    pub sketch: Sketch,
}

/// The server address `s` as descriptions are filed under: a strict
/// `http(s)` URL without a query and without a `{variable}` left in it. Its
/// path keeps no trailing `/`.
pub fn api_server(s: &str) -> Result<HttpUrl, ValueError> {
    let mut u = validate::http_url(s.trim())?;
    if let Some(c) = u.target.chars().find(|c| matches!(c, '{' | '}' | '?')) {
        return Err(ValueError::BadChar(c));
    }
    let kept = u.target.trim_end_matches('/').len();
    u.target.truncate(kept);
    Ok(u)
}

fn import(inner: &Inner, ask: &ApiImport) -> AssetsResult<ApiOutcome> {
    let base = api_server(&ask.server)
        .map_err(|e| AssetsError::Parse(format!("the server address: {e}")))?;
    let mut conn = lock(&inner.conn);
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let now_us = to_micros(now_trunc());
    let mut name = ask.source.name.clone();
    crate::tools::nmap_cut(&mut name, 1024);
    let import = match find_import(&tx, &ask.source.sha256)? {
        Some(p) => {
            tx.execute(
                "UPDATE imports SET imported_us = ?, file_name = ? WHERE id = ?",
                params![now_us, name, p.id.0],
            )?;
            p.id.0
        }
        None => {
            tx.execute(
                "INSERT INTO imports (file_name, sha256, format, imported_us) VALUES (?, ?, ?, ?)",
                params![
                    name,
                    ask.source.sha256.as_slice(),
                    ImportFormat::OpenApi.as_str(),
                    now_us
                ],
            )?;
            tx.last_insert_rowid()
        }
    };
    let mut counts = ImportCounts::default();
    let known = service_map(&tx)?
        .get(&(base.host.clone(), base.port))
        .copied();
    let service = match known {
        Some(id) => id,
        None => add_service(&tx, &base, import, now_us, API_SERVICE_SOURCE, &mut counts)?
            .ok_or_else(|| AssetsError::Parse("the server address has no host".to_owned()))?,
    };
    let mut filed: i64 = tx.query_row(
        "SELECT count(*) FROM discovered_urls WHERE service = ?",
        [service],
        |r| r.get(0),
    )?;
    let most = i64::try_from(MAX_URLS_PER_SERVICE).unwrap_or(i64::MAX);
    let (mut new, mut updated, mut unchanged, mut invalid, mut capped) = (0, 0, 0, 0, 0);
    let mut urls: HashSet<i64> = HashSet::new();
    let prefix = base.to_string();
    for op in &ask.source.description.operations {
        let Ok(url) = validate::http_url(&format!("{prefix}{}", op.path)) else {
            invalid += 1;
            continue;
        };
        let url = url.to_string();
        let at: Option<i64> = tx
            .prepare_cached("SELECT id FROM discovered_urls WHERE service = ? AND url = ?")?
            .query_row(params![service, url], |r| r.get(0))
            .optional()?;
        let at = match at {
            Some(id) => {
                // Whoever found it keeps it: only the time moves.
                tx.prepare_cached("UPDATE discovered_urls SET last_seen_us = ? WHERE id = ?")?
                    .execute(params![now_us, id])?;
                id
            }
            None if filed >= most => {
                capped += 1;
                continue;
            }
            None => {
                tx.prepare_cached(
                    "INSERT INTO discovered_urls (service, url, import, first_seen_us, last_seen_us)
                     VALUES (?, ?, ?, ?, ?)",
                )?
                .execute(params![service, url, import, now_us, now_us])?;
                filed += 1;
                tx.last_insert_rowid()
            }
        };
        urls.insert(at);
        let sketch = super::to_json(&op.sketch)?;
        let was: Option<(String, String)> = tx
            .prepare_cached(
                "SELECT summary, sketch FROM api_operations WHERE url = ? AND method = ?",
            )?
            .query_row(params![at, op.method], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        match was {
            None => new += 1,
            Some((s, k)) if s == op.summary && k == sketch => unchanged += 1,
            Some(_) => updated += 1,
        }
        tx.prepare_cached(
            "INSERT INTO api_operations (url, method, summary, sketch) VALUES (?, ?, ?, ?)
             ON CONFLICT (url, method) DO UPDATE SET summary = excluded.summary,
                 sketch = excluded.sketch",
        )?
        .execute(params![at, op.method, op.summary, sketch])?;
    }
    let n = |v: usize| u32::try_from(v).unwrap_or(u32::MAX);
    tx.execute(
        "UPDATE imports SET hosts_new = ?, services_new = ?, urls_kept = ?, urls_services = 1,
             urls_invalid = ?, urls_capped = ? WHERE id = ?",
        params![
            counts.hosts_new,
            counts.services_new,
            n(urls.len()),
            n(invalid),
            n(capped),
            import
        ],
    )?;
    let record =
        find_import(&tx, &ask.source.sha256)?.ok_or_else(|| corrupt("import row vanished"))?;
    tx.commit()?;
    tracing::info!(
        import,
        new,
        updated,
        unchanged,
        invalid,
        capped,
        "API description imported"
    );
    Ok(ApiOutcome {
        import: record,
        service: ServiceId(service),
        new,
        updated,
        unchanged,
        invalid,
        capped,
    })
}

/// The operations filed at `url` (a stored URL or its path without the
/// query), in the file's order.
fn operations_at(inner: &Inner, url: &str) -> AssetsResult<Vec<ApiOperation>> {
    let conn = lock(&inner.conn);
    // `?` and what follows it: a path that carries a fixed query.
    let mut stmt = conn.prepare(
        "SELECT d.url, o.method, o.summary, o.sketch FROM discovered_urls d
         JOIN api_operations o ON o.url = d.id
         WHERE d.url = ?1 OR (d.url >= ?1 || '?' AND d.url < ?1 || '@') ORDER BY o.id LIMIT 200",
    )?;
    let rows = stmt.query_map([url], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (url, method, summary, sketch) = row?;
        out.push(ApiOperation {
            url,
            method,
            summary,
            // A row that no longer reads opens as a bare request.
            sketch: serde_json::from_str(&sketch).unwrap_or_default(),
        });
    }
    Ok(out)
}

impl AssetStore {
    /// Files an API description's operations under its server address.
    /// Sends nothing and changes no scope.
    pub async fn import_api(&self, ask: ApiImport) -> AssetsResult<ApiOutcome> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let _announce = Announce::new(&inner);
            import(&inner, &ask)
        })
        .await
    }

    /// The described operations at `url`: a stored URL, or a path of the
    /// Map (no query), which also gives the ones with a fixed query.
    pub async fn api_operations(&self, url: String) -> AssetsResult<Vec<ApiOperation>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || operations_at(&inner, &url)).await
    }

    /// What the Map calls the import `id` as the finder of a URL.
    pub async fn import_label(&self, id: ImportId) -> AssetsResult<&'static str> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = lock(&inner.conn);
            let format: Option<String> = conn
                .query_row("SELECT format FROM imports WHERE id = ?", [id.0], |r| {
                    r.get(0)
                })
                .optional()?;
            Ok(source_label(format.as_deref()))
        })
        .await
    }
}

/// The source label of a URL an import of `format` filed.
pub(super) fn source_label(format: Option<&str>) -> &'static str {
    match format.and_then(ImportFormat::parse) {
        Some(ImportFormat::OpenApi) => API_SOURCE,
        _ => super::ffuf::FFUF_SOURCE,
    }
}
