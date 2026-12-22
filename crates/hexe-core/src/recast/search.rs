//! Search over every Recast tab and every attempt (feedback F7, F14):
//! tab names, hosts, paths, statuses and the request and response bytes.
//!
//! The Recast set is plain UI-owned state (see the module docs of
//! [`super`]), so the search works on a [`Corpus`]: a snapshot of what the
//! set shows, cheap to take (message bytes are reference-counted, nothing
//! is copied) and `Send`, so the scan itself runs off the UI thread
//! (rule 5). [`search`] walks it tab by tab and hands each tab's hits to
//! `emit` as soon as that tab is done, so the first results show while the
//! rest is still scanned; `cancelled` is asked between messages, so a query
//! the user has typed past stops early.
//!
//! Matching is a case-insensitive (ASCII) substring match on bytes: a
//! needle may be any text, the haystack any bytes (rule 2: nothing is
//! decoded or cleaned first). Every hit carries the byte spans of its
//! matches **in the message the pane shows** for that attempt
//! ([`HistoryItem::written_request`](super::HistoryItem::written_request),
//! [`HistoryItem::final_response`](super::HistoryItem::final_response)), so
//! the UI can mark them byte-exact; the marks are a read-time view and
//! never touch the bytes.
//!
//! A response whose body `recast.json` did not keep (QA-2324) is read back
//! through `fetch` (its history row), so a search covers it too.

use std::ops::Range;

use aho_corasick::{AhoCorasick, AhoCorasickBuilder};
use bytes::Bytes;

use super::{RecastSet, TabId};

/// Most match spans kept per message (the count goes on; `N+` in the UI).
pub const MAX_SPANS: usize = 256;
/// Most hits kept per tab (one per place and attempt).
pub const MAX_HITS: usize = 64;
/// Bytes of context on each side of a snippet's match.
const SNIPPET_SIDE: usize = 24;
/// Longest needle searched, in bytes.
pub const MAX_NEEDLE: usize = 512;

/// One attempt of a tab, as the search reads it.
#[derive(Debug, Clone)]
pub struct CorpusAttempt {
    /// The request the pane shows for the attempt.
    pub request: Bytes,
    /// The response the pane shows (the final hop's), if one arrived.
    pub response: Option<Bytes>,
    /// The history row holding the whole response, when only its head was
    /// kept.
    pub not_kept_row: Option<i64>,
    /// The response's status code.
    pub status: Option<u16>,
}

/// One tab, as the search reads it.
#[derive(Debug, Clone)]
pub struct CorpusTab {
    /// The tab.
    pub id: TabId,
    /// The name the user (or the Apprentice) gave it, if any.
    pub name: Option<String>,
    /// Where it sends: `host:port`, empty while unset.
    pub host: String,
    /// The unsent draft, when the tab has one (or nothing else).
    pub draft: Option<Bytes>,
    /// Its attempts, oldest first.
    pub attempts: Vec<CorpusAttempt>,
}

/// A snapshot of the Recast set for one search.
#[derive(Debug, Clone, Default)]
pub struct Corpus {
    /// The tabs, in the set's order.
    pub tabs: Vec<CorpusTab>,
}

impl Corpus {
    /// What `set` shows now. Message bytes are shared, not copied.
    pub fn of(set: &RecastSet) -> Self {
        let tabs = set
            .tabs()
            .iter()
            .map(|t| {
                let attempts: Vec<CorpusAttempt> = t
                    .history()
                    .iter()
                    .map(|h| {
                        let response = h.final_response();
                        CorpusAttempt {
                            request: h.written_request().raw().clone(),
                            response: response.map(|r| r.raw().clone()),
                            not_kept_row: h.final_not_kept().and_then(|n| n.row),
                            status: response.and_then(crate::http::HttpMessage::status_code),
                        }
                    })
                    .collect();
                CorpusTab {
                    id: t.id(),
                    name: t.has_custom_title().then(|| t.title()),
                    host: t.target().map_or_else(String::new, |x| {
                        if x.host.contains(':') {
                            format!("[{}]:{}", x.host, x.port)
                        } else {
                            format!("{}:{}", x.host, x.port)
                        }
                    }),
                    draft: (t.has_draft() || attempts.is_empty()).then(|| t.draft().raw().clone()),
                    attempts,
                }
            })
            .collect();
        Self { tabs }
    }
}

/// Where in a tab a hit is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Place {
    /// The tab's name.
    Name,
    /// The host it sends to.
    Host,
    /// The request target of a request line.
    Path,
    /// A response's status code.
    Status,
    /// Elsewhere in a request's bytes.
    Request,
    /// A response's bytes.
    Response,
}

/// A few bytes around a match, for a result row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snippet {
    /// The bytes shown (never across a line break).
    pub bytes: Vec<u8>,
    /// The match inside [`Self::bytes`].
    pub mark: Range<usize>,
    /// The line goes on before the bytes shown.
    pub cut_head: bool,
    /// The line goes on after them.
    pub cut_tail: bool,
}

/// One place a needle was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// The attempt (zero-based); `None` for the draft and for the tab's
    /// own facts (name, host).
    pub attempt: Option<usize>,
    /// Where.
    pub place: Place,
    /// The matches: byte spans in the pane's message for
    /// [`Place::Request`], [`Place::Path`] (the request) and
    /// [`Place::Response`]; spans in the name, host or status text for the
    /// others. At most [`MAX_SPANS`].
    pub spans: Vec<Range<usize>>,
    /// Matches found (may exceed `spans.len()`).
    pub count: usize,
    /// Context of the first match ([`Place::Request`] and
    /// [`Place::Response`] only).
    pub snippet: Option<Snippet>,
}

/// A tab's hits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabHits {
    /// The tab.
    pub tab: TabId,
    /// Its hits: the tab's own facts first, then per attempt oldest
    /// first, the draft last. At most [`MAX_HITS`].
    pub hits: Vec<Hit>,
    /// Matches in the tab in all.
    pub total: usize,
}

/// How a search ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchEnd {
    /// Every tab was scanned.
    Done,
    /// `cancelled` said stop.
    Cancelled,
}

/// A compiled needle.
#[derive(Debug, Clone)]
pub struct Needle(AhoCorasick);

impl Needle {
    /// Compiles `text`; `None` for an empty needle or one over
    /// [`MAX_NEEDLE`] bytes.
    pub fn new(text: &str) -> Option<Self> {
        if text.is_empty() || text.len() > MAX_NEEDLE {
            return None;
        }
        AhoCorasickBuilder::new()
            .ascii_case_insensitive(true)
            .build([text.as_bytes()])
            .ok()
            .map(Self)
    }

    /// Every non-overlapping match in `hay`: the first [`MAX_SPANS`] spans
    /// and the count of all.
    pub fn spans(&self, hay: &[u8]) -> (Vec<Range<usize>>, usize) {
        let mut spans = Vec::new();
        let mut count = 0usize;
        for m in self.0.find_iter(hay) {
            if spans.len() < MAX_SPANS {
                spans.push(m.start()..m.end());
            }
            count += 1;
        }
        (spans, count)
    }
}

/// The request target's span in a request's first line.
fn path_span(request: &[u8]) -> Option<Range<usize>> {
    let line_end = memchr::memchr2(b'\r', b'\n', request).unwrap_or(request.len());
    let line = request.get(..line_end)?;
    let start = memchr::memchr(b' ', line)? + 1;
    let rest = line.get(start..)?;
    let len = memchr::memchr(b' ', rest).unwrap_or(rest.len());
    (len > 0).then(|| start..start + len)
}

/// The match at `span` of `hay` with its line's neighbourhood.
fn snippet(hay: &[u8], span: &Range<usize>) -> Option<Snippet> {
    let m = hay.get(span.clone())?;
    let before = hay.get(..span.start)?;
    let after = hay.get(span.end..)?;
    let line_start = memchr::memrchr2(b'\r', b'\n', before).map_or(0, |i| i + 1);
    let line_end = memchr::memchr2(b'\r', b'\n', after).unwrap_or(after.len());
    let from = line_start.max(span.start.saturating_sub(SNIPPET_SIDE));
    let to = line_end.min(SNIPPET_SIDE);
    let lead = before.get(from..)?;
    let mut bytes = Vec::with_capacity(lead.len() + m.len() + to);
    bytes.extend_from_slice(lead);
    bytes.extend_from_slice(m);
    bytes.extend_from_slice(after.get(..to)?);
    Some(Snippet {
        bytes,
        mark: lead.len()..lead.len() + m.len(),
        cut_head: from > line_start,
        cut_tail: to < line_end,
    })
}

/// The hit of `needle` in a short text (a name, a host, a status).
fn text_hit(needle: &Needle, text: &str, place: Place, attempt: Option<usize>) -> Option<Hit> {
    let (spans, count) = needle.spans(text.as_bytes());
    (count > 0).then_some(Hit {
        attempt,
        place,
        spans,
        count,
        snippet: None,
    })
}

/// The hits of `needle` in a request: the path's (when every match lies in
/// it, the row's path can show them all) or the request's.
fn request_hit(needle: &Needle, request: &[u8], attempt: Option<usize>) -> Option<Hit> {
    let (spans, count) = needle.spans(request);
    let first = spans.first()?.clone();
    let in_path = path_span(request).is_some_and(|p| {
        count == spans.len() && spans.iter().all(|s| p.start <= s.start && s.end <= p.end)
    });
    Some(Hit {
        attempt,
        place: if in_path { Place::Path } else { Place::Request },
        snippet: (!in_path).then(|| snippet(request, &first)).flatten(),
        spans,
        count,
    })
}

/// Searches `corpus` for `needle`, tab by tab. A tab with hits goes to
/// `emit` as soon as it is scanned. `fetch` reads back a response kept by
/// reference (its history row); `cancelled` is asked before each message.
pub fn search(
    corpus: &Corpus,
    needle: &Needle,
    fetch: &mut dyn FnMut(i64) -> Option<Bytes>,
    cancelled: &dyn Fn() -> bool,
    emit: &mut dyn FnMut(TabHits),
) -> SearchEnd {
    for tab in &corpus.tabs {
        let mut hits: Vec<Hit> = Vec::new();
        hits.extend(
            tab.name
                .as_deref()
                .and_then(|n| text_hit(needle, n, Place::Name, None)),
        );
        hits.extend(text_hit(needle, &tab.host, Place::Host, None));
        for (i, a) in tab.attempts.iter().enumerate() {
            if cancelled() {
                return SearchEnd::Cancelled;
            }
            hits.extend(request_hit(needle, &a.request, Some(i)));
            if let Some(code) = a.status {
                hits.extend(text_hit(needle, &code.to_string(), Place::Status, Some(i)));
            }
            let whole = a.not_kept_row.and_then(&mut *fetch);
            if let Some(resp) = whole.as_ref().or(a.response.as_ref()) {
                let (spans, count) = needle.spans(resp);
                if let Some(first) = spans.first().cloned() {
                    hits.push(Hit {
                        attempt: Some(i),
                        place: Place::Response,
                        snippet: snippet(resp, &first),
                        spans,
                        count,
                    });
                }
            }
        }
        if let Some(d) = &tab.draft {
            if cancelled() {
                return SearchEnd::Cancelled;
            }
            hits.extend(request_hit(needle, d, None));
        }
        if hits.is_empty() {
            continue;
        }
        let total = hits.iter().map(|h| h.count).sum();
        hits.truncate(MAX_HITS);
        emit(TabHits {
            tab: tab.id,
            hits,
            total,
        });
    }
    SearchEnd::Done
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn attempt(req: &str, resp: Option<&str>, status: Option<u16>) -> CorpusAttempt {
        CorpusAttempt {
            request: Bytes::copy_from_slice(req.as_bytes()),
            response: resp.map(|r| Bytes::copy_from_slice(r.as_bytes())),
            not_kept_row: None,
            status,
        }
    }

    fn tab(id: u64, name: Option<&str>, host: &str, attempts: Vec<CorpusAttempt>) -> CorpusTab {
        CorpusTab {
            id: TabId(id),
            name: name.map(str::to_owned),
            host: host.to_owned(),
            draft: None,
            attempts,
        }
    }

    fn run(corpus: &Corpus, needle: &str) -> Vec<TabHits> {
        let mut out = Vec::new();
        let Some(n) = Needle::new(needle) else {
            return out;
        };
        let end = search(corpus, &n, &mut |_| None, &|| false, &mut |h| out.push(h));
        assert_eq!(end, SearchEnd::Done);
        out
    }

    fn login() -> Corpus {
        Corpus {
            tabs: vec![
                tab(
                    1,
                    None,
                    "shop.test:443",
                    vec![
                        attempt(
                            "POST /api/login HTTP/1.1\r\nHost: shop.test\r\n\r\n{\"pass\":\"hunter2\"}",
                            Some("HTTP/1.1 200 OK\r\n\r\n{\"ok\":true}"),
                            Some(200),
                        ),
                        attempt(
                            "POST /api/login HTTP/1.1\r\nHost: shop.test\r\n\r\n{\"pass\":\"x\"}",
                            Some("HTTP/1.1 401 Unauthorized\r\n\r\ninvalid credentials"),
                            Some(401),
                        ),
                    ],
                ),
                tab(
                    2,
                    Some("Admin probe"),
                    "admin.test:8443",
                    vec![attempt(
                        "GET /api/orders HTTP/1.1\r\nHost: admin.test\r\n\r\n",
                        None,
                        None,
                    )],
                ),
            ],
        }
    }

    #[test]
    fn a_body_hit_names_its_attempt_and_its_bytes() {
        let c = login();
        let out = run(&c, "HUNTER2");
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].tab, TabId(1));
        let hit = &out[0].hits[0];
        assert_eq!((hit.attempt, hit.place), (Some(0), Place::Request));
        let req = &c.tabs[0].attempts[0].request;
        assert_eq!(&req[hit.spans[0].clone()], b"hunter2");
        let s = hit.snippet.as_ref().expect("a snippet");
        assert_eq!(&s.bytes[s.mark.clone()], b"hunter2");
        // The body is one short line: shown whole from its start or cut,
        // and the flags say which.
        let line_start = req.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        let whole_head = hit.spans[0].start - line_start <= s.mark.start;
        assert_eq!(s.cut_head, !whole_head);
        assert_eq!(s.cut_tail, !req.ends_with(&s.bytes[s.mark.end..]));
        assert!(!s.bytes.contains(&b'\n'), "a snippet stays on its line");
    }

    #[test]
    fn path_host_name_status_and_response_are_places_of_their_own() {
        let c = login();
        let orders = run(&c, "orders");
        assert_eq!(orders.len(), 1);
        assert_eq!(orders[0].hits[0].place, Place::Path);
        assert!(orders[0].hits[0].snippet.is_none());
        let host = run(&c, "admin.test:8443");
        assert_eq!(host[0].hits[0].place, Place::Host);
        let name = run(&c, "probe");
        assert_eq!(
            (name[0].tab, name[0].hits[0].place),
            (TabId(2), Place::Name)
        );
        let status = run(&c, "401");
        let places: Vec<_> = status[0]
            .hits
            .iter()
            .map(|h| (h.attempt, h.place))
            .collect();
        assert_eq!(
            places,
            vec![(Some(1), Place::Status), (Some(1), Place::Response)]
        );
        let resp = run(&c, "invalid cred");
        assert_eq!(
            (resp[0].hits[0].attempt, resp[0].hits[0].place),
            (Some(1), Place::Response)
        );
    }

    #[test]
    fn a_match_in_the_path_and_elsewhere_is_a_request_hit() {
        let c = login();
        // `login` is in the path only; `shop` in the Host header only;
        // `api` in the path, `test` in the header.
        assert_eq!(run(&c, "login")[0].hits[0].place, Place::Path);
        let t = run(&c, "t");
        assert!(t[0].hits.iter().any(|h| h.place == Place::Request));
    }

    #[test]
    fn the_draft_and_a_body_kept_by_reference_are_searched() {
        let mut c = login();
        c.tabs[1].draft = Some(Bytes::from_static(b"GET /draft-only HTTP/1.1\r\n\r\n"));
        let d = run(&c, "draft-only");
        assert_eq!((d[0].tab, d[0].hits[0].attempt), (TabId(2), None));
        c.tabs[0].attempts[0].not_kept_row = Some(7);
        let n = Needle::new("whole-body-marker").expect("needle");
        let mut out = Vec::new();
        let mut asked = Vec::new();
        search(
            &c,
            &n,
            &mut |row| {
                asked.push(row);
                Some(Bytes::from_static(
                    b"HTTP/1.1 200 OK\r\n\r\nxx whole-body-marker yy",
                ))
            },
            &|| false,
            &mut |h| out.push(h),
        );
        assert_eq!(asked, vec![7]);
        assert_eq!(out[0].hits[0].place, Place::Response);
    }

    #[test]
    fn cancelling_stops_before_the_next_message() {
        let c = login();
        let n = Needle::new("a").expect("needle");
        let mut out = Vec::new();
        let end = search(&c, &n, &mut |_| None, &|| true, &mut |h| out.push(h));
        assert_eq!(end, SearchEnd::Cancelled);
        assert!(out.is_empty());
    }

    #[test]
    fn spans_are_capped_and_the_count_goes_on() {
        let big = "a".repeat(MAX_SPANS * 3);
        let n = Needle::new("a").expect("needle");
        let (spans, count) = n.spans(big.as_bytes());
        assert_eq!((spans.len(), count), (MAX_SPANS, MAX_SPANS * 3));
        assert!(Needle::new("").is_none());
        assert!(Needle::new(&"x".repeat(MAX_NEEDLE + 1)).is_none());
    }

    proptest! {
        /// Hostile bytes: nothing panics, every span is inside its message
        /// and matches the needle case-insensitively, a snippet's mark is
        /// inside the snippet.
        #[test]
        fn spans_stay_inside_hostile_messages(
            req in proptest::collection::vec(any::<u8>(), 0..400),
            resp in proptest::collection::vec(any::<u8>(), 0..400),
            needle in "[ -~]{1,6}",
        ) {
            let c = Corpus { tabs: vec![CorpusTab {
                id: TabId(1),
                name: None,
                host: String::new(),
                draft: Some(Bytes::from(req.clone())),
                attempts: vec![CorpusAttempt {
                    request: Bytes::from(req.clone()),
                    response: Some(Bytes::from(resp.clone())),
                    not_kept_row: None,
                    status: Some(200),
                }],
            }]};
            for th in run(&c, &needle) {
                for h in th.hits {
                    let hay: &[u8] = match h.place {
                        Place::Request | Place::Path => &req,
                        Place::Response => &resp,
                        _ => continue,
                    };
                    for s in &h.spans {
                        let m = hay.get(s.clone());
                        prop_assert!(m.is_some_and(|m| m.eq_ignore_ascii_case(needle.as_bytes())));
                    }
                    if let Some(sn) = h.snippet {
                        prop_assert!(sn.bytes.get(sn.mark.clone()).is_some());
                    }
                }
            }
        }
    }
}
