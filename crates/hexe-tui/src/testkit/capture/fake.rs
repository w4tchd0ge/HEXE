//! In-memory data for captures: a history that answers the Proxy table's
//! queries from a row list, and the demo-shop rows and exchanges it holds
//! (loopback `127.0.0.1:9000`, the tutorial's example shop; nothing is
//! ever sent).

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant, UNIX_EPOCH};

use hexe_core::history::facets::FacetBuilder;
use hexe_core::history::{
    CursorKey, EntryTimings, Highlight, HistoryCursor, HistoryId, HistoryOutcome, HistoryQuery,
    HistoryRecord, HistorySummary, HistoryTally, MimeKind, SortColumn, SortDir, ToolSource,
};
use hexe_core::http::HttpMessage;
use hexe_core::net::Scheme;

use crate::action::Action;
use crate::engine::notice::Snapshot;
use crate::engine::{EngineNotice, RequestId};
use crate::hit::HitMap;
use crate::keymap::chord::Key;
use crate::keymap::{KeyChord, Mods};
use crate::tools::proxy::actions::HistoryAction;
use crate::tools::proxy::{HistoryApi, Proxy};
use crate::tools::Lifecycle as _;
use crate::tools::{ToolCx, ToolId, ToolView};

/// The config of a start with no files: the built-in defaults.
pub fn default_config() -> Arc<crate::config::Config> {
    match crate::config::from_sources(
        std::path::Path::new("/nonexistent/hexe-capture"),
        &crate::config::Sources::default(),
    ) {
        Ok(c) => Arc::new(c),
        Err(e) => panic!("the built-in defaults load: {e}"),
    }
}

/// 2026-11-18 13:40:00 UTC: every row starts from here.
pub const AT: u64 = 1_795_009_200;

#[derive(Debug, Clone)]
enum Call {
    Query(RequestId, HistoryQuery, Option<HistoryCursor>),
    Count(RequestId, HistoryQuery, Option<HistoryCursor>),
    Load(RequestId, HistoryId),
    Facets(RequestId, HistoryQuery),
}

/// A history store in memory: records calls, [`History::serve`] answers.
#[derive(Debug, Default)]
pub struct History {
    rows: Vec<HistorySummary>,
    bodies: HashMap<i64, (Vec<u8>, Option<Vec<u8>>)>,
    next: RefCell<RequestId>,
    calls: RefCell<Vec<Call>>,
    /// A frame that drew the lens list: [`Self::proxy`] lays a new
    /// Proxy out with it, so it wants (and gets) facets.
    layout: RefCell<Option<HitMap>>,
}

impl History {
    /// A history holding `rows`; records come from [`exchange_for`]
    /// unless [`Self::body`] sets them.
    pub fn new(rows: Vec<HistorySummary>) -> Self {
        Self {
            rows,
            ..Self::default()
        }
    }

    /// Sets the raw request and response of row `id`.
    pub fn body(mut self, id: i64, req: Vec<u8>, resp: Option<Vec<u8>>) -> Self {
        self.bodies.insert(id, (req, resp));
        self
    }

    /// Rows held.
    pub fn len(&self) -> u64 {
        self.rows.len() as u64
    }

    /// True when no rows are held.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    fn id(&self) -> RequestId {
        let mut n = self.next.borrow_mut();
        *n += 1;
        *n
    }

    fn matching(&self, q: &HistoryQuery) -> Vec<&HistorySummary> {
        let mut v: Vec<&HistorySummary> = self
            .rows
            .iter()
            .filter(|r| q.text.as_deref().is_none_or(|t| r.url.contains(t)))
            .filter(|r| q.tags.is_empty() || q.tags.iter().any(|t| r.tags.contains(t)))
            // Playtest B8: the hide list, by the store's own rule.
            .filter(|r| !q.hide.hides(r))
            .filter(|r| {
                q.status.is_empty()
                    || r.status
                        .is_some_and(|s| q.status.iter().any(|x| x.contains(&s)))
            })
            .collect();
        if q.sort.0 == SortColumn::Status {
            v.sort_by_key(|r| (r.status.map_or(-1, i32::from), r.id));
        }
        if q.sort.1 == SortDir::Desc {
            v.reverse();
        }
        v
    }

    fn key(r: &HistorySummary, q: &HistoryQuery) -> (i64, i64) {
        match q.sort.0 {
            SortColumn::Status => (r.status.map_or(-1, i64::from), r.id.0),
            _ => (r.id.0, r.id.0),
        }
    }

    fn page(&self, q: &HistoryQuery) -> Vec<HistorySummary> {
        let after = q.after.as_ref().map(|c| match (q.sort.0, &c.key) {
            (SortColumn::Status, CursorKey::Int(k)) => (*k, c.id.0),
            _ => (c.id.0, c.id.0),
        });
        let asc = q.sort.1 == SortDir::Asc;
        self.matching(q)
            .into_iter()
            .filter(|r| {
                after.is_none_or(|a| {
                    let k = Self::key(r, q);
                    if asc {
                        k > a
                    } else {
                        k < a
                    }
                })
            })
            .skip(q.offset as usize)
            .take(q.limit as usize)
            .cloned()
            .collect()
    }

    fn tally(&self, q: &HistoryQuery, at: Option<&HistoryCursor>) -> HistoryTally {
        let m = self.matching(q);
        HistoryTally {
            matched: m.len() as u64,
            total: self.rows.len() as u64,
            last_id: self.rows.iter().map(|r| r.id).max(),
            position: at.and_then(|c| m.iter().position(|r| r.id == c.id).map(|p| p as u64)),
        }
    }

    fn record(&self, s: &HistorySummary) -> HistoryRecord {
        let (req, resp) = match self.bodies.get(&s.id.0) {
            Some((q, r)) => (q.clone(), r.clone()),
            None => exchange_for(s),
        };
        HistoryRecord {
            summary: s.clone(),
            request: HttpMessage::request(req),
            response: resp.map(HttpMessage::response),
            request_original: None,
        }
    }

    /// Answers every outstanding call on `p` (repeatedly: answers ask
    /// for more).
    pub fn serve(&self, p: &mut Proxy) {
        for _ in 0..20 {
            let calls = std::mem::take(&mut *self.calls.borrow_mut());
            if calls.is_empty() {
                break;
            }
            for c in calls {
                let n = match c {
                    Call::Count(id, q, at) => EngineNotice::HistoryCount {
                        request: id,
                        result: Ok(self.tally(&q, at.as_ref())),
                    },
                    Call::Query(id, q, at) => EngineNotice::HistoryPage {
                        request: id,
                        result: Ok(self.page(&q)),
                        tally: Some(self.tally(&q, at.as_ref())),
                    },
                    Call::Load(id, hid) => EngineNotice::HistoryRecord {
                        request: id,
                        result: Ok(self
                            .rows
                            .iter()
                            .find(|r| r.id == hid)
                            .map(|s| Box::new(self.record(s)))),
                    },
                    Call::Facets(id, q) => {
                        let mut b = FacetBuilder::new();
                        let mut tags = std::collections::BTreeMap::new();
                        for r in self.matching(&q) {
                            b.push_summary(r);
                            for t in &r.tags {
                                *tags.entry(t.clone()).or_insert(0) += 1;
                            }
                        }
                        let last = self.rows.iter().map(|r| r.id).max();
                        let mut facets = b.finish(true, last);
                        facets.counts.set_tags(tags);
                        EngineNotice::HistoryFacets {
                            request: id,
                            result: Ok(Arc::new(facets)),
                        }
                    }
                };
                p.on_notice(&n, Some(self), Instant::now());
            }
        }
    }

    /// Remembers a frame that drew the lens list (see [`Self::proxy`]).
    pub fn set_layout(&self, hits: HitMap) {
        *self.layout.borrow_mut() = Some(hits);
    }

    /// A Proxy showing the rows (count, first window and facets answered).
    /// After [`Self::set_layout`] the Proxy is laid out with that frame
    /// first and its window queried again, so the facets the lens list
    /// asks for are answered too, as the engine would.
    pub fn proxy(&self) -> Proxy {
        let mut p = Proxy::default();
        // As the app builds it: every tool is handed the config in effect
        // (here the built-in defaults, no file). A Proxy that never saw
        // one has no hide list, which no real start has (playtest B8: the
        // captures showed 20 of 20 rows and no `assets` chip that way).
        p.config_applied(&default_config(), &mut ToolCx::default());
        let laid_out = self.layout.borrow().clone();
        if let Some(hits) = &laid_out {
            p.on_layout(hits, ToolId::Proxy.tab());
        }
        p.on_notice(
            &EngineNotice::Resync(Snapshot {
                history: self.rows.len() as u64,
                ..Snapshot::default()
            }),
            Some(self),
            Instant::now(),
        );
        self.serve(&mut p);
        if laid_out.is_some() {
            // A re-sort and back requeries, which reads the facets.
            self.act(&mut p, Action::History(HistoryAction::ToggleSortDir));
            self.act(&mut p, Action::History(HistoryAction::ToggleSortDir));
        }
        p
    }

    /// Runs `action` on `p` against this history and answers what it
    /// asked.
    pub fn act(&self, p: &mut Proxy, action: Action) {
        let mut cx = ToolCx::default();
        p.handle_with(&action, Some(self), &mut cx);
        let _ = cx.take_requests();
        self.serve(p);
    }

    /// Types `text` into whatever input of `p` has the keys.
    pub fn type_text(&self, p: &mut Proxy, text: &str) {
        for c in text.chars() {
            self.act(p, Action::Key(KeyChord::new(Mods::NONE, Key::Char(c))));
        }
    }

    /// Presses Enter on `p`.
    pub fn enter(&self, p: &mut Proxy) {
        self.act(p, Action::Key(KeyChord::new(Mods::NONE, Key::Enter)));
    }

    /// Selects the `n`th oldest row (0-based: the row with id `n + 1` of
    /// an unfiltered list). The Proxy lists newest first (playtest B3), so
    /// that is the `n`th row from the bottom; counting by age keeps every
    /// scenario on the row it was written for.
    pub fn select(&self, p: &mut Proxy, n: usize) {
        self.act(p, Action::ScrollBottom);
        // By id, not by steps: the hide list (playtest B8) leaves rows
        // out, and a scenario stays on the row it was written for. A row
        // the list hides ends on the nearest older one shown.
        let want = self.rows.get(n).map(|r| r.id.0);
        for _ in 0..n {
            let at = crate::tools::tutorial_facts_of(p)
                .selection
                .and_then(|s| s.id)
                .and_then(|id| i64::try_from(id).ok());
            if at >= want {
                break;
            }
            self.act(p, Action::ScrollUp);
        }
    }
}

impl HistoryApi for History {
    fn query(&self, query: HistoryQuery, at: Option<HistoryCursor>) -> RequestId {
        let id = self.id();
        self.calls.borrow_mut().push(Call::Query(id, query, at));
        id
    }
    fn count(&self, query: HistoryQuery, at: Option<HistoryCursor>) -> RequestId {
        let id = self.id();
        self.calls.borrow_mut().push(Call::Count(id, query, at));
        id
    }
    fn load(&self, hid: HistoryId) -> RequestId {
        let id = self.id();
        self.calls.borrow_mut().push(Call::Load(id, hid));
        id
    }
    fn set_highlight(&self, _id: HistoryId, _h: Option<Highlight>) {}
    fn delete(&self, _ids: Vec<HistoryId>) {}
    fn facets(&self, _slot: u64, query: HistoryQuery) -> Option<RequestId> {
        let id = self.id();
        self.calls.borrow_mut().push(Call::Facets(id, query));
        Some(id)
    }
}

/// A row to the demo shop at `127.0.0.1:9000`.
pub fn row(
    id: i64,
    method: &str,
    url: &str,
    status: Option<u16>,
    len: u64,
    mime: MimeKind,
) -> HistorySummary {
    let started = UNIX_EPOCH + Duration::from_secs(AT + id as u64 * 7);
    HistorySummary {
        id: HistoryId(id),
        source: ToolSource::Proxy,
        exchange_id: Some(id as u64),
        started,
        completed: Some(started + Duration::from_millis(12)),
        timings: EntryTimings {
            total: Some(Duration::from_millis(3 + (id as u64 * 13) % 90)),
            ..EntryTimings::default()
        },
        client_addr: None,
        scheme: Scheme::Http,
        host: "127.0.0.1".into(),
        port: 9000,
        method: method.into(),
        url: url.into(),
        http_version: Some("HTTP/1.1".into()),
        status,
        request_len: 180 + url.len() as u64,
        response_len: status.map(|_| len),
        mime: status.map(|_| mime),
        media_type: None,
        title: None,
        has_params: url.contains('?'),
        tls: false,
        outcome: if status.is_some() {
            HistoryOutcome::Completed
        } else {
            HistoryOutcome::Failed
        },
        error: status.is_none().then(|| "connection refused".to_owned()),
        request_truncated: false,
        response_truncated: false,
        oversize: false,
        comment: None,
        highlight: None,
        uuid: None,
        parent_id: None,
        origin_ref: None,
        session_id: None,
        listener_port: None,
        rewritten_by: None,
        wire: Default::default(),
        tags: Vec::new(),
    }
}

/// The demo shop session: twenty requests a browser makes through the
/// tutorial's example shop.
pub fn shop_rows() -> Vec<HistorySummary> {
    use MimeKind::*;
    let data: [(&str, &str, u16, u64, MimeKind); 20] = [
        ("GET", "/", 200, 481, Html),
        ("GET", "/static/app.js", 200, 3784, Script),
        ("GET", "/static/site.css", 200, 3770, Css),
        ("POST", "/login", 302, 217, Empty),
        ("GET", "/account", 200, 441, Html),
        ("GET", "/search?q=hexe&sort=name&page=1", 200, 2844, Html),
        ("GET", "/api/v1/users/42", 200, 266, Json),
        ("GET", "/api/v1/users/1", 403, 219, Json),
        ("GET", "/api/v1/users/9001", 404, 196, Json),
        ("GET", "/api/v1/orders", 200, 2299, Json),
        ("POST", "/api/v1/cart", 201, 193, Json),
        (
            "GET",
            "/api/v1/export?fmt=csv&from=2026-01-01",
            500,
            264,
            Text,
        ),
        ("GET", "/admin", 401, 216, Html),
        ("GET", "/search?q=%3Cscript%3E&sort=price", 200, 2852, Html),
        ("PUT", "/api/v1/users/42", 200, 266, Json),
        ("DELETE", "/api/v1/users/42", 200, 266, Json),
        ("GET", "/favicon.ico", 404, 182, Html),
        ("GET", "/api/v1/orders", 200, 2299, Json),
        ("GET", "/account", 200, 441, Html),
        ("GET", "/search?q=shoes&sort=name&page=2", 200, 2844, Html),
    ];
    let mut rows: Vec<HistorySummary> = data
        .iter()
        .enumerate()
        .map(|(i, (m, u, s, l, k))| row(i as i64 + 1, m, u, Some(*s), *l, *k))
        .collect();
    if let Some(r) = rows.get_mut(10) {
        r.comment = Some("coupon applied twice?".into());
        r.highlight = Some(Highlight::Yellow);
    }
    if let Some(r) = rows.get_mut(11) {
        r.highlight = Some(Highlight::Red);
    }
    rows
}

/// The request line and headers a browser sends for `s`, and a response
/// matching its status and type.
pub fn exchange_for(s: &HistorySummary) -> (Vec<u8>, Option<Vec<u8>>) {
    let body = match s.method.as_str() {
        "POST" if s.url.contains("cart") => {
            "{\"sku\":\"A-1001\",\"qty\":3,\"coupon\":\"WELCOME10\"}"
        }
        "POST" => "user=alice&password=wonderland",
        "PUT" => "{\"name\":\"Alice\",\"role\":\"user\"}",
        _ => "",
    };
    let ctype = if body.starts_with('{') {
        "application/json"
    } else {
        "application/x-www-form-urlencoded"
    };
    let mut req = format!(
        "{} {} HTTP/1.1\r\nHost: 127.0.0.1:9000\r\nUser-Agent: Mozilla/5.0 (X11; Linux x86_64) Firefox/131.0\r\nAccept: */*\r\nCookie: sid=c0ffee1234\r\n",
        s.method, s.url
    );
    if !body.is_empty() {
        req.push_str(&format!(
            "Content-Type: {ctype}\r\nContent-Length: {}\r\n",
            body.len()
        ));
    }
    req.push_str("\r\n");
    req.push_str(body);
    let resp = s.status.map(|st| {
        let (reason, rtype, rbody) = match (st, s.mime) {
            (200, Some(MimeKind::Json)) => ("OK", "application/json", "{\"id\":42,\"name\":\"Alice\",\"email\":\"alice@shop.test\"}".to_owned()),
            (201, _) => ("Created", "application/json", "{\"ok\": true, \"items\": 3}".to_owned()),
            (200, Some(MimeKind::Script)) => ("OK", "text/javascript", "document.addEventListener('DOMContentLoaded', () => {\n  fetch('/api/v1/orders');\n});\n".to_owned()),
            (200, Some(MimeKind::Css)) => ("OK", "text/css", "body { font-family: sans-serif; }\n".to_owned()),
            (200, _) => ("OK", "text/html; charset=utf-8", "<!doctype html>\n<html><head><title>Demo shop</title></head>\n<body><h1>Demo shop</h1><p>Welcome back, alice.</p></body></html>\n".to_owned()),
            (302, _) => ("Found", "text/html", String::new()),
            (401, _) => ("Unauthorized", "text/html", "<h1>401</h1>".to_owned()),
            (403, _) => ("Forbidden", "application/json", "{\"error\":\"forbidden\"}".to_owned()),
            (404, _) => ("Not Found", "application/json", "{\"error\":\"not found\"}".to_owned()),
            _ => ("Internal Server Error", "text/plain", "Traceback (most recent call last):\n  File \"shop.py\", line 88, in export\nValueError: bad date\n".to_owned()),
        };
        let mut r = format!(
            "HTTP/1.1 {st} {reason}\r\nServer: shopd/2.4\r\nDate: Wed, 18 Nov 2026 13:46:10 GMT\r\nContent-Type: {rtype}\r\nContent-Length: {}\r\n",
            rbody.len()
        );
        if st == 302 {
            r.push_str("Location: /account\r\nSet-Cookie: sid=c0ffee1234; HttpOnly; Path=/\r\n");
        }
        r.push_str("\r\n");
        r.push_str(&rbody);
        r.into_bytes()
    });
    (req.into_bytes(), resp)
}
