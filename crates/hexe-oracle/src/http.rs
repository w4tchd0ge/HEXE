//! HTTP/1 capture and the polling API, hand-rolled over a byte stream.
//!
//! The capture side keeps the request **as received** (raw bytes are the
//! evidence): it reads the head (≤64 KiB) and a `Content-Length` or chunked
//! body up to the configured cap, under an idle timeout, then answers and
//! closes. One request per connection: OAST hits are one-shot, and closing
//! keeps the state machine trivial. The answer is a fixed `200`, or the
//! custom response its client set for the payload in the request's host
//! ([`crate::responses`]).
//!
//! Requests under `/_oracle/v1/` addressed to a host that carries no payload
//! are the polling API (see [`crate::api`]); no custom response is ever sent
//! for such a path.

use std::net::SocketAddr;
use std::time::{Duration, SystemTime};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::api;
use crate::correlate;
use crate::server::Shared;
use crate::store::{Details, Hit};

/// Largest request head read.
pub const MAX_HEAD: usize = 64 << 10;
/// Most header lines parsed.
const MAX_HEADERS: usize = 200;
/// Most correlation candidates looked up per hit.
const MAX_CANDIDATES: usize = 8;

/// The fixed answer to a captured request.
pub const CAPTURE_BODY: &[u8] = b"hexe-oracle\n";

/// Most bytes read and dropped after an answer to a request that was cut.
const MAX_DRAIN: usize = 16 << 20;
/// Most rounds of percent-decoding a path is looked at in.
const MAX_DECODE: usize = 8;

/// A parsed request head (only what routing and capture need).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Head {
    /// Method.
    pub method: String,
    /// Request target as sent.
    pub target: String,
    /// Header lines (name lower-cased, value trimmed).
    pub headers: Vec<(String, Vec<u8>)>,
    /// Offset just past the blank line.
    pub end: usize,
}

impl Head {
    /// The first value of header `name` (lower case).
    pub fn header(&self, name: &str) -> Option<&[u8]> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_slice())
    }

    /// The path part of the target (before `?`).
    pub fn path(&self) -> &str {
        self.target.split('?').next().unwrap_or_default()
    }

    /// The query part of the target (after `?`).
    pub fn query(&self) -> &str {
        self.target.split_once('?').map_or("", |(_, q)| q)
    }

    /// The host the request was sent to: lower case, without its port.
    /// `None` when that is not certain: no `Host`, two different ones, or an
    /// absolute target that names another.
    pub fn request_host(&self) -> Option<String> {
        let mut hosts = self
            .headers
            .iter()
            .filter(|(n, _)| n == "host")
            .map(|(_, v)| host_name(std::str::from_utf8(v).ok()?));
        let host = hosts.next()??;
        if hosts.any(|h| h.as_ref() != Some(&host)) {
            return None;
        }
        if !self.target.starts_with('/') {
            if let Some((_, rest)) = self.target.split_once("://") {
                let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
                if host_name(authority).as_ref() != Some(&host) {
                    return None;
                }
            }
        }
        Some(host)
    }

    fn content_length(&self) -> Option<usize> {
        let v = self.header("content-length")?;
        std::str::from_utf8(v).ok()?.trim().parse().ok()
    }

    fn chunked(&self) -> bool {
        self.header("transfer-encoding").is_some_and(|v| {
            String::from_utf8_lossy(v)
                .to_ascii_lowercase()
                .contains("chunked")
        })
    }
}

/// The name in a `Host` value or an authority.
fn host_name(authority: &str) -> Option<String> {
    let name = match authority.rsplit_once(':') {
        Some((name, port)) if port.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => authority,
    };
    let name = name.strip_suffix('.').unwrap_or(name);
    let ok = !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
    ok.then(|| name.to_ascii_lowercase())
}

/// Whether `target` is a path of the polling API in any spelling: percent
/// encoded (once or more), in capitals, with doubled slashes, backslashes or
/// dot segments. A proxy in front of the server may read it differently than
/// the server does, so every such path keeps the fixed answer.
pub fn is_api_path(target: &str) -> bool {
    let path = target.split('?').next().unwrap_or_default();
    let mut path = path.as_bytes().to_vec();
    for _ in 0..MAX_DECODE {
        let api = path.split(|b| matches!(b, b'/' | b'\\')).any(|segment| {
            let name = segment.split(|b| *b == b';').next().unwrap_or_default();
            name.eq_ignore_ascii_case(b"_oracle")
        });
        if api {
            return true;
        }
        let decoded = percent_decode(&path);
        if decoded.len() == path.len() {
            return false;
        }
        path = decoded;
    }
    // Encoded deeper than anything honest is.
    true
}

fn percent_decode(s: &[u8]) -> Vec<u8> {
    let hex = |b: Option<&u8>| char::from(*b?).to_digit(16);
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while let Some(&b) = s.get(i) {
        let value = match (b, hex(s.get(i + 1)), hex(s.get(i + 2))) {
            (b'%', Some(high), Some(low)) => u8::try_from(high * 16 + low).ok(),
            _ => None,
        };
        out.push(value.unwrap_or(b));
        i += if value.is_some() { 3 } else { 1 };
    }
    out
}

/// Where the head ends (`\r\n\r\n` or a bare `\n\n`), if it does.
pub fn head_end(buf: &[u8]) -> Option<usize> {
    let crlf = buf.windows(4).position(|w| w == b"\r\n\r\n").map(|p| p + 4);
    let lf = buf.windows(2).position(|w| w == b"\n\n").map(|p| p + 2);
    match (crlf, lf) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// Parses a request head; `None` when `buf` holds no complete head or the
/// request line is not `METHOD TARGET VERSION`.
pub fn parse_head(buf: &[u8]) -> Option<Head> {
    let end = head_end(buf)?;
    let text = buf.get(..end)?;
    let mut lines = text
        .split(|b| *b == b'\n')
        .map(|l| l.strip_suffix(b"\r").unwrap_or(l));
    let start = lines.next()?;
    let mut parts = start.split(|b| *b == b' ').filter(|p| !p.is_empty());
    let method = std::str::from_utf8(parts.next()?).ok()?;
    let target = std::str::from_utf8(parts.next()?).ok()?;
    let version = parts.next()?;
    if !version.starts_with(b"HTTP/") || !method.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    let mut headers = Vec::new();
    for line in lines.take(MAX_HEADERS) {
        if line.is_empty() {
            break;
        }
        let Some(colon) = line.iter().position(|b| *b == b':') else {
            continue;
        };
        let name = String::from_utf8_lossy(&line[..colon])
            .trim()
            .to_ascii_lowercase();
        let value = line.get(colon + 1..).unwrap_or_default();
        let value = value.trim_ascii().to_vec();
        headers.push((name, value));
    }
    Some(Head {
        method: method.to_owned(),
        target: target.to_owned(),
        headers,
        end,
    })
}

/// A request as read from the wire.
#[derive(Debug, Clone, Default)]
pub struct Read {
    /// The bytes as received (at most the cap).
    pub raw: Vec<u8>,
    /// The parsed head, if one arrived.
    pub head: Option<Head>,
    /// The request was cut at the cap or ended early.
    pub truncated: bool,
}

async fn read_some<S: AsyncRead + Unpin>(
    s: &mut S,
    buf: &mut Vec<u8>,
    idle: Duration,
    room: usize,
) -> Option<usize> {
    let mut tmp = [0u8; 8192];
    let want = room.min(tmp.len());
    if want == 0 {
        return None;
    }
    match tokio::time::timeout(idle, s.read(&mut tmp[..want])).await {
        Ok(Ok(0)) | Ok(Err(_)) | Err(_) => None,
        Ok(Ok(n)) => {
            buf.extend_from_slice(&tmp[..n]);
            Some(n)
        }
    }
}

/// Reads one request: the head, then a framed body, never more than `cap`
/// of it in all (at least [`MAX_HEAD`]) and never waiting more than `idle`
/// between reads.
pub async fn read_request<S: AsyncRead + Unpin>(
    s: &mut S,
    cap: impl FnOnce(&Head) -> usize,
    idle: Duration,
) -> Read {
    let mut raw = Vec::new();
    // Where the terminator search resumes: rescanning the whole buffer after
    // every read made a head sent in one-byte segments quadratic in CPU.
    let mut scanned = 0usize;
    loop {
        // A terminator is at most 4 bytes, so it can start 3 bytes back.
        let from = scanned.saturating_sub(3);
        if raw.get(from..).and_then(head_end).is_some() {
            break;
        }
        scanned = raw.len();
        if raw.len() >= MAX_HEAD {
            return Read {
                raw,
                head: None,
                truncated: true,
            };
        }
        let room = MAX_HEAD - raw.len();
        if read_some(s, &mut raw, idle, room).await.is_none() {
            let head = parse_head(&raw);
            return Read {
                raw,
                head,
                truncated: true,
            };
        }
    }
    let head = parse_head(&raw);
    let Some(h) = &head else {
        return Read {
            raw,
            head,
            truncated: false,
        };
    };
    let cap = cap(h).max(MAX_HEAD);
    let mut truncated = false;
    if let Some(len) = h.content_length() {
        let want = h.end.saturating_add(len);
        while raw.len() < want {
            if raw.len() >= cap {
                truncated = true;
                break;
            }
            let room = want.min(cap) - raw.len();
            if read_some(s, &mut raw, idle, room).await.is_none() {
                truncated = true;
                break;
            }
        }
        // Bytes past the declared body are not part of this request.
        raw.truncate(want);
    } else if h.chunked() {
        while !raw.ends_with(b"0\r\n\r\n") {
            if raw.len() >= cap {
                truncated = true;
                break;
            }
            let room = cap - raw.len();
            if read_some(s, &mut raw, idle, room).await.is_none() {
                truncated = true;
                break;
            }
        }
    }
    raw.truncate(cap);
    Read {
        raw,
        head,
        truncated,
    }
}

/// A complete `Connection: close` response.
pub fn response(status: u16, reason: &str, content_type: &str, body: &[u8]) -> Vec<u8> {
    response_with(status, reason, content_type, "", body)
}

/// [`response`] with more header `lines`, each with its line end.
pub fn response_with(
    status: u16,
    reason: &str,
    content_type: &str,
    lines: &str,
    body: &[u8],
) -> Vec<u8> {
    let mut out = format!(
        "HTTP/1.1 {status} {reason}\r\nServer: hexe-oracle\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n{lines}Connection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    out.extend_from_slice(body);
    out
}

/// Printable ASCII of `v` (others as `?`), at most 255 chars: safe to log
/// and store as the hit's host.
pub fn printable(v: &[u8]) -> String {
    v.iter()
        .take(255)
        .map(|&b| {
            if (0x21..0x7f).contains(&b) {
                char::from(b)
            } else {
                '?'
            }
        })
        .collect()
}

/// Whether `head` is for the polling API: its path, and no payload in the
/// host it was sent to.
fn is_api(head: &Head) -> bool {
    head.path().starts_with(api::PREFIX)
        && head
            .header("host")
            .is_none_or(|h| correlate::candidates(printable(h).as_bytes(), 1).is_empty())
}

/// Reads and drops what the peer still sends: closing with unread bytes
/// resets the connection, and it would never see the answer.
async fn drain<S: AsyncRead + Unpin>(s: &mut S, idle: Duration) {
    let mut left = MAX_DRAIN;
    let mut buf = [0u8; 8192];
    while left > 0 {
        match tokio::time::timeout(idle, s.read(&mut buf)).await {
            Ok(Ok(n)) if n > 0 => left = left.saturating_sub(n),
            _ => break,
        }
    }
}

/// The custom response to `head`, with the client whose payload the host
/// names: only for a payload in the host the request was sent to, and never
/// for a path of the API.
fn custom_response(shared: &Shared, head: &Head) -> Option<(String, Vec<u8>)> {
    let responses = shared.responses.as_ref()?;
    let host = head.request_host()?;
    let (client, payload) = correlate::host_payload(&host, &shared.config.domain)?;
    if is_api_path(&head.target) || !shared.store.is_registered(&client) {
        return None;
    }
    let bytes = responses.answer(&client, &payload, &head.method)?;
    Some((client, bytes))
}

/// Serves one HTTP connection: the API or a capture.
pub async fn serve<S>(shared: &Shared, mut s: S, remote: SocketAddr, tls: bool, sni: Option<String>)
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let idle = Duration::from_secs(shared.config.limits.idle_timeout_secs.max(1));
    let cap = |head: &Head| {
        if is_api(head) {
            api::request_cap(shared, head)
        } else {
            shared.config.limits.max_http_request_bytes
        }
    };
    let read = read_request(&mut s, cap, idle).await;
    if read.raw.is_empty() {
        return;
    }
    let host = read
        .head
        .as_ref()
        .and_then(|h| h.header("host"))
        .map(printable);

    let mut cands = Vec::new();
    for text in [host.as_deref(), sni.as_deref()].into_iter().flatten() {
        cands.extend(correlate::candidates(text.as_bytes(), MAX_CANDIDATES));
    }
    if let Some(h) = &read.head {
        cands.extend(correlate::candidates(h.target.as_bytes(), MAX_CANDIDATES));
    }
    let head_bytes = read
        .raw
        .get(..read.raw.len().min(MAX_HEAD))
        .unwrap_or_default();
    cands.extend(correlate::candidates(head_bytes, MAX_CANDIDATES));
    cands.dedup();
    cands.truncate(MAX_CANDIDATES * 2);

    if let Some(head) = read.head.as_ref().filter(|h| is_api(h)) {
        let reply = api::handle(shared, head, &read, remote, tls).await;
        let _ = s.write_all(&reply).await;
        let _ = s.shutdown().await;
        if read.truncated {
            drain(&mut s, idle.min(Duration::from_secs(5))).await;
        }
        return;
    }

    let reply = match read.head.as_ref().and_then(|h| custom_response(shared, h)) {
        Some((client, bytes)) => {
            // The hit is that client's, whatever other payloads it names.
            cands.insert(0, client);
            bytes
        }
        None => response(200, "OK", "text/plain", CAPTURE_BODY),
    };
    let _ = s.write_all(&reply).await;
    let _ = s.shutdown().await;

    if shared.store.owner(&cands).is_none() {
        return;
    }
    if !shared.hit_limit.allow(remote.ip()) {
        tracing::debug!(%remote, "http hit over the rate limit; not recorded");
        return;
    }
    let shown_host = host.or(sni).unwrap_or_default();
    tracing::info!(
        %remote,
        tls,
        host = %shown_host,
        method = %read.head.as_ref().map(|h| printable(h.method.as_bytes())).unwrap_or_default(),
        bytes = read.raw.len(),
        "http interaction"
    );
    shared.store.record(
        &cands,
        Hit {
            at: SystemTime::now(),
            remote,
            host: shown_host,
            details: Details::Http {
                tls,
                request: read.raw,
                response: reply,
            },
        },
    );
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn parses_heads() {
        let h =
            parse_head(b"GET /a?b=1 HTTP/1.1\r\nHost: X.example\r\nContent-Length: 3\r\n\r\nabc")
                .unwrap();
        assert_eq!(h.method, "GET");
        assert_eq!(h.path(), "/a");
        assert_eq!(h.query(), "b=1");
        assert_eq!(h.header("host"), Some(&b"X.example"[..]));
        assert_eq!(h.content_length(), Some(3));
        assert_eq!(h.end, 59);
        assert!(parse_head(b"GET / HTTP/1.1\r\n").is_none());
        assert!(parse_head(b"\x00\x01 x y\r\n\r\n").is_none());
        let lf = parse_head(b"GET / HTTP/1.0\nHost: a\n\n").unwrap();
        assert_eq!(lf.header("host"), Some(&b"a"[..]));
    }

    #[tokio::test]
    async fn reads_framed_bodies_within_the_cap() {
        let (mut a, mut b) = tokio::io::duplex(1 << 20);
        a.write_all(b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 5\r\n\r\nhelloEXTRA")
            .await
            .unwrap();
        let r = read_request(&mut b, |_| 1 << 20, Duration::from_millis(200)).await;
        assert!(!r.truncated);
        assert!(r.raw.ends_with(b"hello"));

        let (mut a, mut b) = tokio::io::duplex(1 << 20);
        a.write_all(
            b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n",
        )
        .await
        .unwrap();
        let r = read_request(&mut b, |_| 1 << 20, Duration::from_millis(200)).await;
        assert!(!r.truncated);

        // A body larger than the cap is cut.
        let (mut a, mut b) = tokio::io::duplex(1 << 20);
        let big = vec![b'x'; 200_000];
        let head = format!("POST / HTTP/1.1\r\nContent-Length: {}\r\n\r\n", big.len());
        tokio::spawn(async move {
            let _ = a.write_all(head.as_bytes()).await;
            let _ = a.write_all(&big).await;
        });
        let r = read_request(&mut b, |_| 100_000, Duration::from_millis(500)).await;
        assert!(r.truncated);
        assert_eq!(r.raw.len(), 100_000);

        // A silent peer ends at the idle timeout.
        let (_a, mut b) = tokio::io::duplex(1024);
        let r = read_request(&mut b, |_| 1 << 20, Duration::from_millis(50)).await;
        assert!(r.raw.is_empty());
    }

    /// A reader that hands out one byte per read.
    struct Trickle(Vec<u8>, usize);

    impl AsyncRead for Trickle {
        fn poll_read(
            mut self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
            buf: &mut tokio::io::ReadBuf<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            if let Some(&b) = self.0.get(self.1) {
                buf.put_slice(&[b]);
                self.1 += 1;
            }
            std::task::Poll::Ready(Ok(()))
        }
    }

    // Regression (K3 review): the head terminator was searched from the
    // start of the buffer after every read. The incremental search must
    // still find a terminator split across reads, in either form.
    #[tokio::test]
    async fn a_head_arriving_byte_by_byte_is_read_once() {
        for head in [
            &b"GET /x HTTP/1.1\r\nHost: a\r\n\r\n"[..],
            &b"GET /x HTTP/1.0\nHost: a\n\n"[..],
        ] {
            let mut r = Trickle(head.to_vec(), 0);
            let read = read_request(&mut r, |_| 1 << 20, Duration::from_secs(1)).await;
            assert!(!read.truncated);
            assert_eq!(read.raw, head);
            assert_eq!(read.head.unwrap().header("host"), Some(&b"a"[..]));
        }
        // A full 64 KiB of head without a terminator, one byte per read,
        // ends as truncated (and in linear time).
        let mut big = b"GET / HTTP/1.1\r\nX: ".to_vec();
        big.resize(MAX_HEAD + 10, b'a');
        let mut r = Trickle(big, 0);
        let read = read_request(&mut r, |_| 1 << 20, Duration::from_secs(1)).await;
        assert!(read.truncated && read.head.is_none());
        assert_eq!(read.raw.len(), MAX_HEAD);
    }

    #[test]
    fn the_request_host_is_certain_or_none() {
        let host = |head: &str| parse_head(head.as_bytes()).unwrap().request_host();
        let some = Some("x.oast.test".to_owned());
        for head in [
            "GET / HTTP/1.1\r\nHost: x.oast.test\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: X.OAST.test.:8080\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: x.oast.test\r\nHost: x.oast.test:80\r\n\r\n",
            "GET http://x.oast.test/a HTTP/1.1\r\nHost: x.oast.test\r\n\r\n",
            "GET /?u=http://y.test/ HTTP/1.1\r\nHost: x.oast.test\r\n\r\n",
        ] {
            assert_eq!(host(head), some, "{head}");
        }
        for head in [
            "GET / HTTP/1.0\r\n\r\n",
            "GET / HTTP/1.1\r\nHost:\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: x.oast.test\r\nHost: oast.test\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: a@x.oast.test\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: x.oast.test, oast.test\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: [::1]:80\r\n\r\n",
            "GET http://oast.test/a HTTP/1.1\r\nHost: x.oast.test\r\n\r\n",
            "GET http://a@x.oast.test/a HTTP/1.1\r\nHost: x.oast.test\r\n\r\n",
        ] {
            assert_eq!(host(head), None, "{head}");
        }
    }

    #[test]
    fn api_paths_are_known_in_every_spelling() {
        for path in [
            "/_oracle/v1/health",
            "/_oracle/v1/",
            "/_oracle",
            "/_oracle/v2/x",
            "/_ORACLE/v1/health",
            "/_OrAcLe/v1/health",
            "/%5foracle/v1/health",
            "/%5Foracle/v1/health",
            "/%5f%6f%72%61%63%6c%65/v1/health",
            "/%255foracle/v1/health",
            "/%25255Foracle/v1/health",
            "/%5f%4fRACLE/v1/health",
            "//_oracle/v1/health",
            "/./_oracle/v1/health",
            "/x/../_oracle/v1/health",
            "/%2e%2e/_oracle/v1/health",
            "/%2f_oracle%2fv1%2fhealth",
            "/%252f_oracle%252fv1",
            "\\_oracle\\v1",
            "/%5c_oracle/v1",
            "/_oracle;a=b/v1/health",
            "/_oracle?x=1",
            "http://x.oast.test/_oracle/v1/health",
        ] {
            assert!(is_api_path(path), "{path}");
        }
        for path in [
            "/",
            "/oracle/v1/",
            "/_oracles/",
            "/x_oracle/",
            "/a?next=/_oracle/v1/",
            "/%",
            "/%zz",
            "/%5",
            "/100%25",
            "*",
            "",
        ] {
            assert!(!is_api_path(path), "{path}");
        }
        // Deeper than it is followed: kept away as well.
        assert!(is_api_path(&format!("/%{}5foracle/", "25".repeat(20))));
    }

    proptest! {
        /// `/_oracle/` with any of its bytes encoded, up to three times.
        #[test]
        fn an_encoded_api_path_is_known(
            encoded in proptest::collection::vec((any::<bool>(), 0usize..3, any::<bool>()), 9),
            tail in "[ -~]{0,20}",
        ) {
            let mut path = String::new();
            for (b, (encode, again, upper)) in "/_oracle/".bytes().zip(encoded) {
                if !encode {
                    path.push(char::from(b));
                    continue;
                }
                let hex = if upper { format!("{b:02X}") } else { format!("{b:02x}") };
                path.push('%');
                path.push_str(&"25".repeat(again));
                path.push_str(&hex);
            }
            prop_assert!(is_api_path(&format!("{path}{tail}")), "{}", path);
        }

        #[test]
        fn arbitrary_targets_never_panic(target in ".{0,200}", host in ".{0,60}") {
            let _ = is_api_path(&target);
            let head = Head {
                target,
                headers: vec![("host".into(), host.into_bytes())],
                ..Head::default()
            };
            let _ = head.request_host();
        }

        #[test]
        fn arbitrary_heads_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..2048)) {
            let _ = parse_head(&bytes);
            let _ = head_end(&bytes);
            let _ = printable(&bytes);
        }
    }
}
