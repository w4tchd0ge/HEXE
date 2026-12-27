//! Rows to insert ([`NewEntry`]) and the metadata derived from their bytes.

use std::borrow::Cow;
use std::net::SocketAddr;
use std::time::SystemTime;

use super::{EntryTimings, HistoryId, HistoryOutcome, MimeKind, ToolSource};
use crate::http::{BodyKind, HttpMessage};
use crate::net::{Target, Timings};
use crate::proxy::{ExchangeOutcome, ProxyErrorEvent, ProxyExchange, WireFacts};

/// Longest `<title>` kept, in characters.
pub const TITLE_MAX_CHARS: usize = 200;
/// How far into an HTML body the title is searched for.
const TITLE_SCAN_BYTES: usize = 64 * 1024;
/// Bound on the head text indexed for search, per message.
pub(crate) const HEAD_INDEX_BYTES: usize = 64 * 1024;

/// One exchange to record. Proxy rows come from [`NewEntry::from_exchange`];
/// other tools build one with [`NewEntry::new`] and set the fields they know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewEntry {
    /// The tool that produced it.
    pub source: ToolSource,
    /// The proxy exchange id, if any.
    pub exchange_id: Option<u64>,
    /// When the request was received / sent.
    pub started: SystemTime,
    /// When the exchange finished, if known.
    pub completed: Option<SystemTime>,
    /// Timing breakdown.
    pub timings: EntryTimings,
    /// The client, for proxy rows.
    pub client_addr: Option<SocketAddr>,
    /// The upstream service.
    pub target: Target,
    /// The request bytes as sent.
    pub request: HttpMessage,
    /// The response bytes as received, if any.
    pub response: Option<HttpMessage>,
    /// How it ended.
    pub outcome: HistoryOutcome,
    /// Error class and message, for failures.
    pub error: Option<String>,
    /// The request was truncated (streamed past the buffer limit).
    pub request_truncated: bool,
    /// The response was truncated.
    pub response_truncated: bool,
    /// The row this one is a resend/mutation of (lineage edge, §3/§4).
    pub parent_id: Option<HistoryId>,
    /// The scan+check+step or Recast tab that produced the row (§3/§4).
    pub origin_ref: Option<String>,
    /// Cookie-jar / flow grouping id (§3).
    pub session_id: Option<String>,
    /// The local listener the row came through — operator (8080) vs
    /// Apprentice (8081) — distinct from the destination [`Target::port`].
    pub listener_port: Option<u16>,
    /// The request as the client sent it, when a match-and-replace rule
    /// changed it (MR); [`Self::request`] holds what was sent.
    pub request_original: Option<HttpMessage>,
    /// The ids of the rules that changed it, in order.
    pub rewritten_by: Vec<String>,
    /// What happened on the wire that the messages do not show.
    pub wire: WireFacts,
}

impl NewEntry {
    /// A completed exchange from `source`, started now.
    pub fn new(
        source: ToolSource,
        target: Target,
        request: HttpMessage,
        response: Option<HttpMessage>,
    ) -> Self {
        Self {
            source,
            exchange_id: None,
            started: SystemTime::now(),
            completed: None,
            timings: EntryTimings::default(),
            client_addr: None,
            target,
            request,
            response,
            outcome: HistoryOutcome::Completed,
            error: None,
            request_truncated: false,
            response_truncated: false,
            parent_id: None,
            origin_ref: None,
            session_id: None,
            listener_port: None,
            request_original: None,
            rewritten_by: Vec::new(),
            wire: WireFacts::default(),
        }
    }

    /// A proxy exchange. `completed` is `started` plus the upstream total
    /// when the request went upstream.
    pub fn from_exchange(x: ProxyExchange) -> Self {
        let went_upstream = x.upstream_protocol.is_some();
        let timings = entry_timings(&x.timings, went_upstream);
        let completed = timings
            .total
            .and_then(|t| x.started.checked_add(t))
            .or(Some(x.started));
        Self {
            source: ToolSource::Proxy,
            exchange_id: Some(x.id.0),
            started: x.started,
            completed,
            timings,
            client_addr: Some(x.client_addr),
            target: x.target,
            request: x.request,
            response: x.response,
            outcome: outcome_of(x.outcome),
            error: None,
            request_truncated: x.request_truncated,
            response_truncated: x.response_truncated,
            parent_id: None,
            origin_ref: None,
            session_id: None,
            listener_port: x.listener_port,
            request_original: x.request_original,
            rewritten_by: x.rewritten_by,
            wire: x.wire,
        }
    }

    /// A proxy exchange that went upstream and has not ended
    /// ([`HistoryOutcome::Pending`], CQ-5): the request as sent, nothing else.
    pub fn pending(x: ProxyExchange) -> Self {
        Self {
            completed: None,
            timings: EntryTimings::default(),
            response: None,
            outcome: HistoryOutcome::Pending,
            response_truncated: false,
            ..Self::from_exchange(x)
        }
    }

    /// A failed proxy exchange with whatever was received of its response
    /// (marked cut), if the error event carries a request and a
    /// target (connection-level failures without a request are not history).
    /// `now` stands in for the start time, which the event does not carry.
    pub fn from_proxy_error(e: ProxyErrorEvent, now: SystemTime) -> Option<Self> {
        let request = e.request?;
        let target = e.target?;
        Some(Self {
            source: ToolSource::Proxy,
            exchange_id: e.id.map(|id| id.0),
            started: now,
            completed: Some(now),
            timings: EntryTimings::default(),
            client_addr: e.client_addr,
            target,
            request,
            response_truncated: e.response.is_some(),
            response: e.response,
            outcome: HistoryOutcome::Failed,
            error: Some(format!("{}: {}", e.kind.as_str(), e.message)),
            request_truncated: e.request_truncated,
            parent_id: None,
            origin_ref: None,
            session_id: None,
            listener_port: None,
            request_original: None,
            rewritten_by: Vec::new(),
            wire: e.wire,
        })
    }
}

fn entry_timings(t: &Timings, went_upstream: bool) -> EntryTimings {
    EntryTimings {
        connect: t.connect,
        tls: t.tls,
        ttfb: t.ttfb,
        total: went_upstream.then_some(t.total),
    }
}

fn outcome_of(o: ExchangeOutcome) -> HistoryOutcome {
    match o {
        ExchangeOutcome::Completed => HistoryOutcome::Completed,
        ExchangeOutcome::RequestDropped => HistoryOutcome::RequestDropped,
        ExchangeOutcome::RespondedByHook => HistoryOutcome::RespondedByHook,
        ExchangeOutcome::ResponseDropped => HistoryOutcome::ResponseDropped,
        ExchangeOutcome::Upgraded => HistoryOutcome::Upgraded,
    }
}

/// Metadata computed from the bytes at insert time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Derived {
    pub method: String,
    pub url: String,
    pub http_version: Option<String>,
    pub status: Option<u16>,
    pub mime: Option<MimeKind>,
    pub media_type: Option<String>,
    pub title: Option<String>,
    pub has_params: bool,
    /// Request head + response head, lossy UTF-8, for the search index.
    pub heads: String,
}

/// Parses what the summary needs out of `e`'s messages.
pub(crate) fn derive(e: &NewEntry) -> Derived {
    let req = &e.request;
    let method = req.method().map(lossy).unwrap_or_default();
    let url = request_url(req);
    let http_version = req.version_span().map(|s| req.span_text(s).into_owned());
    let has_params = !req.query_params().is_empty() || !req.body_params().is_empty();

    let (status, mime, media_type, title) = match &e.response {
        Some(resp) => {
            let det = resp.body_detection();
            let title = if matches!(det.kind, BodyKind::Html) && !det.is_encoded() {
                html_title(resp.body())
            } else {
                None
            };
            (
                resp.status_code(),
                Some(MimeKind::from_body_kind(&det.kind)),
                det.media_type.clone(),
                title,
            )
        }
        None => (None, None, None, None),
    };

    let mut heads = head_text(req).into_owned();
    if let Some(resp) = &e.response {
        heads.push('\n');
        heads.push_str(&head_text(resp));
    }

    Derived {
        method,
        url,
        http_version,
        status,
        mime,
        media_type,
        title,
        has_params,
        heads,
    }
}

fn lossy(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// Path and query of the request-target. Absolute-form targets lose their
/// scheme and authority; authority-form (`CONNECT`) keeps the authority.
fn request_url(req: &HttpMessage) -> String {
    let Some(rl) = req.request_line() else {
        return String::new();
    };
    let Some(target) = rl.target else {
        return String::new();
    };
    let start = if rl.scheme.is_some() {
        rl.path.start.max(target.start)
    } else {
        target.start
    };
    let bytes = req.as_bytes().get(start..target.end).unwrap_or_default();
    if bytes.is_empty() && rl.scheme.is_some() {
        "/".to_owned()
    } else {
        lossy(bytes)
    }
}

/// The head (start-line + headers) as lossy text, bounded.
fn head_text(msg: &HttpMessage) -> Cow<'_, str> {
    let end = msg.body_span().start.min(HEAD_INDEX_BYTES);
    String::from_utf8_lossy(msg.as_bytes().get(..end).unwrap_or_default())
}

/// The first `<title>` of an HTML body: searched within the first 64 KiB,
/// whitespace-collapsed, at most [`TITLE_MAX_CHARS`] characters. Entities are
/// not decoded.
pub(crate) fn html_title(body: &[u8]) -> Option<String> {
    let scan = body.get(..body.len().min(TITLE_SCAN_BYTES))?;
    let open = find_ci(scan, b"<title")?;
    // The tag name must end here (`<titles>` is not a title).
    let after_name = open + b"<title".len();
    match scan.get(after_name) {
        Some(b'>' | b' ' | b'\t' | b'\r' | b'\n' | b'/') => {}
        _ => return None,
    }
    let gt = after_name + scan.get(after_name..)?.iter().position(|&b| b == b'>')?;
    let content_start = gt + 1;
    let rest = scan.get(content_start..)?;
    let content = match find_ci(rest, b"</title") {
        Some(end) => rest.get(..end)?,
        None => rest,
    };
    let text = String::from_utf8_lossy(content);
    let mut out = String::new();
    let mut chars = 0;
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
            chars += 1;
        }
        for c in word.chars() {
            if chars >= TITLE_MAX_CHARS {
                break;
            }
            out.push(c);
            chars += 1;
        }
        if chars >= TITLE_MAX_CHARS {
            break;
        }
    }
    let out = out.trim_end().to_owned();
    (!out.is_empty()).then_some(out)
}

/// ASCII case-insensitive substring search.
pub(crate) fn find_ci(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack
        .windows(needle.len())
        .position(|w| w.eq_ignore_ascii_case(needle))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_basic_and_bounded() {
        assert_eq!(
            html_title(b"<html><head><TITLE lang=en>\n  Hello\n world </title>").as_deref(),
            Some("Hello world")
        );
        assert_eq!(html_title(b"<titles>x</titles>"), None);
        assert_eq!(html_title(b"<title></title>"), None);
        assert_eq!(html_title(b"no title here"), None);
        assert_eq!(
            html_title(b"<title>unterminated").as_deref(),
            Some("unterminated")
        );
        let long = format!("<title>{}</title>", "é".repeat(1000));
        let t = html_title(long.as_bytes()).unwrap_or_default();
        assert_eq!(t.chars().count(), TITLE_MAX_CHARS);
        // Invalid UTF-8 never panics.
        assert_eq!(
            html_title(b"<title>\xff\xfe ok</title>").as_deref(),
            Some("\u{fffd}\u{fffd} ok")
        );
        // Beyond the scan window: not found.
        let mut far = vec![b' '; TITLE_SCAN_BYTES];
        far.extend_from_slice(b"<title>late</title>");
        assert_eq!(html_title(&far), None);
    }

    #[test]
    fn url_forms() {
        let r = HttpMessage::request(&b"GET /a/b?x=1 HTTP/1.1\r\nHost: h\r\n\r\n"[..]);
        assert_eq!(request_url(&r), "/a/b?x=1");
        let r = HttpMessage::request(&b"GET http://h:8080/p?q HTTP/1.1\r\n\r\n"[..]);
        assert_eq!(request_url(&r), "/p?q");
        let r = HttpMessage::request(&b"GET http://h HTTP/1.1\r\n\r\n"[..]);
        assert_eq!(request_url(&r), "/");
        let r = HttpMessage::request(&b"CONNECT h:443 HTTP/1.1\r\n\r\n"[..]);
        assert_eq!(request_url(&r), "h:443");
        let r = HttpMessage::request(&b""[..]);
        assert_eq!(request_url(&r), "");
    }

    #[test]
    fn find_ci_works() {
        assert_eq!(find_ci(b"abcDEF", b"cde"), Some(2));
        assert_eq!(find_ci(b"ab", b"abc"), None);
        assert_eq!(find_ci(b"ab", b""), Some(0));
    }
}
