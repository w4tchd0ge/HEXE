//! The Map's entries as a flat list, for "Remove…" (playtest J2): every
//! path a request reached or a tool found, with the status codes it
//! answered, so a rule (everything, the view's filter, status codes, a
//! text or a regular expression over the path) can be counted before
//! anything is removed.
//!
//! An [`EntryIndex`] is built off the async threads in one bounded pass
//! over the history (paged, like [`crate::sitemap::build`]) and the
//! discovered URLs; rows the user already removed from the Map are left
//! out, so the totals are the Map's. Matching is linear in the entries:
//! the regular expressions are the `regex` crate's (no backtracking), the
//! pattern and its program are capped.
//!
//! An entry is one `(host, port, path)`: the same path under two names of
//! one host counts twice, where the Map draws one merged row.

use std::collections::HashMap;
use std::ops::RangeInclusive;

use crate::assets::removed::{host_key, path_key};
use crate::assets::{AssetStore, RemoveTarget, RemovedSet};
use crate::history::{HistoryCursor, HistoryOutcome, HistoryQuery, HistoryStore, SortColumn};
use crate::net::Scheme;
use crate::sitemap::{Origin, ScopeView, BUILD_PAGE, STATIC_KINDS};

/// Most entries an index holds.
pub const MAX_ENTRIES: usize = 200_000;
/// Most status codes kept per entry.
pub const MAX_CODES: usize = 8;
/// Longest pattern or text a rule takes (bytes).
pub const MAX_PATTERN: usize = 512;
/// Size cap of a compiled pattern (bytes).
const REGEX_SIZE: usize = 1 << 20;

/// One path of the Map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The host, as the rules key it ([`host_key`]).
    pub host: String,
    /// The port.
    pub port: u16,
    /// The scheme of its newest request (or of the found URL).
    pub scheme: Scheme,
    /// The path as the site map spells it (`""` is `/`).
    pub path: String,
    /// The status codes it answered or a tool recorded (sorted, unique, at
    /// most [`MAX_CODES`]).
    pub codes: Vec<u16>,
    /// More codes were seen than are kept.
    pub codes_capped: bool,
    /// Requests that reached it.
    pub requests: u32,
    /// Of those, how many answered `404`.
    pub not_found: u32,
    /// Of those, how many answered a static asset.
    pub static_rows: u32,
    /// A tool found it (a discovered URL is stored for it).
    pub discovered: bool,
}

impl Entry {
    /// The path as shown and matched: `/` for the root.
    pub fn shown_path(&self) -> &str {
        if self.path.is_empty() {
            "/"
        } else {
            &self.path
        }
    }

    fn add_code(&mut self, code: u16) {
        match self.codes.binary_search(&code) {
            Ok(_) => {}
            Err(_) if self.codes.len() >= MAX_CODES => self.codes_capped = true,
            Err(at) => self.codes.insert(at, code),
        }
    }
}

/// The Map's entries. See the [module docs](self).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EntryIndex {
    /// The entries, in the order they were first seen.
    pub entries: Vec<Entry>,
    /// The newest history id read (0 without history).
    pub last_id: i64,
    /// More entries existed than [`MAX_ENTRIES`].
    pub capped: bool,
}

/// A removal rule as typed (what the UI sends; compiled by
/// [`EntrySpec::compile`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntrySpec {
    /// Everything on the Map: every entry, host and service.
    Everything,
    /// The entries the Map's filter shows.
    View {
        /// The filter text (every word must be in the host or the path).
        text: String,
        /// Only entries in scope.
        in_scope: bool,
        /// Not the entries whose every request answered 404.
        hide_404: bool,
        /// Not the entries whose every response is a static asset.
        hide_static: bool,
    },
    /// Status codes: `404`, `403 404`, `500-599`, `4xx`, comma or space
    /// separated.
    Status(String),
    /// A text in the path (case-insensitive).
    Text(String),
    /// A regular expression over the path.
    Regex(String),
}

/// A compiled rule.
#[derive(Debug, Clone)]
pub enum EntryRule {
    /// Every entry.
    Everything,
    /// The view's filter.
    View {
        /// Lower-cased words.
        words: Vec<String>,
        /// Only entries in scope.
        in_scope: bool,
        /// Not all-404 entries.
        hide_404: bool,
        /// Not all-static entries.
        hide_static: bool,
    },
    /// Every code the entry has is in one of these ranges.
    Status(Vec<RangeInclusive<u16>>),
    /// The lower-cased text.
    Text(String),
    /// The pattern.
    Regex(regex::Regex),
}

impl EntrySpec {
    /// The rule, or why it cannot be one (short, for an inline error).
    pub fn compile(&self) -> Result<EntryRule, String> {
        match self {
            Self::Everything => Ok(EntryRule::Everything),
            Self::View {
                text,
                in_scope,
                hide_404,
                hide_static,
            } => Ok(EntryRule::View {
                words: text.split_whitespace().map(str::to_lowercase).collect(),
                in_scope: *in_scope,
                hide_404: *hide_404,
                hide_static: *hide_static,
            }),
            Self::Status(s) => parse_status(s).map(EntryRule::Status),
            Self::Text(t) => {
                if t.is_empty() {
                    return Err("type a text".to_owned());
                }
                if t.len() > MAX_PATTERN {
                    return Err(format!("longer than {MAX_PATTERN} bytes"));
                }
                Ok(EntryRule::Text(t.to_lowercase()))
            }
            Self::Regex(p) => {
                if p.is_empty() {
                    return Err("type a pattern".to_owned());
                }
                if p.len() > MAX_PATTERN {
                    return Err(format!("longer than {MAX_PATTERN} bytes"));
                }
                regex::RegexBuilder::new(p)
                    .size_limit(REGEX_SIZE)
                    .dfa_size_limit(REGEX_SIZE)
                    .build()
                    .map(EntryRule::Regex)
                    .map_err(|e| regex_reason(p, &e))
            }
        }
    }
}

/// A pattern error in one line: `unclosed group at 3`.
fn regex_reason(pattern: &str, e: &regex::Error) -> String {
    if let regex::Error::CompiledTooBig(_) = e {
        return "the pattern is too large".to_owned();
    }
    match regex_syntax::Parser::new().parse(pattern) {
        Err(regex_syntax::Error::Parse(p)) => {
            format!("{} at {}", p.kind(), p.span().start.offset)
        }
        Err(regex_syntax::Error::Translate(t)) => {
            format!("{} at {}", t.kind(), t.span().start.offset)
        }
        _ => "not a valid pattern".to_owned(),
    }
}

/// Status codes as typed: `404`, `500-599`, `4xx`, separated by commas or
/// spaces.
pub fn parse_status(s: &str) -> Result<Vec<RangeInclusive<u16>>, String> {
    let mut out = Vec::new();
    for part in s.split([',', ' ']).filter(|p| !p.is_empty()) {
        if part.len() > 16 {
            return Err("not a status code".to_owned());
        }
        let code = |t: &str| -> Result<u16, String> {
            match t.parse::<u16>() {
                Ok(c @ 100..=599) => Ok(c),
                _ => Err(format!(
                    "{} is not a status code (100 to 599)",
                    t.escape_default()
                )),
            }
        };
        let lower = part.to_ascii_lowercase();
        let range = if let Some(class) = lower.strip_suffix("xx") {
            match class.parse::<u16>() {
                Ok(c @ 1..=5) => c * 100..=c * 100 + 99,
                _ => return Err(format!("{} is not a status class", part.escape_default())),
            }
        } else if let Some((a, b)) = part.split_once('-') {
            let (a, b) = (code(a)?, code(b)?);
            if a > b {
                return Err(format!("{a}-{b} runs backwards"));
            }
            a..=b
        } else {
            let c = code(part)?;
            c..=c
        };
        out.push(range);
        if out.len() > 32 {
            return Err("too many codes".to_owned());
        }
    }
    if out.is_empty() {
        return Err("type a status code, like 404 or 500-599".to_owned());
    }
    Ok(out)
}

impl EntryRule {
    /// Whether `e` falls under the rule (`scope` for the view's `in
    /// scope`).
    pub fn matches(&self, e: &Entry, scope: &ScopeView) -> bool {
        match self {
            Self::Everything => true,
            Self::View {
                words,
                in_scope,
                hide_404,
                hide_static,
            } => {
                if *hide_404 && e.requests > 0 && e.not_found == e.requests {
                    return false;
                }
                if *hide_static && e.requests > 0 && e.static_rows == e.requests {
                    return false;
                }
                if *in_scope
                    && !scope.is_unconstrained()
                    && !scope.in_scope(&Origin::new(e.scheme, &e.host, e.port), &e.path)
                {
                    return false;
                }
                if words.is_empty() {
                    return true;
                }
                let hay = format!("{} {}", e.host, e.shown_path().to_lowercase());
                words.iter().all(|w| hay.contains(w.as_str()))
            }
            // An entry that answered 200 once is no "404 entry": every
            // code it has must be named. One with no answer never matches.
            Self::Status(ranges) => {
                !e.codes.is_empty()
                    && !e.codes_capped
                    && e.codes.iter().all(|c| ranges.iter().any(|r| r.contains(c)))
            }
            Self::Text(t) => e.shown_path().to_lowercase().contains(t.as_str()),
            Self::Regex(re) => re.is_match(e.shown_path()),
        }
    }
}

impl EntryIndex {
    /// The entries `rule` names, as indexes.
    pub fn matching(&self, rule: &EntryRule, scope: &ScopeView) -> Vec<usize> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| rule.matches(e, scope))
            .map(|(i, _)| i)
            .collect()
    }

    /// How many entries `rule` names.
    pub fn count(&self, rule: &EntryRule, scope: &ScopeView) -> usize {
        self.entries
            .iter()
            .filter(|e| rule.matches(e, scope))
            .count()
    }

    /// What removing the entries `which` asks of the store (each path
    /// alone, not what is below it).
    pub fn targets(&self, which: &[usize]) -> Vec<RemoveTarget> {
        which
            .iter()
            .filter_map(|i| self.entries.get(*i))
            .map(|e| RemoveTarget::Path {
                names: vec![e.host.clone()],
                port: e.port,
                path: e.path.clone(),
                subtree: false,
            })
            .collect()
    }
}

/// Collects entries by `(host, port, path)`.
#[derive(Default)]
struct Collector {
    at: HashMap<(String, u16, String), usize>,
    out: EntryIndex,
}

impl Collector {
    fn entry(&mut self, host: &str, port: u16, scheme: Scheme, path: &str) -> Option<&mut Entry> {
        let key = (host_key(host), port, path.to_owned());
        let i = match self.at.get(&key) {
            Some(i) => *i,
            None => {
                if self.out.entries.len() >= MAX_ENTRIES {
                    self.out.capped = true;
                    return None;
                }
                let i = self.out.entries.len();
                self.out.entries.push(Entry {
                    host: key.0.clone(),
                    port,
                    scheme,
                    path: key.2.clone(),
                    codes: Vec::new(),
                    codes_capped: false,
                    requests: 0,
                    not_found: 0,
                    static_rows: 0,
                    discovered: false,
                });
                self.at.insert(key, i);
                i
            }
        };
        self.out.entries.get_mut(i)
    }
}

/// Builds the index: every history row `removed` does not hide, then the
/// discovered URLs. A store that is missing gives nothing for its part.
pub async fn build_entries(
    history: Option<&HistoryStore>,
    assets: Option<&AssetStore>,
    removed: std::sync::Arc<RemovedSet>,
) -> Result<EntryIndex, String> {
    let mut c = Collector::default();
    if let Some(store) = history {
        let mut after: Option<HistoryCursor> = None;
        loop {
            let query = HistoryQuery {
                after: after.clone(),
                limit: BUILD_PAGE,
                ..HistoryQuery::default()
            };
            let rows = store.query(query).await.map_err(|e| e.to_string())?;
            let Some(last) = rows.last() else {
                break;
            };
            after = Some(HistoryCursor::after(last, SortColumn::Id));
            let more = rows.len() >= BUILD_PAGE as usize;
            let rm = std::sync::Arc::clone(&removed);
            c = tokio::task::spawn_blocking(move || {
                for s in &rows {
                    c.out.last_id = c.out.last_id.max(s.id.0);
                    let path = path_key(&s.url);
                    if rm.hides(&s.host, s.port, path, s.id.0) {
                        continue;
                    }
                    let Some(e) = c.entry(&s.host, s.port, s.scheme, path) else {
                        continue;
                    };
                    e.scheme = s.scheme;
                    e.requests = e.requests.saturating_add(1);
                    if s.outcome == HistoryOutcome::Pending {
                        continue;
                    }
                    if let Some(code) = s.status {
                        e.add_code(code);
                    }
                    if s.status == Some(404) {
                        e.not_found = e.not_found.saturating_add(1);
                    }
                    if s.mime.is_some_and(|m| STATIC_KINDS.contains(&m)) {
                        e.static_rows = e.static_rows.saturating_add(1);
                    }
                }
                c
            })
            .await
            .map_err(|e| e.to_string())?;
            if !more {
                break;
            }
        }
    }
    if let Some(a) = assets {
        let (nodes, more) = a
            .discovered_nodes(super::MAX_DISCOVERED)
            .await
            .map_err(|e| e.to_string())?;
        c.out.capped |= more;
        for d in nodes {
            let Some(e) = c.entry(&d.origin.host, d.origin.port, d.origin.scheme, &d.path) else {
                continue;
            };
            e.discovered = true;
            // A request's own answers say more than the tool's record.
            if e.requests == 0 {
                if let Some(code) = d.status {
                    e.add_code(code);
                }
            }
        }
    }
    Ok(c.out)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)] // test code: failures should be loud
    use std::sync::Arc;

    use super::*;
    use crate::history::{NewEntry, StoreOptions, ToolSource};
    use crate::http::HttpMessage;
    use crate::net::Target;
    use crate::scope::{Scope, ScopeRule};

    fn row(host: &str, path: &str, status: u16, ctype: &str) -> NewEntry {
        let req = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n");
        let resp = format!("HTTP/1.1 {status} X\r\nContent-Type: {ctype}\r\n\r\nx");
        NewEntry::new(
            ToolSource::Proxy,
            Target::new(Scheme::Https, host, 443),
            HttpMessage::request(req.into_bytes()),
            Some(HttpMessage::response(resp.into_bytes())),
        )
    }

    async fn index(removed: RemovedSet) -> EntryIndex {
        let h = HistoryStore::open_in_memory(StoreOptions::default())
            .await
            .unwrap();
        h.insert(vec![
            row("shop.test", "/", 200, "text/html"),
            row("shop.test", "/login?next=1", 302, "text/html"),
            row("shop.test", "/missing", 404, "text/html"),
            row("shop.test", "/missing", 404, "text/html"),
            row("shop.test", "/flaky", 404, "text/html"),
            row("shop.test", "/flaky", 200, "text/html"),
            row("shop.test", "/static/app.js", 200, "application/javascript"),
            row("CDN.test", "/x.png", 200, "image/png"),
            row("shop.test", "/api/v1/users/42", 500, "application/json"),
        ])
        .await
        .unwrap();
        build_entries(Some(&h), None, Arc::new(removed))
            .await
            .unwrap()
    }

    fn everything() -> ScopeView {
        ScopeView::new(Arc::new(Scope::default()), true)
    }

    fn paths(ix: &EntryIndex, spec: EntrySpec) -> Vec<String> {
        let rule = spec.compile().unwrap();
        ix.matching(&rule, &everything())
            .into_iter()
            .map(|i| ix.entries[i].shown_path().to_owned())
            .collect()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_index_has_one_entry_per_path_with_its_codes() {
        let ix = index(RemovedSet::default()).await;
        assert_eq!(ix.entries.len(), 7);
        assert_eq!(ix.last_id, 9);
        assert!(!ix.capped);
        let flaky = ix.entries.iter().find(|e| e.path == "/flaky").unwrap();
        assert_eq!(flaky.codes, [200, 404]);
        assert_eq!((flaky.requests, flaky.not_found), (2, 1));
        let root = ix.entries.iter().find(|e| e.path.is_empty()).unwrap();
        assert_eq!(root.shown_path(), "/");
        // The query is no part of the path; the host is keyed lower-case.
        assert!(ix.entries.iter().any(|e| e.path == "/login"));
        assert!(ix.entries.iter().any(|e| e.host == "cdn.test"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn rules_name_entries_by_status_text_regex_and_view() {
        let ix = index(RemovedSet::default()).await;
        assert_eq!(paths(&ix, EntrySpec::Everything).len(), 7);
        // Every code of the entry must be named: /flaky also answered 200.
        assert_eq!(paths(&ix, EntrySpec::Status("404".into())), ["/missing"]);
        assert_eq!(
            paths(&ix, EntrySpec::Status("404, 200".into())).len(),
            5,
            "everything but the 302 and the 500"
        );
        assert_eq!(
            paths(&ix, EntrySpec::Status("5xx 300-399".into())),
            ["/login", "/api/v1/users/42"]
        );
        assert_eq!(
            paths(&ix, EntrySpec::Text("API/".into())),
            ["/api/v1/users/42"]
        );
        assert_eq!(
            paths(&ix, EntrySpec::Regex(r"\.(js|png)$".into())),
            ["/static/app.js", "/x.png"]
        );
        assert_eq!(paths(&ix, EntrySpec::Regex("^/$".into())), ["/"]);
        // The view: words over host and path, the chips as the Map reads
        // them.
        let view = |text: &str, hide_404, hide_static| EntrySpec::View {
            text: text.into(),
            in_scope: false,
            hide_404,
            hide_static,
        };
        assert_eq!(paths(&ix, view("cdn", false, false)), ["/x.png"]);
        assert_eq!(paths(&ix, view("", true, true)).len(), 4);
        assert!(!paths(&ix, view("", true, false)).contains(&"/missing".to_owned()));
        assert!(paths(&ix, view("", true, false)).contains(&"/flaky".to_owned()));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_view_rule_reads_the_scope() {
        let ix = index(RemovedSet::default()).await;
        let scope = ScopeView::new(
            Arc::new(Scope::new().include(ScopeRule::host("cdn.test").unwrap())),
            true,
        );
        let rule = EntrySpec::View {
            text: String::new(),
            in_scope: true,
            hide_404: false,
            hide_static: false,
        }
        .compile()
        .unwrap();
        assert_eq!(ix.count(&rule, &scope), 1);
        assert_eq!(ix.count(&rule, &everything()), 7);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn removed_rows_are_not_entries_and_targets_name_single_paths() {
        let mut removed = RemovedSet::default();
        removed.add(crate::assets::RemovedRule {
            host: Some("shop.test".into()),
            port: Some(443),
            path: Some("/missing".into()),
            subtree: false,
            cut: 100,
        });
        let ix = index(removed).await;
        assert_eq!(ix.entries.len(), 6);
        assert_eq!(ix.last_id, 9, "the hidden rows were still read");
        let rule = EntrySpec::Text("flaky".into()).compile().unwrap();
        let hit = ix.matching(&rule, &everything());
        assert_eq!(
            ix.targets(&hit),
            [RemoveTarget::Path {
                names: vec!["shop.test".into()],
                port: 443,
                path: "/flaky".into(),
                subtree: false,
            }]
        );
    }

    #[test]
    fn bad_rules_say_why_in_one_line() {
        let err = |s: EntrySpec| s.compile().map(|_| ()).unwrap_err();
        assert_eq!(err(EntrySpec::Regex("(a".into())), "unclosed group at 0");
        assert_eq!(err(EntrySpec::Regex(String::new())), "type a pattern");
        assert_eq!(err(EntrySpec::Text(String::new())), "type a text");
        assert_eq!(
            err(EntrySpec::Status("abc".into())),
            "abc is not a status code (100 to 599)"
        );
        assert_eq!(
            err(EntrySpec::Status("700".into())),
            "700 is not a status code (100 to 599)"
        );
        assert_eq!(
            err(EntrySpec::Status("500-400".into())),
            "500-400 runs backwards"
        );
        assert_eq!(
            err(EntrySpec::Status("9xx".into())),
            "9xx is not a status class"
        );
        assert_eq!(
            err(EntrySpec::Status(" , ".into())),
            "type a status code, like 404 or 500-599"
        );
        let long = "a".repeat(MAX_PATTERN + 1);
        assert_eq!(err(EntrySpec::Regex(long)), "longer than 512 bytes");
        // A pattern that would compile to a huge program is refused, not run.
        assert_eq!(
            err(EntrySpec::Regex(r"(\w{1,200}){1,200}".into())),
            "the pattern is too large"
        );
        // A hostile status token is echoed escaped.
        assert!(err(EntrySpec::Status("\u{1b}[31m".into())).starts_with("\\u{1b}"));
    }

    #[test]
    fn status_codes_parse_as_typed() {
        assert_eq!(parse_status("404").unwrap().first(), Some(&(404..=404)));
        assert_eq!(parse_status("4XX,500-502").unwrap(), [400..=499, 500..=502]);
    }
}
