//! Cast Settings unit tests: what a selection is, the overviews, the views'
//! rows, and the bounded decode (UI thread for small selections, a
//! debounced worker job for large ones, dropped when stale).

use std::time::{Duration, Instant};

use hexe_core::http::{HttpMessage, Span};
use hexe_core::recast::{ProtocolPreference, RedirectPolicy, TabOptions};
use hexe_core::transmuter::Transform;

use super::*;

const SEARCH: &[u8] =
    b"GET /search?q=%3Cscript%3E&sort=price HTTP/1.1\r\nHost: 127.0.0.1:9000\r\nCookie: sid=c0ffee1234\r\n\r\n";

fn search() -> HttpMessage {
    HttpMessage::request(SEARCH.to_vec())
}

fn span_of(msg: &HttpMessage, needle: &[u8]) -> Span {
    let at = msg
        .as_bytes()
        .windows(needle.len())
        .position(|w| w == needle)
        .unwrap_or(0);
    Span::new(at, at + needle.len())
}

fn subject<'a>(req: &'a HttpMessage, sel: Option<Span>) -> Subject<'a> {
    Subject {
        request: Some(req),
        response: None,
        selection: sel.map(|span| Sel {
            side: Side::Request,
            span,
            msg: req,
        }),
        request_editable: true,
        elapsed: None,
        sending: false,
        error: None,
        options: None,
        https: false,
        follow_offered: false,
        redirect_held: None,
        focus: Side::Request,
    }
}

fn text(rows: &[Row]) -> String {
    rows.iter()
        .map(|r| {
            let cells: String = r.cells.iter().map(|c| c.text.as_str()).collect();
            format!("{} | {cells}", r.label)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn a_selection_names_its_length_position_and_taxonomy() {
    let req = search();
    let span = span_of(&req, b"%3Cscript%3E");
    let f = facts(&Sel {
        side: Side::Request,
        span,
        msg: &req,
    });
    assert_eq!((f.len, f.line, f.col), (12, 1, 15));
    assert_eq!(f.what, "param.value q");
    let partly = facts(&Sel {
        side: Side::Request,
        span: Span::new(span.start - 2, span.start + 3),
        msg: &req,
    });
    assert_eq!(partly.what, "partly param.value q");
    let none = facts(&Sel {
        side: Side::Request,
        span: Span::new(0, 3),
        msg: &req,
    });
    assert_eq!(none.what, "not an insertion point");
    let host = facts(&Sel {
        side: Side::Request,
        span: span_of(&req, b"127.0.0.1:9000"),
        msg: &req,
    });
    assert_eq!((host.line, host.what.as_str()), (2, "header:Host Host"));
}

#[test]
fn the_selection_view_lists_layers_and_ends_in_nothing_left() {
    let req = search();
    let span = span_of(&req, b"%3Cscript%3E");
    let mut p = Pane {
        open: true,
        ..Pane::default()
    };
    let s = subject(&req, Some(span));
    assert_eq!(p.sync(&s, Instant::now()), None, "decoded on the UI thread");
    assert_eq!(p.view(&s), View::Selection);
    let rows = text(&p.rows(View::Selection, &s, Some("F9"), None));
    assert!(
        rows.contains("Selection | 12 B · line 1, col 15 · param.value q"),
        "{rows}"
    );
    assert!(rows.contains("as sent | %3Cscript%3E"), "{rows}");
    assert!(
        rows.contains("url-decode | <script>   8 B · nothing left to decode"),
        "{rows}"
    );
    assert!(
        rows.contains("[ Edit decoded ]  [ Transmute… ]  [ Copy decoded ]"),
        "{rows}"
    );
    assert!(rows.contains("Query 2 | q = <script>"), "{rows}");
    assert!(rows.contains(" | sort = price"), "{rows}");
    assert!(rows.contains("Cookies 1 | sid = c0ffee1234"), "{rows}");
    assert!(rows.contains("Headers 2 | Host: 127.0.0.1:9000"), "{rows}");
    assert!(rows.contains(" | Cookie: sid=c0ffee1234"), "{rows}");
    assert!(rows.contains("F9 reveals them"), "{rows}");
    assert!(rows.contains("HEXE encodes it back the same way"), "{rows}");
    assert_eq!(p.marked_layer(), Some(0));
}

#[test]
fn overview_rows_select_their_spans() {
    let req = search();
    let mut p = Pane {
        open: true,
        ..Pane::default()
    };
    let s = subject(&req, None);
    p.sync(&s, Instant::now());
    assert_eq!(p.view(&s), View::Request, "automatic: request");
    let rows = p.rows(View::Request, &s, None, None);
    let selects: Vec<&[u8]> = rows
        .iter()
        .filter_map(|r| match r.act {
            Some(RowAct::Select(Side::Request, sp)) => Some(req.span_bytes(sp)),
            _ => None,
        })
        .collect();
    assert_eq!(
        selects,
        vec![
            &b"%3Cscript%3E"[..],
            b"price",
            b"c0ffee1234",
            b"127.0.0.1:9000",
            b"sid=c0ffee1234",
        ]
    );
    // The cursor walks the selectable rows only.
    p.move_cursor(&rows, true);
    let at = p
        .cursor_row(&rows)
        .and_then(|i| rows.get(i))
        .and_then(|r| r.act.clone());
    assert!(matches!(at, Some(RowAct::Select(_, sp)) if req.span_bytes(sp) == b"price"));
}

#[test]
fn the_response_view_names_no_cookie_values() {
    let resp = HttpMessage::response(
        b"HTTP/1.1 302 Found\r\nLocation: /login\r\nSet-Cookie: sid=SECRET; HttpOnly; Secure\r\nContent-Type: text/html\r\nContent-Length: 38\r\n\r\n<html><title>Sign in</title></html>\r\n\r\n"
            .to_vec(),
    );
    let o = response_overview(&resp);
    assert_eq!(o.status, Some((302, "Found".to_owned())));
    assert_eq!(o.location.as_deref(), Some("/login"));
    assert_eq!(o.title.as_deref(), Some("Sign in"));
    assert_eq!(o.set_cookies.len(), 1);
    assert!(!o.set_cookies[0].contains("SECRET"), "{:?}", o.set_cookies);
    assert!(o.set_cookies[0].contains("HttpOnly"), "{:?}", o.set_cookies);
    let req = search();
    let mut p = Pane {
        open: true,
        ..Pane::default()
    };
    let mut s = subject(&req, None);
    s.response = Some(&resp);
    s.follow_offered = true;
    s.focus = Side::Response;
    p.sync(&s, Instant::now());
    assert_eq!(p.view(&s), View::Response);
    let rows = p.rows(View::Response, &s, None, None);
    let t = text(&rows);
    assert!(t.contains("Status | 302 Found"), "{t}");
    assert!(
        t.contains("Redirect | → /login  [ Follow redirect ]"),
        "{t}"
    );
    assert!(rows
        .iter()
        .any(|r| r.act == Some(RowAct::Run(Action::RecastFollowRedirect))));
}

#[test]
fn the_options_view_says_what_http2_can_do_here() {
    let req = search();
    let mut opts = TabOptions::default();
    let mut s = subject(&req, None);
    s.options = Some(&opts);
    let t = text(&options_rows(&s));
    assert!(t.contains("HTTP version | HTTP/1.1  HTTP/2"), "{t}");
    assert!(t.contains("as the request line says"), "{t}");
    assert!(t.contains("Follow redirects | on  off"), "{t}");
    assert!(t.contains("a 3xx offers [ Follow redirect ]"), "{t}");
    opts.protocol = ProtocolPreference::Http2;
    opts.follow_redirects = RedirectPolicy::Always;
    let mut s = subject(&req, None);
    s.options = Some(&opts);
    let t = text(&options_rows(&s));
    assert!(t.contains("HTTP/2 needs https"), "{t}");
    assert!(t.contains("followed directly · at most 10 hops"), "{t}");
    s.https = true;
    let t = text(&options_rows(&s));
    assert!(t.contains("falls back to HTTP/1.1"), "{t}");
    assert!(wants_h2(&opts, Some(&req)));
    assert!(follows(&opts));
}

#[test]
fn a_large_selection_decodes_on_a_worker_after_a_debounce_and_stale_answers_drop() {
    let body = Transform::Base64Encode {
        variant: hexe_core::transmuter::Base64Variant::Standard,
    }
    .apply(&vec![b'a'; 8 * 1024])
    .unwrap_or_default();
    let mut raw = b"POST / HTTP/1.1\r\nHost: a\r\n\r\n".to_vec();
    let start = raw.len();
    raw.extend_from_slice(&body);
    let req = HttpMessage::request(raw);
    let span = Span::new(start, req.len());
    let mut p = Pane {
        open: true,
        ..Pane::default()
    };
    let t0 = Instant::now();
    let s = subject(&req, Some(span));
    assert_eq!(p.sync(&s, t0), None, "waits for the selection to settle");
    assert!(matches!(p.decode.0, Decode::Waiting { .. }));
    assert_eq!(p.deadline(), Some(t0 + DEBOUNCE));
    let job = p.sync(&s, t0 + DEBOUNCE);
    assert_eq!(job.as_deref().map(<[u8]>::len), Some(body.len()));
    p.started(Some(7), job.unwrap_or_default(), t0 + DEBOUNCE);
    let rows = text(&p.rows(
        View::Selection,
        &s,
        None,
        Some(t0 + DEBOUNCE + PENDING_SHOWN),
    ));
    assert!(rows.contains("decoding…"), "{rows}");
    // An answer for another request is not this selection's.
    assert!(!p.decoded(6, &[Transform::Base64Decode], &[]));
    let out = Transform::Base64Decode.apply(&body).unwrap_or_default();
    assert!(p.decoded(7, &[Transform::Base64Decode], &[out]));
    let rows = text(&p.rows(View::Selection, &s, None, None));
    assert!(rows.contains("base64-decode"), "{rows}");
    // Over the input cap: never decoded.
    let huge = HttpMessage::request(vec![b'x'; selection::MAX_INPUT + 10]);
    let s = subject(&huge, Some(Span::new(0, huge.len())));
    p.sync(&s, t0);
    assert!(matches!(p.decode.0, Decode::TooLarge { .. }));
    let rows = text(&p.rows(View::Selection, &s, None, None));
    assert!(rows.contains("Too large to decode here"), "{rows}");
}

#[test]
fn hostile_names_and_values_are_escaped_and_bounded() {
    let mut raw = b"GET /?a\xe2\x80\xaeb=\x1b[31m HTTP/1.1\r\nX-\xff: v\r\nCookie: n=".to_vec();
    raw.extend(std::iter::repeat_n(b'z', 100_000));
    raw.extend_from_slice(b"\r\n\r\n");
    let req = HttpMessage::request(raw);
    let o = request_overview(&req);
    let all: String = o
        .query
        .iter()
        .chain(&o.cookies)
        .chain(&o.headers)
        .map(|i| format!("{}{}", i.name, i.value))
        .collect();
    assert!(
        !all.contains('\u{202e}') && !all.contains('\x1b'),
        "{all:?}"
    );
    assert!(
        all.contains("\\u{202e}") && all.contains("\\x1b"),
        "{all:?}"
    );
    assert!(o.cookies.iter().all(|c| c.value.chars().count() <= 61));
    // A message over the overview cap is read in part, never panicking.
    let big = HttpMessage::request(vec![b'a'; OVERVIEW_CAP + 5]);
    assert!(request_overview(&big).cut);
    assert!(response_overview(&HttpMessage::response(vec![0xff; 64]))
        .status
        .is_none());
    let _ = Duration::ZERO;
}

/// PLAYTESTFIX-8: a value the overview read only in part is listed, not
/// edited: Enter would replace that part and leave the rest behind it.
#[test]
fn a_value_cut_by_the_overview_cap_has_no_field() {
    let head = "POST / HTTP/1.1\r\nContent-Type: application/x-www-form-urlencoded\r\n\r\na=1&b=";
    let mut raw = head.as_bytes().to_vec();
    // `b` starts a little before the cap and runs over it.
    raw.splice(
        head.len() - 2..head.len() - 2,
        std::iter::once(b'p').chain(std::iter::repeat_n(b'p', OVERVIEW_CAP - head.len() - 600)),
    );
    raw.resize(OVERVIEW_CAP + 500, b'v');
    let o = request_overview(&HttpMessage::request(raw));
    assert!(o.cut);
    let whole = o.body.iter().find(|i| i.name == "a");
    assert!(whole.is_some_and(|i| i.edit.is_some()), "{:?}", o.body);
    let last = o.body.last().map(|i| (i.span.end, i.edit.is_some()));
    if o.body.len() > 1 {
        assert_eq!(last, Some((OVERVIEW_CAP, false)));
    }
}
