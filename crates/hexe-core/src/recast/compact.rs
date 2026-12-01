//! What `recast.json` keeps of the responses (playtest #10, QA-2324).
//!
//! A response is kept whole in the file only while it is at most
//! [`INLINE_RESPONSE_MAX`] bytes and the file's response budget
//! ([`INLINE_RESPONSES_TOTAL`], newest attempts first) has room for it.
//! Any other response keeps only its **head** (status line and headers, at
//! most [`MAX_HEAD`] bytes) plus a [`NotKept`] marker with its size and the
//! history row that holds it whole: every attempt was recorded in the
//! project's transaction store (content-addressed blobs), so the body is
//! stored there once and referenced here, and Recast reads it back from
//! that row when it shows the attempt. Without a row (no store was open)
//! the marker says so honestly and the body is gone.
//!
//! Requests are kept whole (they are what the user edits and casts). A
//! version-2 file with whole bodies still loads as it is and is written
//! compact on its next save.

use crate::http::HttpMessage;

use super::tab::{HistoryItem, NotKept};
use super::RecastSet;

/// Largest response kept whole in `recast.json` (bytes).
pub const INLINE_RESPONSE_MAX: usize = 64 * 1024;
/// Most response bytes kept whole in one `recast.json`, newest attempts
/// first; the rest keep their head only.
pub const INLINE_RESPONSES_TOTAL: usize = 4 * 1024 * 1024;
/// Largest head kept of a response that is not kept whole.
pub const MAX_HEAD: usize = 16 * 1024;

/// The head of `msg` (through the blank line, at most [`MAX_HEAD`] bytes;
/// nothing when no head end is found within it).
pub fn head_only(msg: &HttpMessage) -> HttpMessage {
    let raw = msg.raw();
    let window = raw.get(..raw.len().min(MAX_HEAD)).unwrap_or_default();
    let end = window
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|i| i + 4)
        .or_else(|| window.windows(2).position(|w| w == b"\n\n").map(|i| i + 2))
        .unwrap_or(0);
    HttpMessage::response(raw.get(..end).unwrap_or_default().to_vec())
}

/// Keeps `msg` whole within the budget, else its head with a marker.
fn compact_slot(
    msg: &mut HttpMessage,
    marker: &mut Option<NotKept>,
    row: Option<i64>,
    budget: &mut usize,
) {
    if marker.is_some() {
        // Already head-only (loaded so, never read back): stays as it is.
        return;
    }
    let len = msg.raw().len();
    if len <= INLINE_RESPONSE_MAX && len <= *budget {
        *budget -= len;
        return;
    }
    *marker = Some(NotKept {
        len: u64::try_from(len).unwrap_or(u64::MAX),
        row,
    });
    *msg = head_only(msg);
}

fn compact_item(item: &mut HistoryItem, budget: &mut usize) {
    let rows = item.history_rows.clone();
    if let Some(r) = item.response.as_mut() {
        compact_slot(
            r,
            &mut item.response_not_kept,
            rows.first().copied(),
            budget,
        );
    }
    for (k, hop) in item.redirects.iter_mut().enumerate() {
        compact_slot(
            &mut hop.response,
            &mut hop.response_not_kept,
            rows.get(k + 1).copied(),
            budget,
        );
    }
}

/// `set` as `recast.json` keeps it (see the module docs). Cheap: message
/// bytes are shared, not copied, except for the heads cut out.
pub fn compact(set: &RecastSet) -> RecastSet {
    let mut out = set.clone();
    let mut budget = INLINE_RESPONSES_TOTAL;
    for tab in out.tabs_mut() {
        let (history, draft, draft_marker, draft_from) = tab.compact_parts();
        for item in history.iter_mut().rev() {
            compact_item(item, &mut budget);
        }
        let draft_row = draft_from
            .and_then(|i| history.get(i))
            .and_then(HistoryItem::final_row);
        if let Some(d) = draft.as_mut() {
            compact_slot(d, draft_marker, draft_row, &mut budget);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::{Scheme, Target};
    use crate::recast::RecastTab;
    use std::time::SystemTime;

    fn big(n: usize) -> HttpMessage {
        let mut raw = format!("HTTP/1.1 200 OK\r\nContent-Length: {n}\r\n\r\n").into_bytes();
        raw.resize(raw.len() + n, b'x');
        HttpMessage::response(raw)
    }

    fn tab_with(responses: &[usize], rows: bool) -> RecastTab {
        let target = Target::new(Scheme::Http, "a.test".to_owned(), 80);
        let mut tab = RecastTab::from_message(
            HttpMessage::request(b"GET / HTTP/1.1\r\nHost: a.test\r\n\r\n".to_vec()),
            target.clone(),
        );
        for (i, n) in responses.iter().enumerate() {
            let mut item =
                HistoryItem::new(SystemTime::now(), target.clone(), tab.request().clone());
            item.response = Some(big(*n));
            if rows {
                item.history_rows = vec![i64::try_from(i).unwrap_or(0) + 100];
            }
            tab.push_item(item);
        }
        tab
    }

    #[test]
    fn a_large_body_keeps_its_head_and_a_reference() {
        let mut set = RecastSet::new();
        set.open(tab_with(&[20 * 1024 * 1024, 300], true));
        let c = compact(&set);
        let h = c.tabs()[0].history();
        let marker = h[0].response_not_kept.expect("marked");
        assert_eq!(marker.row, Some(100));
        assert!(marker.len > 20 * 1024 * 1024);
        let head = h[0].response.as_ref().unwrap();
        assert!(head.raw().ends_with(b"\r\n\r\n"));
        assert_eq!(head.status_code(), Some(200));
        // The small one stays whole.
        assert!(h[1].response_not_kept.is_none());
        assert!(h[1].response.as_ref().unwrap().raw().len() > 300);
        // The original is untouched (bytes shared, not moved).
        assert!(
            set.tabs()[0].history()[0]
                .response
                .as_ref()
                .unwrap()
                .raw()
                .len()
                > 20 * 1024 * 1024
        );
    }

    #[test]
    fn the_budget_keeps_the_newest_whole() {
        let n = INLINE_RESPONSE_MAX - 100;
        let count = INLINE_RESPONSES_TOTAL / n + 4;
        let mut set = RecastSet::new();
        set.open(tab_with(&vec![n; count], false));
        let c = compact(&set);
        let h = c.tabs()[0].history();
        assert!(
            h.last().unwrap().response_not_kept.is_none(),
            "newest whole"
        );
        let cut = h.iter().filter(|i| i.response_not_kept.is_some()).count();
        assert!(cut >= 4, "{cut}");
        // No row: the marker says so.
        assert!(h[0].response_not_kept.unwrap().row.is_none());
    }

    #[test]
    fn head_only_never_panics_on_odd_bytes() {
        for raw in [
            &b""[..],
            b"garbage",
            b"HTTP/1.1 200 OK\n\nbody",
            b"\r\n\r\n",
        ] {
            let _ = head_only(&HttpMessage::response(raw.to_vec()));
        }
        let no_end = HttpMessage::response(vec![b'a'; MAX_HEAD * 2]);
        assert!(head_only(&no_end).raw().is_empty());
    }
}
