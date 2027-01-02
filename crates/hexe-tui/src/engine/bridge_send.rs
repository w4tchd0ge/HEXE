//! Send to HEXE from the browser (BX5, `docs/ux/hexglass.md` §8): the
//! bridge's `history.find`, `traffic.show`, `recast.open` and `ritual.open`.
//!
//! - **`history.find {method, url, started_ms, window_ms ≤ 10000}`** reads
//!   the history for this browser's rows (`Proxy`, the live managed
//!   listener's port) of that method and URL, closest in time first, at most
//!   [`MAX_FOUND`]: `ok {rows: [{history_id, status, started_ms}], total}`.
//!   A URL the listener refuses is `not_recorded` with its `why` (the popup's
//!   `refused · not recorded`); one outside the scope is `out_of_scope`.
//! - **`traffic.show {history_id}`** selects that row in Traffic.
//! - **`replay.open {history_id}`** opens the Replay-as view on that row
//!   (BX9); the user ticks, sends and confirms there.
//! - **`recast.open` / `ritual.open`** take exactly one of `{history_id}`
//!   (the **exact wire bytes** of this browser's row, rule 2), `{link}` (a
//!   GET built by `recast::template`, carrying the session headers of the
//!   newest same-origin in-scope row) or `{form}` (built as the browser
//!   would encode it, `bridge::template`), plus `provenance {page_url}`.
//!   The UI opens a preloaded tab; **nothing is sent** (rule 9).
//!
//! Every path here reads the history and the scope and asks the UI; none
//! sends traffic or changes the scope (the bridge invariant,
//! [`RequestType::sends_to_target`]). Target-written text (URLs, the page,
//! form fields) is bounded here and marked untrusted in [`Provenance`].

use hexe_core::assets::validate;
use hexe_core::bridge::protocol::{ErrorCode, Request};
use hexe_core::bridge::server::{Answer, Failure};
use hexe_core::bridge::template::{
    action_base, encode_with_fresh_boundary, parse_link, with_request, Enctype, FormMethod,
    FormSpec, TemplateBodyError,
};
use hexe_core::history::{
    HistoryId, HistoryQuery, HistoryStore, HistorySummary, SortColumn, SortDir, ToolSource,
};
use hexe_core::http::HttpMessage;
use hexe_core::net::Target;
use hexe_core::recast::template::{build, load_rows, TemplateMode, TemplatePick, UrlSpot};
use hexe_core::scope::{ScopeStatus, UrlParts};
use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};

use super::capture::out_of_scope;
use super::{bad, classify, EngineBridge, OnceReply};
use crate::engine::notice::EngineNotice;

/// Most rows `history.find` returns.
pub const MAX_FOUND: usize = 5;
/// Widest `history.find` window either side of `started_ms` (ms).
pub const MAX_WINDOW_MS: u64 = 10_000;
/// The window when the browser names none (ms).
const DEFAULT_WINDOW_MS: u64 = 5_000;
/// Candidate rows read per page before the time filter.
const SCAN: u32 = 200;
/// Most pages read (`SCAN_PAGES * SCAN` rows at most).
const SCAN_PAGES: u32 = 10;
/// Longest method token taken.
const MAX_METHOD: usize = 16;

/// Which tool a send opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendTool {
    /// A preloaded Recast tab.
    Recast,
    /// A preloaded Ritual tab (no positions).
    Ritual,
}

impl SendTool {
    /// The wire and reply name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Recast => "recast",
            Self::Ritual => "ritual",
        }
    }

    /// The tool's name (`Recast`).
    pub const fn title(self) -> &'static str {
        match self {
            Self::Recast => "Recast",
            Self::Ritual => "Ritual",
        }
    }
}

/// How the request came to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendKind {
    /// The page's (or frame's) own request: wire bytes from history.
    Page(HistoryId),
    /// Built from a link (a GET).
    Link,
    /// Built from a form.
    Form(FormMethod, Enctype),
}

/// Where a browser send came from, for the tab's provenance line and the
/// toast. `request` and `page` are page-derived: untrusted, already capped;
/// escape them when shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provenance {
    /// Page, link or form.
    pub kind: SendKind,
    /// `GET https://shop.example/cart`.
    pub request: String,
    /// The page the user was on, when the browser said.
    pub page: Option<String>,
    /// Session headers a template carried (`Cookie`).
    pub carried: Vec<String>,
    /// File fields whose contents stayed in the browser.
    pub files_left_out: usize,
}

impl Provenance {
    /// `page #12`, `link`, `form (POST multipart)`.
    pub fn what(&self) -> String {
        match self.kind {
            SendKind::Page(id) => format!("page {id}"),
            SendKind::Link => "link".to_owned(),
            SendKind::Form(FormMethod::Get, _) => "form (GET)".to_owned(),
            SendKind::Form(FormMethod::Post, e) => format!("form (POST {})", e.word()),
        }
    }

    /// What HEXE did with it: `wire bytes, not sent`, `built, Cookie carried,
    /// not sent`, `built, 1 file left out, not sent`.
    pub fn how(&self) -> String {
        let mut parts = Vec::new();
        match self.kind {
            SendKind::Page(_) => parts.push("wire bytes".to_owned()),
            SendKind::Link | SendKind::Form(..) => parts.push("built".to_owned()),
        }
        if !self.carried.is_empty() {
            parts.push(format!("{} carried", self.carried.join(", ")));
        }
        match self.files_left_out {
            0 => {}
            1 => parts.push("1 file left out".to_owned()),
            n => parts.push(format!("{n} files left out")),
        }
        parts.push("not sent".to_owned());
        parts.join(", ")
    }
}

/// A request ready for a preloaded tab.
#[derive(Debug, Clone, PartialEq)]
pub struct Prepared {
    /// The bytes (exact wire bytes for a page; built for a link or form).
    pub request: HttpMessage,
    /// Where it would go.
    pub target: Target,
    /// Where it came from.
    pub provenance: Provenance,
}

/// What a send asks of the UI.
#[derive(Debug, Clone, PartialEq)]
pub enum SendWhat {
    /// Select this row in Traffic.
    Traffic(HistoryId),
    /// Open the Replay-as view on this row (never sent).
    Replay(HistoryId),
    /// Open a preloaded tab (never sent).
    Open {
        /// Recast or Ritual.
        tool: SendTool,
        /// The request.
        prepared: Box<Prepared>,
    },
}

/// What the UI answered a [`SendAsk`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendAnswer {
    /// Shown: the place (`Traffic`, `Recast`, `Ritual`, `Replay as`).
    Opened(&'static str),
    /// A dialog, menu or prompt is open: nothing opened.
    Busy,
}

/// A send for the UI.
#[derive(Debug, Clone)]
pub struct SendAsk {
    /// What to show or open.
    pub what: SendWhat,
    /// Where the answer goes.
    pub reply: OnceReply<SendAnswer>,
}

/// Milliseconds since the epoch (0 before it).
fn epoch_ms(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// A history id from the body (`1..2^53`).
pub(super) fn parse_id(req: &Request) -> Result<Option<HistoryId>, Failure> {
    match req.body.get("history_id") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n
            .as_u64()
            .filter(|n| (1..=hexe_core::bridge::protocol::MAX_ID).contains(n))
            .and_then(|n| i64::try_from(n).ok())
            .map(|n| Some(HistoryId(n)))
            .ok_or_else(|| bad("history_id", "history_id must be a row number")),
        Some(_) => Err(bad("history_id", "history_id must be a row number")),
    }
}

/// `provenance {page_url}`: the page's URL when it is a strict http(s) URL.
fn parse_provenance(req: &Request) -> Result<Option<String>, Failure> {
    let p = match req.body.get("provenance") {
        None | Some(Value::Null) => return Ok(None),
        Some(p @ Value::Object(_)) => p,
        Some(_) => return Err(bad("provenance", "provenance must be an object")),
    };
    match p.get("page_url") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(u)) => validate::http_url(u)
            .map(|u| Some(u.to_string()))
            .map_err(|_| bad("provenance.page_url", "not an http(s) URL")),
        Some(_) => Err(bad("provenance.page_url", "must be a string")),
    }
}

/// `https://shop.example` for a page URL (the form's `Origin`).
fn origin_of(page: &str) -> Option<String> {
    let u = validate::http_url(page).ok()?;
    Some(Target::new(u.scheme, u.host, u.port).to_string())
}

/// A template body error as the reply's failure.
fn body_err(e: TemplateBodyError) -> Failure {
    match e {
        TemplateBodyError::Bad { field, message } => bad(field, message),
        TemplateBodyError::TooLarge => Failure::new(ErrorCode::TooLarge, "the form is too large"),
    }
}

impl EngineBridge {
    /// The history, or `no_project`.
    pub(super) fn history(&self) -> Result<&HistoryStore, Failure> {
        self.need_project()?;
        self.handle
            .inner
            .history
            .as_ref()
            .ok_or_else(|| Failure::new(ErrorCode::NoProject, "no history is open"))
    }

    /// The live managed listener's port (this browser's rows carry it).
    pub(super) fn browser_port(&self) -> Option<u16> {
        self.handle
            .inner
            .browser
            .live
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .map(|l| l.port())
    }

    /// `out_of_scope` unless the URL is in scope as the app reads it (an
    /// empty scope holds everything no exclude rule takes out).
    fn need_scope(&self, url: &UrlParts<'_>) -> Result<(), Failure> {
        if self.handle.scope().get().in_scope_or_everything(url) {
            Ok(())
        } else {
            Err(out_of_scope())
        }
    }

    /// `out_of_scope` unless a rule holds the URL: an empty scope holds
    /// nothing here (what reads or acts on a page, as `capture.state`).
    pub(super) fn need_in_scope(&self, url: &UrlParts<'_>) -> Result<(), Failure> {
        if self.handle.scope().get().url_status(url) == ScopeStatus::InScope {
            Ok(())
        } else {
            Err(out_of_scope())
        }
    }

    /// The row `history_id` names, in scope by a rule and on the `origin`
    /// of the page the user acted on (BX9): a page that changed in between
    /// has another one.
    pub(super) async fn strict_row(&self, req: &Request) -> Result<HistoryId, Failure> {
        let id =
            parse_id(req)?.ok_or_else(|| bad("history_id", "history_id must be a row number"))?;
        let origin = req.body.get("origin").and_then(Value::as_str);
        let origin = origin
            .and_then(origin_of)
            .ok_or_else(|| bad("origin", "origin must be an http(s) origin"))?;
        let s = self.browser_row(id).await?.summary;
        let own = Target::new(s.scheme, s.host.clone(), s.port).to_string();
        if !own.eq_ignore_ascii_case(&origin) {
            return Err(bad("origin", "the request is not on this origin"));
        }
        self.need_in_scope(&UrlParts::new(s.scheme, &s.host, s.port, &s.url))?;
        Ok(id)
    }

    /// A row of this browser that the browser may name: it exists, it came
    /// through the live managed listener, and it is in scope.
    async fn browser_row(
        &self,
        id: HistoryId,
    ) -> Result<hexe_core::history::HistoryRecord, Failure> {
        let history = self.history()?;
        let record = history
            .get(id)
            .await
            .map_err(|e| {
                tracing::warn!(error = %e, "Hexglass: history unreadable");
                Failure::new(ErrorCode::Internal, "the history could not be read")
            })?
            .ok_or_else(|| bad("history_id", "no such history row"))?;
        let s = &record.summary;
        if s.source != ToolSource::Proxy
            || s.listener_port.is_none()
            || s.listener_port != self.browser_port()
        {
            return Err(bad("history_id", "not a request of HEXE's browser"));
        }
        let path = s.url.clone();
        self.need_scope(&UrlParts::new(s.scheme, &s.host, s.port, &path))?;
        Ok(record)
    }

    /// `history.find`: this browser's rows for a page's request.
    pub(super) async fn history_find(&self, req: &Request) -> Result<Answer, Failure> {
        let method = req
            .body
            .get("method")
            .and_then(Value::as_str)
            .filter(|m| {
                !m.is_empty()
                    && m.len() <= MAX_METHOD
                    && m.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
            })
            .ok_or_else(|| bad("method", "method must be a method token"))?;
        let url = req
            .body
            .get("url")
            .and_then(Value::as_str)
            .ok_or_else(|| bad("url", "url must be a string"))?;
        let url = validate::http_url(url).map_err(|_| bad("url", "not an absolute http(s) URL"))?;
        let started_ms = req
            .body
            .get("started_ms")
            .and_then(Value::as_u64)
            .ok_or_else(|| bad("started_ms", "started_ms must be milliseconds since 1970"))?;
        let window = match req.body.get("window_ms") {
            None | Some(Value::Null) => DEFAULT_WINDOW_MS,
            Some(v) => v
                .as_u64()
                .filter(|w| *w <= MAX_WINDOW_MS)
                .ok_or_else(|| bad("window_ms", "window_ms is 0 to 10000"))?,
        };
        let history = self.history()?;
        let parts = UrlParts::new(url.scheme, &url.host, url.port, &url.target);
        let scope = self.handle.scope().get();
        let live = self
            .handle
            .inner
            .browser
            .live
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        match classify(&scope, live.as_deref(), &parts) {
            ("excluded", _) => return Err(out_of_scope()),
            ("refused", why) => {
                return Err(Failure {
                    code: ErrorCode::NotRecorded,
                    message: "HEXE's browser refused this request: it is not recorded".into(),
                    detail: json!({ "why": why.unwrap_or("refused") }),
                })
            }
            _ => self.need_scope(&parts)?,
        }
        let Some(port) = live.as_ref().map(|l| l.port()) else {
            return Err(Failure::new(
                ErrorCode::NotRecorded,
                "HEXE's browser is not running",
            ));
        };
        // Newest first, page by page, until the rows are older than the
        // window: `/` prefixes every path, so a page that made hundreds of
        // calls after it loaded must not push its own row out of one page
        // (BX5 review). Bounded by SCAN_PAGES.
        let oldest = started_ms.saturating_sub(window);
        let mut rows = Vec::new();
        for page in 0..SCAN_PAGES {
            let batch = history
                .query(HistoryQuery {
                    host: Some(url.host.clone()),
                    scheme: Some(url.scheme),
                    port: Some(url.port),
                    method: Some(method.to_owned()),
                    path_prefix: Some(url.target.clone()),
                    sources: vec![ToolSource::Proxy],
                    sort: (SortColumn::Id, SortDir::Desc),
                    offset: u64::from(page) * u64::from(SCAN),
                    limit: SCAN,
                    ..HistoryQuery::default()
                })
                .await
                .map_err(|e| {
                    tracing::warn!(error = %e, "Hexglass: history unreadable");
                    Failure::new(ErrorCode::Internal, "the history could not be read")
                })?;
            let done = batch.len() < SCAN as usize
                || batch.last().is_some_and(|s| epoch_ms(s.started) < oldest);
            rows.extend(batch);
            if done {
                break;
            }
        }
        let found = closest(rows, &url.target, port, started_ms, window);
        let total = found.len();
        let rows: Vec<Value> = found
            .iter()
            .take(MAX_FOUND)
            .map(|s| {
                json!({
                    "history_id": s.id.0,
                    "status": s.status,
                    "started_ms": epoch_ms(s.started),
                })
            })
            .collect();
        tracing::info!(
            found = total,
            "Hexglass: the browser looked for a page's request"
        );
        Ok(("ok", json!({ "rows": rows, "total": total })))
    }

    /// `traffic.show`: the row, selected in Traffic.
    pub(super) async fn traffic_show(&self, req: &Request) -> Result<Answer, Failure> {
        let id =
            parse_id(req)?.ok_or_else(|| bad("history_id", "history_id must be a row number"))?;
        self.browser_row(id).await?;
        self.ask_send(SendWhat::Traffic(id)).await
    }

    /// `replay.open`: the Replay-as view on the row, never sent.
    pub(super) async fn replay_open(&self, req: &Request) -> Result<Answer, Failure> {
        let id = self.strict_row(req).await?;
        self.ask_send(SendWhat::Replay(id)).await
    }

    /// `recast.open` / `ritual.open`: a preloaded tab, never sent.
    pub(super) async fn open(&self, req: &Request, tool: SendTool) -> Result<Answer, Failure> {
        let id = parse_id(req)?;
        let link = req.body.get("link").filter(|v| !v.is_null());
        let form = req.body.get("form").filter(|v| !v.is_null());
        let given =
            usize::from(id.is_some()) + usize::from(link.is_some()) + usize::from(form.is_some());
        if given != 1 {
            return Err(bad(
                "history_id",
                "send exactly one of history_id, link or form",
            ));
        }
        let page = parse_provenance(req)?;
        self.need_project()?;
        let prepared = if let Some(id) = id {
            self.prepare_row(id, page).await?
        } else if let Some(link) = link {
            self.prepare_link(&parse_link(link).map_err(body_err)?, page)
                .await?
        } else if let Some(form) = form {
            self.prepare_form(&FormSpec::from_json(form).map_err(body_err)?, page)
                .await?
        } else {
            return Err(bad(
                "history_id",
                "send exactly one of history_id, link or form",
            ));
        };
        tracing::info!(
            tool = tool.as_str(),
            kind = ?prepared.provenance.kind,
            "Hexglass: the browser opened a preloaded tab (not sent)"
        );
        self.ask_send(SendWhat::Open {
            tool,
            prepared: Box::new(prepared),
        })
        .await
    }

    /// Asks the UI and turns its answer into the reply.
    async fn ask_send(&self, what: SendWhat) -> Result<Answer, Failure> {
        let (reply, answer) = OnceReply::new();
        let notice = EngineNotice::BrowserSend(Box::new(SendAsk { what, reply }));
        match self.ask_ui(notice, answer).await? {
            SendAnswer::Opened(place) => Ok(("ok", json!({ "place": place, "sent": false }))),
            SendAnswer::Busy => Err(Failure::new(
                ErrorCode::Busy,
                "HEXE is busy · close its dialog first",
            )),
        }
    }

    /// The page's own request: the row's exact wire bytes.
    async fn prepare_row(&self, id: HistoryId, page: Option<String>) -> Result<Prepared, Failure> {
        let record = self.browser_row(id).await?;
        let s = &record.summary;
        let target = Target::new(s.scheme, s.host.clone(), s.port);
        let request = format!("{} {}{}", s.method, target, s.url);
        Ok(Prepared {
            request: record.request,
            target,
            provenance: Provenance {
                kind: SendKind::Page(id),
                request,
                page,
                carried: Vec::new(),
                files_left_out: 0,
            },
        })
    }

    /// The spot for `url` (never pinned: the browser connects by name), in
    /// scope, with the session template for its origin.
    async fn session_template(
        &self,
        url: &str,
        field: &'static str,
    ) -> Result<(UrlSpot, hexe_core::recast::template::Templated), Failure> {
        let spot = UrlSpot::for_url_at(url, None)
            .map_err(|_| bad(field, "not an absolute http(s) URL"))?;
        self.need_scope(&UrlParts::new(
            spot.scheme,
            &spot.host,
            spot.port,
            &spot.path,
        ))?;
        let pick = TemplatePick::Auto(TemplateMode::Session);
        let rows = match &self.handle.inner.history {
            Some(h) => load_rows(h, &spot, pick).await.unwrap_or_else(|e| {
                tracing::warn!(error = %e, "Hexglass: history unreadable for a template");
                Vec::new()
            }),
            None => Vec::new(),
        };
        let scope = self.handle.inner.scope.clone();
        let built =
            build(&spot, pick, &rows, None, &scope).map_err(|_| bad(field, "not a usable URL"))?;
        Ok((spot, built))
    }

    /// A link: a GET with the origin's session headers.
    async fn prepare_link(&self, url: &str, page: Option<String>) -> Result<Prepared, Failure> {
        let (spot, built) = self.session_template(url, "link.url").await?;
        Ok(Prepared {
            request: built.request,
            target: built.target,
            provenance: Provenance {
                kind: SendKind::Link,
                request: format!("GET {}", spot.url()),
                page,
                carried: built.source.carried().to_vec(),
                files_left_out: 0,
            },
        })
    }

    /// A form: its request as the browser would encode it.
    async fn prepare_form(
        &self,
        form: &FormSpec,
        page: Option<String>,
    ) -> Result<Prepared, Failure> {
        let encoded = encode_with_fresh_boundary(form)
            .ok_or_else(|| {
                Failure::new(ErrorCode::Internal, "no multipart boundary could be drawn")
            })?
            .map_err(body_err)?;
        // GET replaces the action's query; POST keeps it.
        let url = match form.method {
            FormMethod::Get => action_base(&form.action),
            FormMethod::Post => form.action.split('#').next().unwrap_or_default(),
        };
        let (spot, built) = self.session_template(url, "form.action").await?;
        let target = match &encoded.query {
            Some(q) => {
                let path = spot.path.split('?').next().unwrap_or("/");
                format!("{path}?{q}")
            }
            None => spot.path.clone(),
        };
        let origin = match form.method {
            FormMethod::Post => page.as_deref().and_then(origin_of),
            FormMethod::Get => None,
        };
        let body = encoded
            .body
            .as_ref()
            .map(|(ct, b)| (ct.as_str(), b.as_slice()));
        let request = with_request(
            &built.request,
            form.method.as_str(),
            &target,
            body,
            origin.as_deref(),
        )
        .ok_or_else(|| bad("form.action", "the form's request could not be built"))?;
        let shown = Target::new(spot.scheme, spot.host.clone(), spot.port);
        Ok(Prepared {
            request,
            target: built.target,
            provenance: Provenance {
                kind: SendKind::Form(form.method, form.enctype),
                request: format!("{} {shown}{target}", form.method.as_str()),
                page,
                carried: built.source.carried().to_vec(),
                files_left_out: encoded.files_left_out,
            },
        })
    }
}

/// This browser's rows (`port`) for exactly `target`, within `window` ms of
/// `started_ms`, closest first (ties: newest).
pub(super) fn closest(
    rows: Vec<HistorySummary>,
    target: &str,
    port: u16,
    started_ms: u64,
    window: u64,
) -> Vec<HistorySummary> {
    let mut found: Vec<(u64, HistorySummary)> = rows
        .into_iter()
        .filter(|s| s.url == target && s.listener_port == Some(port))
        .filter_map(|s| {
            let d = epoch_ms(s.started).abs_diff(started_ms);
            (d <= window).then_some((d, s))
        })
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.id.cmp(&a.1.id)));
    found.into_iter().map(|(_, s)| s).collect()
}
