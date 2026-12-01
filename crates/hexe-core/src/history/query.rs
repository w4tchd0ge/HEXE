//! History filters, sorting and keyset pagination, compiled to SQL.

use std::ops::RangeInclusive;

use rusqlite::types::Value;

use super::schema::{ICONTAINS, IN_SCOPE};
use super::{
    Highlight, HistoryError, HistoryId, HistoryResult, HistorySummary, MimeKind, ToolSource,
};
use crate::net::Scheme;

/// Default page size.
pub const DEFAULT_LIMIT: u32 = 500;

/// A column the history can be sorted by. Annotation columns are not
/// sortable because they change under a cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SortColumn {
    /// Insertion order.
    #[default]
    Id,
    /// Start time.
    Started,
    /// Host (byte order).
    Host,
    /// Method.
    Method,
    /// Path + query.
    Url,
    /// Status (rows without a response sort first ascending).
    Status,
    /// Request length.
    RequestLen,
    /// Response length (no response sorts first ascending).
    ResponseLen,
    /// MIME kind tag.
    Mime,
    /// HTML title (none sorts first ascending).
    Title,
    /// Tool source tag.
    Source,
    /// Upstream total time (unknown sorts first ascending).
    Duration,
}

impl SortColumn {
    /// The SQL sort expression. NULLs are coalesced so row-value comparison
    /// works for keyset pagination.
    pub(crate) fn expr(self) -> &'static str {
        match self {
            Self::Id => "e.id",
            Self::Started => "e.started_us",
            Self::Host => "e.host",
            Self::Method => "e.method",
            Self::Url => "e.url",
            Self::Status => "COALESCE(e.status, -1)",
            Self::RequestLen => "e.req_len",
            Self::ResponseLen => "COALESCE(e.resp_len, -1)",
            Self::Mime => "COALESCE(e.mime, '')",
            Self::Title => "COALESCE(e.title, '')",
            Self::Source => "e.source",
            Self::Duration => "COALESCE(e.total_us, -1)",
        }
    }

    /// True if [`Self::expr`] is TEXT (cursor keys must be
    /// [`CursorKey::Text`]); otherwise INTEGER.
    pub(crate) fn is_text(self) -> bool {
        matches!(
            self,
            Self::Host | Self::Method | Self::Url | Self::Mime | Self::Title | Self::Source
        )
    }

    /// The value of [`Self::expr`] for `s`, computed client-side.
    fn key_of(self, s: &HistorySummary) -> CursorKey {
        let int = |v: Option<i64>| CursorKey::Int(v.unwrap_or(-1));
        match self {
            Self::Id => CursorKey::Int(s.id.0),
            Self::Started => CursorKey::Int(super::store::to_micros(s.started)),
            Self::Host => CursorKey::Text(s.host.clone()),
            Self::Method => CursorKey::Text(s.method.clone()),
            Self::Url => CursorKey::Text(s.url.clone()),
            Self::Status => int(s.status.map(i64::from)),
            Self::RequestLen => int(i64::try_from(s.request_len).ok()),
            Self::ResponseLen => int(s.response_len.and_then(|l| i64::try_from(l).ok())),
            Self::Mime => {
                CursorKey::Text(s.mime.map(|m| m.as_str().to_owned()).unwrap_or_default())
            }
            Self::Title => CursorKey::Text(s.title.clone().unwrap_or_default()),
            Self::Source => CursorKey::Text(s.source.as_db()),
            Self::Duration => int(s
                .timings
                .total
                .map(|d| i64::try_from(d.as_micros()).unwrap_or(i64::MAX))),
        }
    }
}

/// Sort direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SortDir {
    /// Ascending.
    #[default]
    Asc,
    /// Descending.
    Desc,
}

/// The sort-column value of a cursor row.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum CursorKey {
    /// Integer columns.
    Int(i64),
    /// Text columns.
    Text(String),
}

/// A keyset pagination position: "rows after this one in this sort order".
/// Build it from the last row of a page with [`HistoryCursor::after`]; it
/// stays valid even if that row is deleted.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HistoryCursor {
    /// The sort column it was taken for.
    pub column: SortColumn,
    /// The row's sort value.
    pub key: CursorKey,
    /// The row's id (tie-breaker).
    pub id: HistoryId,
}

impl HistoryCursor {
    /// The position just after `row` when sorting by `column`.
    pub fn after(row: &HistorySummary, column: SortColumn) -> Self {
        Self {
            column,
            key: column.key_of(row),
            id: row.id,
        }
    }
}

/// The rows a view of the history is over (G3): Proxy history is the
/// proxy's rows, the Logger every tool's rows minus the spans it paused or
/// cleared. A [`HistoryQuery`]'s filters narrow its base further, and
/// [`HistoryTally::total`] counts the base, so a view's "N of M" and its
/// empty state are about its own rows. `Default` is the whole history.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HistoryBase {
    /// Only rows from these tools (empty: every tool).
    pub sources: Vec<ToolSource>,
    /// Never rows whose id lies in one of these ranges (inclusive). Each
    /// range costs one SQL condition, so callers keep the list short.
    pub hidden_ids: Vec<RangeInclusive<HistoryId>>,
}

impl HistoryBase {
    /// True if it is the whole history.
    pub fn is_empty(&self) -> bool {
        self.sources.is_empty() && self.hidden_ids.is_empty()
    }

    /// True if `s` is one of its rows (as the store decides).
    pub fn matches(&self, s: &HistorySummary) -> bool {
        (self.sources.is_empty() || self.sources.contains(&s.source))
            && !self.hidden_ids.iter().any(|r| r.contains(&s.id))
    }

    /// Pushes its conditions and their parameters.
    fn push_conds(&self, conds: &mut Vec<String>, params: &mut Vec<Value>) {
        if !self.sources.is_empty() {
            conds.push(format!(
                "e.source IN ({})",
                placeholders(self.sources.len())
            ));
            params.extend(self.sources.iter().map(|s| Value::Text(s.as_db())));
        }
        for r in &self.hidden_ids {
            // Row ids start at 1, so a span from the start (a Clear) or
            // to the end (a running pause) is a rowid bound SQLite seeks
            // to, not a condition tested on every row: `NOT BETWEEN` is
            // never used for a rowid range, so a Clear over 1M rows would
            // cost a scan of all of them per page and count.
            let (start, end) = (r.start().0, r.end().0);
            if start > end {
                // Empty: hides nothing.
                continue;
            }
            if start <= 1 {
                conds.push("e.id > ?".into());
                params.push(Value::Integer(end));
            } else if end == i64::MAX {
                conds.push("e.id < ?".into());
                params.push(Value::Integer(start));
            } else {
                conds.push("e.id NOT BETWEEN ? AND ?".into());
                params.push(Value::Integer(start));
                params.push(Value::Integer(end));
            }
        }
    }

    /// Compiled on its own (the tally's total).
    fn compile(&self) -> Compiled {
        let mut conds = Vec::new();
        let mut params = Vec::new();
        self.push_conds(&mut conds, &mut params);
        Compiled {
            where_sql: where_of(&conds),
            params,
        }
    }
}

/// Most [`HistoryQuery::also_hosts`] read.
pub const MAX_ALSO_HOSTS: usize = 32;

/// A history filter + sort + page. `Default` matches everything, oldest
/// first, [`DEFAULT_LIMIT`] rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryQuery {
    /// The rows the query is over (the whole history by default); the
    /// filters below narrow it.
    pub base: HistoryBase,
    /// Case-insensitive substring over URL, host and headers.
    pub text: Option<String>,
    /// Also search raw request/response bytes (slower: a full scan).
    pub search_bodies: bool,
    /// Exact host, case-insensitive.
    pub host: Option<String>,
    /// More exact hosts, any of which matches with [`Self::host`] (the Map's
    /// "these requests in Traffic" on a host joined from several traffic
    /// names, U8 QA-2209). Ignored without `host`; at most
    /// [`MAX_ALSO_HOSTS`].
    pub also_hosts: Vec<String>,
    /// Exact scheme (site map origins, G1).
    pub scheme: Option<Scheme>,
    /// Exact port (site map origins, G1).
    pub port: Option<u16>,
    /// Rows at or below this request path (a site map node, G1): the URL
    /// equals it or continues with `/`, `?` or `#`. Compared as stored (no
    /// decoding), case-sensitively.
    pub path_prefix: Option<String>,
    /// Exact method, case-sensitive.
    pub method: Option<String>,
    /// Keep rows whose status is in any of these ranges (empty: any; rows
    /// without a response never match a non-empty list).
    pub status: Vec<RangeInclusive<u16>>,
    /// Keep rows whose response MIME kind is listed (empty: any).
    pub mime: Vec<MimeKind>,
    /// Drop rows whose response MIME kind is listed. Rows without a
    /// response (no kind) are kept: "hide static" must not hide failed or
    /// dropped requests.
    pub exclude_mime: Vec<MimeKind>,
    /// Keep rows from these tools (empty: any).
    pub sources: Vec<ToolSource>,
    /// Only rows in the target scope the store was given
    /// ([`HistoryStore::set_scope`](super::HistoryStore::set_scope)); keeps
    /// every row while none is attached.
    pub in_scope_only: bool,
    /// Only rows whose request has query or body parameters.
    pub has_params: bool,
    /// Only rows with this highlight.
    pub highlight: Option<Highlight>,
    /// Lineage edge (§3/§4, M9 graph): only rows whose `parent_id` equals
    /// this id — i.e. the resends/mutations of one transaction. Uses the
    /// `entries_parent_id` index.
    pub parent_id: Option<HistoryId>,
    /// Producer edge (§3/§4, M9 graph): only rows whose `origin_ref` equals
    /// this exact value — the rows one scan+check+step or Recast tab
    /// produced. Uses the `entries_origin` index.
    pub origin_ref: Option<String>,
    /// Flow grouping (§3/§4, M9 graph): only rows of this `session_id`.
    /// Uses the `entries_session` index.
    pub session_id: Option<String>,
    /// Sort column and direction; ties break on id in the same direction.
    pub sort: (SortColumn, SortDir),
    /// Keyset position: return rows after this cursor. Its column must equal
    /// `sort.0`.
    pub after: Option<HistoryCursor>,
    /// Rows to skip (after the cursor, if any). Prefer `after` for paging.
    pub offset: u64,
    /// Maximum rows returned.
    pub limit: u32,
}

impl Default for HistoryQuery {
    fn default() -> Self {
        Self {
            base: HistoryBase::default(),
            text: None,
            search_bodies: false,
            host: None,
            also_hosts: Vec::new(),
            scheme: None,
            port: None,
            path_prefix: None,
            method: None,
            status: Vec::new(),
            mime: Vec::new(),
            exclude_mime: Vec::new(),
            sources: Vec::new(),
            in_scope_only: false,
            has_params: false,
            highlight: None,
            parent_id: None,
            origin_ref: None,
            session_id: None,
            sort: (SortColumn::Id, SortDir::Asc),
            after: None,
            offset: 0,
            limit: DEFAULT_LIMIT,
        }
    }
}

/// SQL pieces of a compiled query.
#[derive(Debug, Default)]
pub(crate) struct Compiled {
    /// ` WHERE …` (or empty).
    pub where_sql: String,
    /// Bound parameters for `where_sql`, in order.
    pub params: Vec<Value>,
}

impl HistoryQuery {
    /// Compiles the filters (without cursor, order or paging).
    pub(crate) fn compile_filter(&self) -> Compiled {
        self.compile_filter_window(None)
    }

    /// [`Self::compile_filter`] over the ids in `lo < id <= hi` only, the
    /// window pushed into the text subqueries too, so a batch of a batched
    /// pass (the in-memory facets, QA-1665) costs its window, not a scan of
    /// the whole history per batch.
    pub(crate) fn compile_filter_window(&self, window: Option<(i64, i64)>) -> Compiled {
        let mut conds: Vec<String> = Vec::new();
        let mut params: Vec<Value> = Vec::new();
        // ` AND <col> > ? AND <col> <= ?` for `col`, with its parameters.
        let within = |col: &str, params: &mut Vec<Value>| match window {
            Some((lo, hi)) => {
                params.push(Value::Integer(lo));
                params.push(Value::Integer(hi));
                format!("{col} > ? AND {col} <= ? AND ")
            }
            None => String::new(),
        };
        if window.is_some() {
            let w = within("e.id", &mut params);
            conds.push(w.trim_end_matches(" AND ").to_owned());
        }
        self.base.push_conds(&mut conds, &mut params);

        if let Some(text) = self.text.as_deref().filter(|t| !t.is_empty()) {
            let mut alts = Vec::new();
            // FTS5 parses its query as a NUL-terminated string, so a needle
            // with NUL would be cut short ("unterminated string"); those,
            // like needles shorter than a trigram, take the scan path.
            if text.chars().count() >= 3 && !text.contains('\0') {
                let w = within("rowid", &mut params);
                alts.push(format!(
                    "e.id IN (SELECT rowid FROM entries_fts WHERE {w}entries_fts MATCH ?)"
                ));
                params.push(Value::Text(fts_phrase(text)));
            } else {
                let w = within("rowid", &mut params);
                alts.push(format!(
                    "e.id IN (SELECT rowid FROM entries_fts WHERE {w}({ICONTAINS}(heads, ?) OR {ICONTAINS}(host, ?)))"
                ));
                params.push(Value::Text(text.to_owned()));
                params.push(Value::Text(text.to_owned()));
            }
            if self.search_bodies {
                // Bodies are content-addressed (F1): join `messages` to the
                // deduped `blobs` to scan the raw request/response bytes.
                let w = within("m.id", &mut params);
                alts.push(format!(
                    "e.id IN (SELECT m.id FROM messages m \
                     JOIN blobs rb ON rb.hash = m.req_hash \
                     LEFT JOIN blobs sb ON sb.hash = m.resp_hash \
                     WHERE {w}({ICONTAINS}(rb.bytes, ?) OR {ICONTAINS}(sb.bytes, ?)))"
                ));
                params.push(Value::Blob(text.as_bytes().to_vec()));
                params.push(Value::Blob(text.as_bytes().to_vec()));
            }
            conds.push(format!("({})", alts.join(" OR ")));
        }
        if let Some(host) = &self.host {
            let also: Vec<&String> = self.also_hosts.iter().take(MAX_ALSO_HOSTS).collect();
            if also.is_empty() {
                conds.push("e.host = ? COLLATE NOCASE".into());
            } else {
                let marks = vec!["?"; also.len() + 1].join(", ");
                conds.push(format!("e.host COLLATE NOCASE IN ({marks})"));
            }
            params.push(Value::Text(host.clone()));
            for h in also {
                params.push(Value::Text(h.clone()));
            }
        }
        if let Some(scheme) = self.scheme {
            conds.push("e.scheme = ?".into());
            params.push(Value::Text(scheme.as_str().into()));
        }
        if let Some(port) = self.port {
            conds.push("e.port = ?".into());
            params.push(Value::Integer(i64::from(port)));
        }
        if let Some(prefix) = &self.path_prefix {
            // `substr` counts characters of TEXT, so the lengths are chars.
            let below = ['/', '?', '#'].map(|c| format!("{prefix}{c}"));
            conds.push(
                "(e.url = ? OR substr(e.url, 1, ?) = ? OR substr(e.url, 1, ?) = ? \
                 OR substr(e.url, 1, ?) = ?)"
                    .into(),
            );
            params.push(Value::Text(prefix.clone()));
            for p in below {
                params.push(Value::Integer(
                    i64::try_from(p.chars().count()).unwrap_or(i64::MAX),
                ));
                params.push(Value::Text(p));
            }
        }
        if self.in_scope_only {
            conds.push(format!("{IN_SCOPE}(e.scheme, e.host, e.port, e.url)"));
        }
        if let Some(method) = &self.method {
            conds.push("e.method = ?".into());
            params.push(Value::Text(method.clone()));
        }
        if !self.status.is_empty() {
            let alts: Vec<&str> = self
                .status
                .iter()
                .map(|r| {
                    params.push(Value::Integer(i64::from(*r.start())));
                    params.push(Value::Integer(i64::from(*r.end())));
                    "e.status BETWEEN ? AND ?"
                })
                .collect();
            conds.push(format!("({})", alts.join(" OR ")));
        }
        if !self.mime.is_empty() {
            conds.push(format!("e.mime IN ({})", placeholders(self.mime.len())));
            params.extend(self.mime.iter().map(|m| Value::Text(m.as_str().into())));
        }
        if !self.exclude_mime.is_empty() {
            conds.push(format!(
                "(e.mime IS NULL OR e.mime NOT IN ({}))",
                placeholders(self.exclude_mime.len())
            ));
            params.extend(
                self.exclude_mime
                    .iter()
                    .map(|m| Value::Text(m.as_str().into())),
            );
        }
        if !self.sources.is_empty() {
            conds.push(format!(
                "e.source IN ({})",
                placeholders(self.sources.len())
            ));
            params.extend(self.sources.iter().map(|s| Value::Text(s.as_db())));
        }
        if self.has_params {
            conds.push("e.has_params = 1".into());
        }
        if let Some(h) = self.highlight {
            conds.push("e.highlight = ?".into());
            params.push(Value::Text(h.as_str().into()));
        }
        if let Some(parent) = self.parent_id {
            conds.push("e.parent_id = ?".into());
            params.push(Value::Integer(parent.0));
        }
        if let Some(origin) = &self.origin_ref {
            conds.push("e.origin_ref = ?".into());
            params.push(Value::Text(origin.clone()));
        }
        if let Some(session) = &self.session_id {
            conds.push("e.session_id = ?".into());
            params.push(Value::Text(session.clone()));
        }

        Compiled {
            where_sql: where_of(&conds),
            params,
        }
    }

    /// Compiles the full page query: filters, cursor, order, limit, offset.
    pub(crate) fn compile_page(&self, select: &str) -> HistoryResult<(String, Vec<Value>)> {
        let (column, dir) = self.sort;
        let filter = self.compile_filter();
        let mut sql = format!("{select}{}", filter.where_sql);
        let mut params = filter.params;
        let (cmp, order) = match dir {
            SortDir::Asc => (">", "ASC"),
            SortDir::Desc => ("<", "DESC"),
        };
        if let Some(cursor) = &self.after {
            sql.push_str(if filter.where_sql.is_empty() {
                " WHERE "
            } else {
                " AND "
            });
            sql.push_str(&self.cursor_cond(cursor, cmp, &mut params)?);
        }
        if column == SortColumn::Id {
            sql.push_str(&format!(" ORDER BY e.id {order}"));
        } else {
            sql.push_str(&format!(
                " ORDER BY {} {order}, e.id {order}",
                column.expr()
            ));
        }
        sql.push_str(" LIMIT ? OFFSET ?");
        params.push(Value::Integer(i64::from(self.limit)));
        params.push(Value::Integer(
            i64::try_from(self.offset).unwrap_or(i64::MAX),
        ));
        Ok((sql, params))
    }
}

impl HistoryQuery {
    /// The keyset condition `(key, id) cmp cursor` for this query's sort
    /// column; pushes its parameters.
    fn cursor_cond(
        &self,
        cursor: &HistoryCursor,
        cmp: &str,
        params: &mut Vec<Value>,
    ) -> HistoryResult<String> {
        let column = self.sort.0;
        if cursor.column != column {
            return Err(HistoryError::InvalidQuery(
                "cursor was taken for a different sort column",
            ));
        }
        // SQLite orders every INTEGER before every TEXT, so a key of the
        // wrong type would silently end or restart pagination.
        if column.is_text() != matches!(cursor.key, CursorKey::Text(_)) {
            return Err(HistoryError::InvalidQuery(
                "cursor key type does not match the sort column",
            ));
        }
        let sql = if column == SortColumn::Id {
            format!("e.id {cmp} ?")
        } else {
            params.push(match &cursor.key {
                CursorKey::Int(i) => Value::Integer(*i),
                CursorKey::Text(t) => Value::Text(t.clone()),
            });
            format!("({}, e.id) {cmp} (?, ?)", column.expr())
        };
        params.push(Value::Integer(cursor.id.0));
        Ok(sql)
    }

    /// Compiles a [`HistoryTally`]: matching rows, all rows, the highest id
    /// ever assigned and, for `at`, whether its row matches and how many
    /// matching rows sort before it. One statement, so every number comes
    /// from the same snapshot.
    ///
    /// Without filters each part is its own index-friendly subquery (the
    /// row count, a rowid lookup, a range count). With filters the matching
    /// rows are visited once and all three are aggregated in that pass, so
    /// an expensive filter (a text scan) is evaluated once, not three times.
    pub(crate) fn compile_tally(
        &self,
        at: Option<&HistoryCursor>,
    ) -> HistoryResult<(String, Vec<Value>)> {
        let filter = self.compile_filter();
        let w = &filter.where_sql;
        // The rows before the cursor are the ones after it in the reversed
        // order.
        let cmp = match self.sort.1 {
            SortDir::Asc => "<",
            SortDir::Desc => ">",
        };
        // The total counts the base (the whole history without one). With
        // no filter on top of a base the matching rows *are* the base, so
        // the one pass counts both (Proxy history's unfiltered tally would
        // otherwise count the proxy's rows twice).
        let base = self.base.compile();
        let only_base = !w.is_empty() && *w == base.where_sql;
        const SEQ: &str = "(SELECT seq FROM sqlite_sequence WHERE name = 'entries')";
        let (totals, mut params) = if only_base {
            (format!("count(*), {SEQ}"), Vec::new())
        } else {
            (
                format!("(SELECT count(*) FROM entries e{}), {SEQ}", base.where_sql),
                base.params,
            )
        };
        // Parameters in statement order: the total's, the cursor's, then
        // the filter's.
        let sql = if w.is_empty() {
            let mut sql = format!("SELECT (SELECT count(*) FROM entries e), {totals}");
            match at {
                Some(cursor) => {
                    params.push(Value::Integer(cursor.id.0));
                    sql.push_str(", EXISTS(SELECT 1 FROM entries e WHERE e.id = ?)");
                    let cond = self.cursor_cond(cursor, cmp, &mut params)?;
                    sql.push_str(&format!(", (SELECT count(*) FROM entries e WHERE {cond})"));
                }
                None => sql.push_str(", 0, 0"),
            }
            sql
        } else {
            let (found, before) = match at {
                Some(cursor) => {
                    params.push(Value::Integer(cursor.id.0));
                    let cond = self.cursor_cond(cursor, cmp, &mut params)?;
                    (
                        "coalesce(max(e.id = ?), 0)".to_owned(),
                        format!("coalesce(sum({cond}), 0)"),
                    )
                }
                None => ("0".to_owned(), "0".to_owned()),
            };
            params.extend(filter.params);
            format!("SELECT count(*), {totals}, {found}, {before} FROM entries e{w}")
        };
        Ok((sql, params))
    }
}

/// Counts taken together by
/// [`HistoryStore::tally_matching`](super::HistoryStore::tally_matching).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HistoryTally {
    /// Rows matching the query's filters.
    pub matched: u64,
    /// Rows in the query's [`HistoryBase`] (the whole history by default).
    pub total: u64,
    /// The highest row id ever assigned when the counts were taken (`None`
    /// before the first insert). Ids are never reused, so every row at or
    /// below it is reflected in `matched` and `total`: a subscriber can
    /// ignore `Added` events for those ids.
    pub last_id: Option<HistoryId>,
    /// Where the row asked about sits among the matching rows in the
    /// query's sort (0-based); `None` if it is gone or does not match.
    pub position: Option<u64>,
}

fn where_of(conds: &[String]) -> String {
    if conds.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", conds.join(" AND "))
    }
}

fn placeholders(n: usize) -> String {
    vec!["?"; n].join(", ")
}

/// An FTS5 phrase literal: `"…"` with inner quotes doubled, so the needle is
/// matched as a literal substring (trigram tokenizer), never as FTS syntax.
fn fts_phrase(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phrase_escapes_quotes() {
        assert_eq!(fts_phrase(r#"a"b"#), r#""a""b""#);
        assert_eq!(fts_phrase("x OR y*"), "\"x OR y*\"");
    }

    #[test]
    fn cursor_column_must_match_sort() {
        let q = HistoryQuery {
            sort: (SortColumn::Host, SortDir::Asc),
            after: Some(HistoryCursor {
                column: SortColumn::Status,
                key: CursorKey::Int(200),
                id: HistoryId(1),
            }),
            ..HistoryQuery::default()
        };
        assert!(matches!(
            q.compile_page("SELECT 1 FROM entries e"),
            Err(HistoryError::InvalidQuery(_))
        ));
    }

    #[test]
    fn default_query_has_no_where() {
        let c = HistoryQuery::default().compile_filter();
        assert!(c.where_sql.is_empty());
        assert!(c.params.is_empty());
    }
}
