//! History filters, sorting and keyset pagination, compiled to SQL.

use std::ops::RangeInclusive;
use std::time::{Duration, SystemTime};

use rusqlite::types::Value;

use super::schema::{ICONTAINS, IN_SCOPE};
use super::textsearch::{self, TEXT_HIT};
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

/// Sort direction (the one every table shares).
pub use crate::tree::SortDir;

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

/// A class of responses a history view can hide ([`HistoryQuery::hide`];
/// playtest B8). Wider than one [`MimeKind`]: it reads the stored media
/// type and request path too, so SVG counts as an image and a source map
/// is a class of its own. Never read from a body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HideClass {
    /// [`MimeKind::Image`], or any `image/*` media type (`image/svg+xml`,
    /// which is otherwise XML).
    Image,
    /// [`MimeKind::Media`], or any `audio/*` / `video/*` media type.
    Media,
    /// [`MimeKind::Css`].
    Css,
    /// [`MimeKind::Font`], or any `font/*` media type.
    Font,
    /// [`MimeKind::Script`].
    Script,
    /// A request path ending in `.map` (`app.js.map`, `site.css.map`; the
    /// query string is not part of the path), whatever the body is.
    SourceMap,
}

impl HideClass {
    /// Every class, in display order.
    pub const ALL: [Self; 6] = [
        Self::Image,
        Self::Media,
        Self::Css,
        Self::Font,
        Self::Script,
        Self::SourceMap,
    ];

    /// The name in config and on screen.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Media => "media",
            Self::Css => "css",
            Self::Font => "font",
            Self::Script => "script",
            Self::SourceMap => "sourcemap",
        }
    }

    /// Parses a config name (exact, lowercase).
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.as_str() == s)
    }

    const fn bit(self) -> u8 {
        match self {
            Self::Image => 1,
            Self::Media => 1 << 1,
            Self::Css => 1 << 2,
            Self::Font => 1 << 3,
            Self::Script => 1 << 4,
            Self::SourceMap => 1 << 5,
        }
    }

    /// The MIME kind stored for the class, if it has one.
    const fn kind(self) -> Option<MimeKind> {
        match self {
            Self::Image => Some(MimeKind::Image),
            Self::Media => Some(MimeKind::Media),
            Self::Css => Some(MimeKind::Css),
            Self::Font => Some(MimeKind::Font),
            Self::Script => Some(MimeKind::Script),
            Self::SourceMap => None,
        }
    }

    /// Media-type prefixes that also put a response in the class.
    const fn media_prefixes(self) -> &'static [&'static str] {
        match self {
            Self::Image => &["image/"],
            Self::Media => &["audio/", "video/"],
            Self::Font => &["font/"],
            Self::Css | Self::Script | Self::SourceMap => &[],
        }
    }
}

/// A set of [`HideClass`]es. Empty hides nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct HideSet(u8);

impl HideSet {
    /// Nothing hidden.
    pub const NONE: Self = Self(0);

    /// The set a fresh Proxy history view hides (playtest B8): images
    /// (SVG included), audio and video, CSS, fonts and source maps.
    /// Scripts stay visible.
    pub const DEFAULT: Self = Self(
        HideClass::Image.bit()
            | HideClass::Media.bit()
            | HideClass::Css.bit()
            | HideClass::Font.bit()
            | HideClass::SourceMap.bit(),
    );

    /// The set holding `classes`.
    pub fn of(classes: impl IntoIterator<Item = HideClass>) -> Self {
        Self(classes.into_iter().fold(0, |acc, c| acc | c.bit()))
    }

    /// True if `class` is in the set.
    pub const fn contains(self, class: HideClass) -> bool {
        self.0 & class.bit() != 0
    }

    /// True if nothing is hidden.
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Its classes, in display order.
    pub fn classes(self) -> impl Iterator<Item = HideClass> {
        HideClass::ALL
            .into_iter()
            .filter(move |c| self.contains(*c))
    }

    /// True if a query hiding this set drops `row`: the rule of
    /// [`Self::push_cond`] over a summary (tests and callers that hold
    /// rows; the store filters in SQL).
    pub fn hides(self, row: &HistorySummary) -> bool {
        let Some(kind) = row.mime else {
            return false;
        };
        let media = row.media_type.as_deref().unwrap_or_default();
        let path = row.url.split(['?', '#']).next().unwrap_or_default();
        self.classes().any(|c| {
            c.kind() == Some(kind)
                || c.media_prefixes().iter().any(|p| media.starts_with(p))
                || (c == HideClass::SourceMap
                    && path
                        .len()
                        .checked_sub(4)
                        .and_then(|at| path.get(at..))
                        .is_some_and(|end| end.eq_ignore_ascii_case(".map")))
        })
    }

    /// The SQL condition that drops the set's rows, with its parameters.
    /// Rows without a response (no kind) are kept, as with
    /// [`HistoryQuery::exclude_mime`]. Reads `mime`, `media_type` and `url`
    /// of the entry row only.
    fn push_cond(self, conds: &mut Vec<String>, params: &mut Vec<Value>) {
        if self.is_empty() {
            return;
        }
        let mut alts: Vec<String> = Vec::new();
        let kinds: Vec<MimeKind> = self.classes().filter_map(HideClass::kind).collect();
        if !kinds.is_empty() {
            alts.push(format!("e.mime IN ({})", placeholders(kinds.len())));
            params.extend(kinds.iter().map(|m| Value::Text(m.as_str().into())));
        }
        for prefix in self.classes().flat_map(HideClass::media_prefixes) {
            // Media types are stored lowercased; `substr` counts chars and
            // the prefixes are ASCII. NULL (no Content-Type) is no match.
            alts.push("substr(e.media_type, 1, ?) = ?".into());
            params.push(Value::Integer(
                i64::try_from(prefix.len()).unwrap_or(i64::MAX),
            ));
            params.push(Value::Text((*prefix).to_owned()));
        }
        if self.contains(HideClass::SourceMap) {
            // The path is the stored URL up to its `?` (or `#`).
            alts.push(format!("lower(substr({URL_PATH}, -4)) = '.map'"));
        }
        // `IS NOT 1`: a NULL alternative (no media type) never hides a row.
        conds.push(format!(
            "(e.mime IS NULL OR ({}) IS NOT 1)",
            alts.join(" OR ")
        ));
    }
}

/// The path of an entry's stored URL: the text before its first `?` or `#`.
/// Whichever comes first ends the path, as in [`HideSet::hides`]
/// (`a.map#x?y` is a map: its `?` belongs to the fragment).
const URL_PATH: &str = "substr(e.url, 1, CASE \
     WHEN instr(e.url, '?') > 0 AND instr(e.url, '#') > 0 \
       THEN min(instr(e.url, '?'), instr(e.url, '#')) - 1 \
     WHEN instr(e.url, '?') > 0 THEN instr(e.url, '?') - 1 \
     WHEN instr(e.url, '#') > 0 THEN instr(e.url, '#') - 1 \
     ELSE length(e.url) END)";

/// Most [`HistoryQuery::also_hosts`] read.
pub const MAX_ALSO_HOSTS: usize = 32;

/// A history filter + sort + page. `Default` matches everything, oldest
/// first, [`DEFAULT_LIMIT`] rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryQuery {
    /// The rows the query is over (the whole history by default); the
    /// filters below narrow it.
    pub base: HistoryBase,
    /// Case-insensitive substring over URL, host, headers and tags.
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
    /// Host `LIKE … ESCAPE '\\'` patterns (a filter's `host:*.example.com`,
    /// E9), any of which matches with [`Self::host`] and
    /// [`Self::also_hosts`].
    pub host_patterns: Vec<String>,
    /// Exact scheme (site map origins, G1).
    pub scheme: Option<Scheme>,
    /// Exact port (site map origins, G1).
    pub port: Option<u16>,
    /// Keep rows whose port is in any of these ranges (empty: any; E9
    /// `port:8000..8999`).
    pub port_ranges: Vec<RangeInclusive<u16>>,
    /// Rows at or below this request path (a site map node, G1): the URL
    /// equals it or continues with `/`, `?` or `#`. Compared as stored (no
    /// decoding), case-sensitively.
    pub path_prefix: Option<String>,
    /// Exact method, case-sensitive.
    pub method: Option<String>,
    /// More exact methods, any of which matches with [`Self::method`]
    /// (E9 `method:POST,PUT`). Ignored without `method`.
    pub also_methods: Vec<String>,
    /// Keep rows whose status is in any of these ranges (empty: any; rows
    /// without a response never match a non-empty list).
    pub status: Vec<RangeInclusive<u16>>,
    /// Keep rows whose response MIME kind is listed (empty: any).
    pub mime: Vec<MimeKind>,
    /// Drop rows whose response MIME kind is listed. Rows without a
    /// response (no kind) are kept: "hide static" must not hide failed or
    /// dropped requests.
    pub exclude_mime: Vec<MimeKind>,
    /// Drop rows of these classes (a view's hide list, playtest B8). Like
    /// [`Self::exclude_mime`] it keeps rows without a response, and it
    /// composes with every other filter.
    pub hide: HideSet,
    /// Keep rows from these tools (empty: any).
    pub sources: Vec<ToolSource>,
    /// Only rows in the target scope the store was given
    /// ([`HistoryStore::set_scope`](super::HistoryStore::set_scope)); keeps
    /// every row while none is attached.
    pub in_scope_only: bool,
    /// Only rows whose request has query or body parameters.
    pub has_params: bool,
    /// Only rows with one of these highlights (empty: any; `mark:red`).
    pub highlights: Vec<Highlight>,
    /// Only rows with a highlight (`Some(true)`) or without (`mark:yes`).
    pub marked: Option<bool>,
    /// Only rows with a comment (`Some(true)`) or without (`note:yes`).
    pub noted: Option<bool>,
    /// Only rows with one of these tags (as stored; `*` stands for any
    /// text, so `*` alone is "tagged at all"; empty: any row).
    pub tags: Vec<String>,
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
    /// Only rows started within this long before the query runs (E9
    /// `since:5m`; relative, so a kept query slides with the clock).
    pub since: Option<Duration>,
    /// Only the newest this many rows matching every other filter (E9
    /// `last:500`): an id lower bound found by one subquery.
    pub last: Option<u32>,
    /// Rows matching any of these filters are left out (E9 negation:
    /// `-status:404`). Only their filter fields are read; their text is
    /// ignored (the text search prepares one needle per statement).
    pub exclude: Vec<HistoryQuery>,
    /// Rows must match each of these filters too (E9: a second term of a
    /// field, `status:4xx status:404`). Read like [`Self::exclude`].
    pub require: Vec<HistoryQuery>,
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
            host_patterns: Vec::new(),
            scheme: None,
            port: None,
            port_ranges: Vec::new(),
            path_prefix: None,
            method: None,
            also_methods: Vec::new(),
            status: Vec::new(),
            mime: Vec::new(),
            exclude_mime: Vec::new(),
            hide: HideSet::NONE,
            sources: Vec::new(),
            in_scope_only: false,
            has_params: false,
            highlights: Vec::new(),
            marked: None,
            noted: None,
            tags: Vec::new(),
            parent_id: None,
            origin_ref: None,
            session_id: None,
            since: None,
            last: None,
            exclude: Vec::new(),
            require: Vec::new(),
            sort: (SortColumn::Id, SortDir::Asc),
            after: None,
            offset: 0,
            limit: DEFAULT_LIMIT,
        }
    }
}

/// SQL: the row has a highlight.
pub(crate) const MARKED: &str = "e.highlight IS NOT NULL";

/// SQL: the row has a comment (1 or 0, never NULL).
pub(crate) const NOTED: &str = "(COALESCE(e.comment, '') <> '')";

/// A group of filter choices counted without its own terms
/// ([`FacetCounts`](super::FacetCounts)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CountGroup {
    Hosts,
    Status,
    Marked,
    Noted,
    Assets,
    Static,
    Scope,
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
    /// The extra passes the counts need: each group with terms of its own
    /// in this query, and the query without them. A group without any is
    /// counted by the main pass.
    pub(crate) fn count_passes(&self) -> Vec<(CountGroup, HistoryQuery)> {
        let mut out = Vec::new();
        let mut add = |group, clear: fn(&mut HistoryQuery)| {
            let mut q = self.clone();
            clear(&mut q);
            if q != *self {
                out.push((group, q));
            }
        };
        add(CountGroup::Hosts, |q| {
            q.host = None;
            q.also_hosts.clear();
            q.host_patterns.clear();
        });
        add(CountGroup::Status, |q| q.status.clear());
        // Two switches that are ANDed: each keeps the other's term.
        add(CountGroup::Marked, |q| {
            q.highlights.clear();
            q.marked = None;
        });
        add(CountGroup::Noted, |q| q.noted = None);
        // `last:N` moves its window when a switch goes: "N hidden" would
        // not be the rows that come back.
        if self.last.is_none() {
            add(CountGroup::Assets, |q| q.hide = HideSet::NONE);
            add(CountGroup::Static, |q| q.exclude_mime.clear());
            add(CountGroup::Scope, |q| q.in_scope_only = false);
        }
        out
    }

    /// This query without its tag terms, for the counts of the tag group
    /// (a tag of a nested filter stays, as a host of one does).
    pub(crate) fn without_tags(&self) -> Self {
        Self {
            tags: Vec::new(),
            after: None,
            offset: 0,
            ..self.clone()
        }
    }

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
        if let Some((lo, hi)) = window {
            conds.push("e.id > ? AND e.id <= ?".into());
            params.push(Value::Integer(lo));
            params.push(Value::Integer(hi));
        }
        self.base.push_conds(&mut conds, &mut params);
        self.push_filter(window, true, &mut conds, &mut params);
        if let Some(n) = self.last {
            // E9 `last:N`: the newest N rows matching everything else, as
            // an id lower bound (the N-th newest match's id) taken over the
            // whole set, never the window. Uncorrelated: SQLite runs it once
            // per statement, newest first along the rowid.
            let mut inner = Vec::new();
            let mut inner_params = Vec::new();
            self.base.push_conds(&mut inner, &mut inner_params);
            self.push_filter(None, true, &mut inner, &mut inner_params);
            conds.push(format!(
                "e.id >= COALESCE((SELECT e.id FROM entries e{} \
                 ORDER BY e.id DESC LIMIT 1 OFFSET ?), 0)",
                where_of(&inner)
            ));
            params.extend(inner_params);
            params.push(Value::Integer(i64::from(n.max(1)) - 1));
        }
        Compiled {
            where_sql: where_of(&conds),
            params,
        }
    }

    /// Pushes the filter fields' conditions (not the base, the window bound
    /// or `last`). `text`: the text search too (an exclusion has none).
    fn push_filter(
        &self,
        window: Option<(i64, i64)>,
        text: bool,
        conds: &mut Vec<String>,
        params: &mut Vec<Value>,
    ) {
        // ` AND <col> > ? AND <col> <= ?` for `col`, with its parameters.
        let within = |col: &str, params: &mut Vec<Value>| match window {
            Some((lo, hi)) => {
                params.push(Value::Integer(lo));
                params.push(Value::Integer(hi));
                format!("{col} > ? AND {col} <= ? AND ")
            }
            None => String::new(),
        };
        let needle = self.text.as_deref().filter(|t| text && !t.is_empty());
        if let Some(text) = needle {
            let mut alts = Vec::new();
            // `url` and `host` are indexed per row. FTS5 parses its query
            // as a NUL-terminated string, so a needle with NUL would be cut
            // short ("unterminated string"); those, like needles shorter
            // than a trigram, take the scan path.
            if textsearch::trigram_ok(text) {
                let w = within("rowid", params);
                alts.push(format!(
                    "e.id IN (SELECT rowid FROM entries_fts WHERE {w}entries_fts MATCH ?)"
                ));
                params.push(Value::Text(fts_phrase(text)));
            } else {
                let w = within("rowid", params);
                alts.push(format!(
                    "e.id IN (SELECT rowid FROM entries_fts WHERE {w}{ICONTAINS}(host, ?))"
                ));
                params.push(Value::Text(text.to_owned()));
            }
            // The user's own names count as text: a word finds its tag.
            alts.push(format!(
                "e.id IN (SELECT x.entry_id FROM tags t JOIN entry_tags x ON x.tag_id = t.id \
                 WHERE {ICONTAINS}(t.name, ?))"
            ));
            params.push(Value::Text(text.to_lowercase()));
            // The heads (and with `search_bodies` the whole messages) are
            // pieces: the store works out the matching rows before the
            // statement (`textsearch`), and the statement tests membership.
            alts.push(format!("{TEXT_HIT}(?, e.id)"));
            params.push(Value::Text(textsearch::token(text, self.search_bodies)));
            conds.push(format!("({})", alts.join(" OR ")));
        }
        if self.host.is_some() || !self.host_patterns.is_empty() {
            let mut alts: Vec<String> = Vec::new();
            if let Some(host) = &self.host {
                let also: Vec<&String> = self.also_hosts.iter().take(MAX_ALSO_HOSTS).collect();
                if also.is_empty() {
                    alts.push("e.host = ? COLLATE NOCASE".into());
                } else {
                    let marks = vec!["?"; also.len() + 1].join(", ");
                    alts.push(format!("e.host COLLATE NOCASE IN ({marks})"));
                }
                params.push(Value::Text(host.clone()));
                for h in also {
                    params.push(Value::Text(h.clone()));
                }
            }
            for p in self.host_patterns.iter().take(MAX_ALSO_HOSTS) {
                // `LIKE` folds ASCII case, as the host's NOCASE does.
                alts.push("e.host LIKE ? ESCAPE '\\'".into());
                params.push(Value::Text(p.clone()));
            }
            conds.push(if alts.len() == 1 {
                alts.swap_remove(0)
            } else {
                format!("({})", alts.join(" OR "))
            });
        }
        if let Some(scheme) = self.scheme {
            conds.push("e.scheme = ?".into());
            params.push(Value::Text(scheme.as_str().into()));
        }
        if let Some(port) = self.port {
            conds.push("e.port = ?".into());
            params.push(Value::Integer(i64::from(port)));
        }
        if !self.port_ranges.is_empty() {
            let alts: Vec<&str> = self
                .port_ranges
                .iter()
                .map(|r| {
                    params.push(Value::Integer(i64::from(*r.start())));
                    params.push(Value::Integer(i64::from(*r.end())));
                    "e.port BETWEEN ? AND ?"
                })
                .collect();
            conds.push(format!("({})", alts.join(" OR ")));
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
            if self.also_methods.is_empty() {
                conds.push("e.method = ?".into());
            } else {
                conds.push(format!(
                    "e.method IN ({})",
                    placeholders(self.also_methods.len() + 1)
                ));
            }
            params.push(Value::Text(method.clone()));
            params.extend(self.also_methods.iter().map(|m| Value::Text(m.clone())));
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
        self.hide.push_cond(conds, params);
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
        if !self.highlights.is_empty() {
            conds.push(format!(
                "e.highlight IN ({})",
                placeholders(self.highlights.len())
            ));
            params.extend(
                self.highlights
                    .iter()
                    .map(|h| Value::Text(h.as_str().into())),
            );
        }
        if let Some(on) = self.marked {
            let sql = if on { MARKED } else { "e.highlight IS NULL" };
            conds.push(sql.into());
        }
        if let Some(on) = self.noted {
            conds.push(format!("{NOTED} = {}", u8::from(on)));
        }
        if !self.tags.is_empty() {
            let mut alts: Vec<&str> = Vec::new();
            for tag in &self.tags {
                if tag.contains('*') {
                    alts.push("t.name LIKE ? ESCAPE '\\'");
                    params.push(Value::Text(super::filter_lang::lower::like_pattern(tag)));
                } else {
                    alts.push("t.name = ?");
                    params.push(Value::Text(tag.clone()));
                }
            }
            // Uncorrelated: worked out once per statement, so a page over
            // 100 000 rows costs one membership test a row.
            conds.push(format!(
                "e.id IN (SELECT x.entry_id FROM tags t JOIN entry_tags x ON x.tag_id = t.id \
                 WHERE {})",
                alts.join(" OR ")
            ));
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
        if let Some(since) = self.since {
            // Uses `entries_started`. Taken when the statement is built, so
            // a kept query slides with the clock on every refresh.
            let from = SystemTime::now()
                .checked_sub(since)
                .unwrap_or(SystemTime::UNIX_EPOCH);
            conds.push("e.started_us >= ?".into());
            params.push(Value::Integer(super::store::to_micros(from)));
        }
        for req in &self.require {
            let mut sub = Vec::new();
            let mut sub_params = Vec::new();
            req.push_filter(None, false, &mut sub, &mut sub_params);
            if !sub.is_empty() {
                conds.push(format!("({})", sub.join(" AND ")));
                params.extend(sub_params);
            }
        }
        for ex in &self.exclude {
            let mut sub = Vec::new();
            let mut sub_params = Vec::new();
            ex.push_filter(None, false, &mut sub, &mut sub_params);
            if sub.is_empty() {
                continue;
            }
            // `IS NOT 1`: a row the inner test cannot decide (no status,
            // no MIME kind) is not left out: `-status:404` keeps rows
            // without a response.
            conds.push(format!("(({}) IS NOT 1)", sub.join(" AND ")));
            params.extend(sub_params);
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
pub(super) fn fts_phrase(text: &str) -> String {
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
