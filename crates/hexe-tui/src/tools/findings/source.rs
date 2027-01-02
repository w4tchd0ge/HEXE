//! What "Create finding from this" takes from a tool (V3,
//! `docs/ux/findings.md` §7): an exchange (a history row by id, or the
//! bytes a tool holds), where it went, a prefilled title and the editor
//! selection as the first highlight. Tools build a [`FindingSource`] in
//! [`Sources::finding_source`](crate::tools::Sources::finding_source);
//! the Findings tool turns it into a draft and evidence.

use hexe_core::findings::{
    Asset, FindingDraft, Highlight, Origin, OriginKind, Side, MAX_LINE_BYTES,
};
use hexe_core::history::{HistoryId, HistoryRecord, HistorySummary};
use hexe_core::http::HttpMessage;
use hexe_core::net::Target;

use crate::editor::Editor;
use crate::tools::proxy::columns;

/// Reason when a pane has nothing to record.
pub const NO_SOURCE: &str = "no request selected";
/// Reason while the selected row's record is still loading.
pub const LOADING: &str = "loading";

/// Longest prefilled title, in characters.
const MAX_TITLE_CHARS: usize = 120;

/// The exchange to pin.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)] // one at a time, moved once
pub enum SourceExchange {
    /// A history row: the engine copies its full bytes from the store.
    History(HistoryId),
    /// Bytes the tool holds (a Recast tab, an intercepted request, a
    /// Oracle callback).
    Bytes {
        /// The raw request.
        request: HttpMessage,
        /// The raw response, if any.
        response: Option<HttpMessage>,
    },
    /// A paired canary sighting (BX7, G6): the page's history row first
    /// (when HEXE has one), then the prepared note and attachment.
    Paired {
        /// The page's (or the canary's first hit's) history row.
        row: Option<HistoryId>,
        /// The evidence after it.
        extra: Vec<hexe_core::findings::NewEvidence>,
    },
    /// A job run (Phase S, S5): pinned by id as job-run evidence.
    Job {
        /// The job.
        job_id: i64,
        /// The evidence caption (`sslscan run`).
        caption: String,
    },
}

/// Everything a new finding (or new evidence) takes from its source.
#[derive(Debug, Clone, PartialEq)]
pub struct FindingSource {
    /// The exchange.
    pub exchange: SourceExchange,
    /// Where it was sent.
    pub target: Target,
    /// Provenance (`Proxy #12`).
    pub origin: Origin,
    /// Prefilled title (`GET /login`).
    pub title: String,
    /// The affected URL, if known.
    pub url: Option<String>,
    /// The focused editor's selection, as the first highlight.
    pub highlight: Option<Highlight>,
    /// The tool shows an edited request but the evidence is the request
    /// as sent (Recast, §7): the toast says `as sent, not as edited`.
    pub as_sent: bool,
    /// A draft the source prefilled in full (S5: a weak TLS result's
    /// title, severity, CWEs, asset and description); [`Self::draft`]
    /// then only sets the author.
    pub prefill: Option<Box<FindingDraft>>,
}

impl FindingSource {
    /// A source over `request` (its request line gives the title and URL).
    pub fn new(
        exchange: SourceExchange,
        request: &[u8],
        target: Target,
        kind: OriginKind,
        reference: String,
    ) -> Self {
        let line = request_line(request);
        let title = line
            .as_ref()
            .map_or_else(|| "Untitled finding".to_owned(), |(m, t)| title_for(m, t));
        let url = line.as_ref().map(|(_, t)| url_for(&target, t));
        Self {
            exchange,
            target,
            origin: Origin { kind, reference },
            title,
            url,
            highlight: None,
            as_sent: false,
            prefill: None,
        }
    }

    /// A source over job `job_id` with a fully prefilled `draft` (S5);
    /// `target` names the service for the toast and evidence.
    pub fn job(job_id: i64, caption: String, target: Target, draft: FindingDraft) -> Self {
        Self {
            exchange: SourceExchange::Job { job_id, caption },
            title: draft.title.clone(),
            url: None,
            origin: draft.origin.clone().unwrap_or(Origin {
                kind: OriginKind::Job,
                reference: format!("Job #{job_id}"),
            }),
            target,
            highlight: None,
            as_sent: false,
            prefill: Some(Box::new(draft)),
        }
    }

    /// The same source, marked as differing from the edited request.
    pub fn with_as_sent(mut self, as_sent: bool) -> Self {
        self.as_sent = as_sent;
        self
    }

    /// The same source with `highlight` (if any).
    pub fn with_highlight(mut self, highlight: Option<Highlight>) -> Self {
        self.highlight = highlight;
        self
    }

    /// The draft a new finding starts from: Draft, severity Info, the
    /// title, one asset and the origin.
    pub fn draft(&self, author: &str) -> FindingDraft {
        if let Some(p) = &self.prefill {
            let mut d = p.as_ref().clone();
            d.author = author.to_owned();
            return d;
        }
        let mut d = FindingDraft::titled(self.title.clone());
        d.assets.push(Asset {
            host: self.target.host.to_ascii_lowercase(),
            port: Some(self.target.port),
            scheme: Some(self.target.scheme.as_str().to_owned()),
            // A 60 KB path still files a finding: the asset URL is cut
            // with `…` (the evidence keeps every byte, QA-136).
            url: self.url.as_deref().map(cap_line),
            ..Asset::default()
        });
        d.origin = Some(self.origin.clone());
        d.author = author.to_owned();
        d
    }
}

/// The source for history row `row` of tool `name` (`Proxy`, `Logger`):
/// pinned by id; `record` (when loaded) and the focused viewer give the
/// selection as the first highlight.
pub fn from_history(
    row: &HistorySummary,
    record: Option<&HistoryRecord>,
    focused: Option<(&Editor, Side)>,
    name: &str,
) -> FindingSource {
    let target = Target::new(row.scheme, row.host.clone(), row.port);
    let method = columns::clean(&row.method);
    let path = columns::clean(&row.url);
    let highlight = record.zip(focused).and_then(|(rec, (ed, side))| {
        let full = match side {
            Side::Request => Some(rec.request.as_bytes()),
            Side::Response => rec.response.as_ref().map(HttpMessage::as_bytes),
        }?;
        selection_highlight(ed, side, full)
    });
    FindingSource {
        exchange: SourceExchange::History(row.id),
        url: Some(url_for(&target, &path)),
        title: title_for(&method, &path),
        target,
        origin: Origin {
            kind: OriginKind::History,
            reference: format!("{name} {}", row.id),
        },
        highlight,
        as_sent: false,
        prefill: None,
    }
}

/// `s` cut (on a character boundary, ending in `…`) to fit a one-line
/// field's [`MAX_LINE_BYTES`].
pub fn cap_line(s: &str) -> String {
    if s.len() <= MAX_LINE_BYTES {
        return s.to_owned();
    }
    let room = MAX_LINE_BYTES - '…'.len_utf8();
    let mut end = room;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = s.get(..end).unwrap_or_default().to_owned();
    out.push('…');
    out
}

/// `(METHOD, request-target)` of a request's first line, lossy and with
/// hidden characters made visible.
pub fn request_line(request: &[u8]) -> Option<(String, String)> {
    let end = request
        .iter()
        .position(|b| *b == b'\n')
        .unwrap_or(request.len())
        .min(8192);
    let line = request.get(..end)?;
    let line = String::from_utf8_lossy(line);
    let mut parts = line.trim_end_matches('\r').split(' ');
    let method = parts.next().filter(|m| !m.is_empty())?;
    let target = parts.next().filter(|t| !t.is_empty())?;
    Some((columns::clean(method), columns::clean(target)))
}

/// `<METHOD> <path>`: the request-target's path (an absolute form's path
/// part; query and fragment dropped), at most [`MAX_TITLE_CHARS`].
pub fn title_for(method: &str, target: &str) -> String {
    let path = path_of(target);
    let title = format!("{method} {path}");
    if title.chars().count() <= MAX_TITLE_CHARS {
        return title;
    }
    let mut cut: String = title.chars().take(MAX_TITLE_CHARS - 1).collect();
    cut.push('…');
    cut
}

/// The path of a request-target (origin or absolute form).
fn path_of(target: &str) -> &str {
    let rest = match target.split_once("://") {
        Some((_, after)) => after.find('/').and_then(|i| after.get(i..)).unwrap_or("/"),
        None => target,
    };
    let end = rest.find(['?', '#']).unwrap_or(rest.len());
    rest.get(..end).filter(|p| !p.is_empty()).unwrap_or("/")
}

/// The full URL of a request sent to `target` (an absolute-form
/// request-target is kept as written, without its fragment).
pub fn url_for(target: &Target, request_target: &str) -> String {
    let no_fragment = request_target.split('#').next().unwrap_or(request_target);
    if no_fragment.contains("://") {
        return no_fragment.to_owned();
    }
    let path = if no_fragment.starts_with('/') {
        no_fragment.to_owned()
    } else {
        format!("/{no_fragment}")
    };
    let scheme = target.scheme.as_str();
    let default = target.scheme.default_port();
    let host = if target.host.contains(':') && !target.host.starts_with('[') {
        format!("[{}]", target.host)
    } else {
        target.host.clone()
    };
    if target.port == default {
        format!("{scheme}://{host}{path}")
    } else {
        format!("{scheme}://{host}:{}{path}", target.port)
    }
}

/// The selection of `editor` as a highlight on `side`, if the editor shows
/// `full`'s bytes (equal, or a prefix of them for a cut view): a decoded or
/// edited view must never yield a range into different bytes.
pub fn selection_highlight(editor: &Editor, side: Side, full: &[u8]) -> Option<Highlight> {
    let sel = editor.selection()?;
    let shown = editor.message().as_bytes();
    if sel.start >= sel.end || !full.starts_with(shown) {
        return None;
    }
    let start = u32::try_from(sel.start).ok()?;
    let end = u32::try_from(sel.end).ok()?;
    Some(Highlight::new(side, start..end))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hexe_core::http::Span;
    use hexe_core::net::Scheme;

    /// QA-136: a 60 KB path still makes a valid draft; the asset URL is
    /// cut to the one-line cap with `…`, on a character boundary.
    #[test]
    fn an_oversized_url_is_cut_not_refused() {
        let path = format!("/{}", "é".repeat(30_000));
        let req = format!("GET {path} HTTP/1.1\r\nHost: big.test\r\n\r\n");
        let src = FindingSource::new(
            SourceExchange::Bytes {
                request: HttpMessage::request(req.as_bytes().to_vec()),
                response: None,
            },
            req.as_bytes(),
            Target::new(Scheme::Https, "big.test", 443),
            OriginKind::Recast,
            "Recast #1".into(),
        );
        let d = src
            .draft("me")
            .normalise()
            .unwrap_or_else(|e| panic!("{e}"));
        let url = d.assets[0].url.clone().unwrap_or_default();
        assert!(url.len() <= MAX_LINE_BYTES, "{}", url.len());
        assert!(url.starts_with("https://big.test/éé"));
        assert!(url.ends_with('…'));
        assert_eq!(cap_line("short"), "short");
    }

    #[test]
    fn titles_are_method_and_path() {
        assert_eq!(title_for("GET", "/login?next=/x#f"), "GET /login");
        assert_eq!(
            title_for("POST", "https://shop.test:8443/api/v1?q=1"),
            "POST /api/v1"
        );
        assert_eq!(title_for("GET", "https://shop.test"), "GET /");
        assert_eq!(title_for("OPTIONS", "*"), "OPTIONS *");
        let long = format!("/{}", "a".repeat(400));
        let t = title_for("GET", &long);
        assert_eq!(t.chars().count(), MAX_TITLE_CHARS);
        assert!(t.ends_with('…'));
    }

    #[test]
    fn request_lines_are_parsed_leniently_and_cleaned() {
        assert_eq!(
            request_line(b"GET /a HTTP/1.1\r\nHost: x\r\n\r\n"),
            Some(("GET".into(), "/a".into()))
        );
        assert_eq!(request_line(b""), None);
        assert_eq!(request_line(b"GET"), None);
        // Hidden characters cannot reach the title.
        let (m, t) = request_line(b"G\x1bT /\xe2\x80\xaeevil HTTP/1.1").unwrap_or_default();
        assert!(!m.contains('\u{1b}'), "{m:?}");
        assert!(!t.contains('\u{202e}'), "{t:?}");
    }

    #[test]
    fn urls_follow_the_target() {
        let t = Target::new(Scheme::Https, "shop.test", 443);
        assert_eq!(url_for(&t, "/a?b=1#c"), "https://shop.test/a?b=1");
        let t = Target::new(Scheme::Http, "shop.test", 8080);
        assert_eq!(url_for(&t, "/x"), "http://shop.test:8080/x");
        assert_eq!(url_for(&t, "http://other.test/y"), "http://other.test/y");
        let v6 = Target::new(Scheme::Http, "::1", 80);
        assert_eq!(url_for(&v6, "/"), "http://[::1]/");
    }

    #[test]
    fn a_draft_has_one_asset_and_the_origin() {
        let t = Target::new(Scheme::Https, "Shop.Test", 443);
        let s = FindingSource::new(
            SourceExchange::History(HistoryId(4)),
            b"GET /p?q HTTP/1.1\r\n\r\n",
            t,
            OriginKind::History,
            "Proxy #4".into(),
        );
        let d = s.draft("me");
        assert_eq!(d.title, "GET /p");
        assert_eq!(d.assets.len(), 1);
        assert_eq!(d.assets[0].host, "shop.test");
        assert_eq!(d.assets[0].url.as_deref(), Some("https://Shop.Test/p?q"));
        assert_eq!(
            d.origin.as_ref().map(|o| o.reference.as_str()),
            Some("Proxy #4")
        );
        assert!(d.normalise().is_ok());
    }

    #[test]
    fn a_selection_is_a_highlight_only_over_the_same_bytes() {
        let raw = b"GET /a HTTP/1.1\r\nHost: x\r\n\r\n";
        let mut ed = Editor::new(HttpMessage::request(raw.to_vec()));
        assert_eq!(selection_highlight(&ed, Side::Request, raw), None);
        ed.set_selection(Span { start: 4, end: 6 });
        assert_eq!(
            selection_highlight(&ed, Side::Request, raw),
            Some(Highlight::new(Side::Request, 4..6))
        );
        // A longer full message (the view was cut) still matches.
        let mut longer = raw.to_vec();
        longer.extend_from_slice(b"body");
        assert!(selection_highlight(&ed, Side::Request, &longer).is_some());
        // Different bytes never do.
        assert_eq!(
            selection_highlight(&ed, Side::Request, b"POST /a HTTP/1.1\r\n"),
            None
        );
    }
}
