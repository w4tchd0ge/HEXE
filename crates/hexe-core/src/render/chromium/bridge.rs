//! The CDP bridge (R5, design §4.6.4): Chromium speaks CDP over
//! `--remote-debugging-pipe` (NUL-terminated JSON on its fds 3/4) from
//! inside its network namespace; chromiumoxide speaks CDP over a
//! WebSocket. The bridge serves exactly one WebSocket session on
//! `127.0.0.1:<random port>` and relays messages both ways.
//!
//! Hardening: the path carries a 128-bit random token
//! (`/devtools/browser/<token>`); a request with another path, an
//! `Origin` header (a web page on this machine) or no WebSocket key is
//! refused; the listener closes after the first session, so nobody else
//! can attach. Message sizes are capped both ways; a frame or message over
//! the cap ends the session (the browser is then restarted).

use std::io;
use std::time::Duration;

use base64::Engine as _;
use sha1::{Digest, Sha1};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::websocket::frame::{apply_mask, encode_frame, parse_header};
use crate::websocket::Opcode;

/// Largest message from hexe to the browser, bytes.
pub const MAX_TO_BROWSER: usize = 16 * 1024 * 1024;

/// Largest message from the browser to hexe, bytes (a full-page PNG
/// screenshot in base64 inside JSON).
pub const MAX_FROM_BROWSER: usize = 256 * 1024 * 1024;

/// Longest WebSocket handshake request, bytes.
const MAX_HANDSHAKE: usize = 8 * 1024;

/// How long the client has to connect and finish the handshake.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

/// RFC 6455 §1.3.
const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// A running bridge.
#[derive(Debug)]
pub struct Bridge {
    /// The URL chromiumoxide connects to.
    pub url: String,
    task: JoinHandle<()>,
}

impl Bridge {
    /// True once the session ended (either side closed or failed).
    pub fn is_finished(&self) -> bool {
        self.task.is_finished()
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// A fresh random token, hex.
fn token() -> io::Result<String> {
    use ring::rand::SecureRandom as _;
    let mut b = [0u8; 16];
    ring::rand::SystemRandom::new()
        .fill(&mut b)
        .map_err(|_| io::Error::other("no system randomness"))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// Starts a bridge relaying to the browser's CDP pipe: `from_browser` is
/// its fd 4 (our read side), `to_browser` its fd 3.
pub async fn start<R, W>(from_browser: R, to_browser: W) -> io::Result<Bridge>
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let port = listener.local_addr()?.port();
    let token = token()?;
    let path = format!("/devtools/browser/{token}");
    let url = format!("ws://127.0.0.1:{port}{path}");
    let task = tokio::spawn(async move {
        let session = tokio::time::timeout(CONNECT_TIMEOUT, accept_one(&listener, &path)).await;
        // Nobody else may attach.
        drop(listener);
        let Ok(Some(stream)) = session else {
            tracing::debug!("CDP bridge: no client connected");
            return;
        };
        relay(stream, from_browser, to_browser).await;
    });
    Ok(Bridge { url, task })
}

/// Accepts connections until one completes a valid handshake for `path`.
async fn accept_one(listener: &TcpListener, path: &str) -> Option<TcpStream> {
    loop {
        let (mut stream, peer) = listener.accept().await.ok()?;
        if !peer.ip().is_loopback() {
            continue;
        }
        match handshake(&mut stream, path).await {
            Ok(()) => return Some(stream),
            Err(e) => tracing::debug!(%e, "CDP bridge: handshake refused"),
        }
    }
}

/// Reads the HTTP upgrade request and answers 101, or refuses with 403.
async fn handshake(stream: &mut TcpStream, path: &str) -> io::Result<()> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    let head_end = loop {
        if let Some(i) = find(&buf, b"\r\n\r\n") {
            break i;
        }
        if buf.len() > MAX_HANDSHAKE {
            return Err(io::Error::other("handshake too long"));
        }
        let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut chunk))
            .await
            .map_err(|_| io::Error::other("handshake timed out"))??;
        if n == 0 {
            return Err(io::Error::other("closed during handshake"));
        }
        buf.extend_from_slice(chunk.get(..n).unwrap_or_default());
    };
    let head = String::from_utf8_lossy(buf.get(..head_end).unwrap_or_default()).into_owned();
    match check_request(&head, path) {
        Ok(key) => {
            let resp = format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n\
                 Connection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
                accept_key(&key)
            );
            stream.write_all(resp.as_bytes()).await
        }
        Err(why) => {
            let _ = stream
                .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
                .await;
            Err(io::Error::other(why))
        }
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Checks an upgrade request head for `path`; returns its
/// `Sec-WebSocket-Key`.
pub fn check_request(head: &str, path: &str) -> Result<String, &'static str> {
    let mut lines = head.split("\r\n");
    let start = lines.next().unwrap_or_default();
    let mut parts = start.split(' ');
    if parts.next() != Some("GET") || parts.next() != Some(path) {
        return Err("wrong method or path");
    }
    let mut key = None;
    let mut upgrade = false;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match name.trim().to_ascii_lowercase().as_str() {
            "origin" => return Err("Origin header (a web page) refused"),
            "sec-websocket-key" if !value.is_empty() => key = Some(value.to_owned()),
            "upgrade" => upgrade = value.eq_ignore_ascii_case("websocket"),
            _ => {}
        }
    }
    if !upgrade {
        return Err("not a WebSocket upgrade");
    }
    key.ok_or("no Sec-WebSocket-Key")
}

/// `Sec-WebSocket-Accept` for `key`.
pub fn accept_key(key: &str) -> String {
    let mut h = Sha1::new();
    h.update(key.as_bytes());
    h.update(WS_GUID.as_bytes());
    base64::engine::general_purpose::STANDARD.encode(h.finalize())
}

/// Relays until either side ends.
async fn relay<R, W>(stream: TcpStream, from_browser: R, to_browser: W)
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let _ = stream.set_nodelay(true);
    let (rd, mut wr) = stream.into_split();
    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(64);
    let writer = async move {
        while let Some(frame) = rx.recv().await {
            if wr.write_all(&frame).await.is_err() {
                break;
            }
        }
    };
    let to_browser = ws_to_pipe(rd, to_browser, tx.clone());
    let from_browser = pipe_to_ws(from_browser, tx);
    tokio::select! {
        () = writer => {}
        r = to_browser => if let Err(e) = r { tracing::debug!(%e, "CDP bridge: client side ended") },
        r = from_browser => if let Err(e) = r { tracing::debug!(%e, "CDP bridge: browser side ended") },
    }
}

/// Client frames → NUL-terminated messages on the browser's fd 3.
async fn ws_to_pipe<R, W>(mut rd: R, mut pipe: W, tx: mpsc::Sender<Vec<u8>>) -> io::Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut buf: Vec<u8> = Vec::new();
    let mut message: Vec<u8> = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        let Some((header, payload)) = next_frame(&mut buf)? else {
            let n = rd.read(&mut chunk).await?;
            if n == 0 {
                return Ok(());
            }
            buf.extend_from_slice(chunk.get(..n).unwrap_or_default());
            continue;
        };
        match header {
            Opcode::Text | Opcode::Binary | Opcode::Continuation => {
                let (fin, data) = payload;
                if message.len() + data.len() > MAX_TO_BROWSER {
                    return Err(io::Error::other("message to the browser over the cap"));
                }
                message.extend_from_slice(&data);
                if fin {
                    // The pipe protocol ends a message with NUL; JSON has
                    // none, so one inside would split it: refuse.
                    if message.contains(&0) {
                        return Err(io::Error::other("NUL inside a CDP message"));
                    }
                    message.push(0);
                    pipe.write_all(&message).await?;
                    pipe.flush().await?;
                    message.clear();
                }
            }
            Opcode::Ping => {
                let pong = encode_frame(true, 0, Opcode::Pong, None, &payload.1);
                if tx.send(pong).await.is_err() {
                    return Ok(());
                }
            }
            Opcode::Pong => {}
            Opcode::Close | Opcode::Reserved(_) => {
                let _ = tx
                    .send(encode_frame(true, 0, Opcode::Close, None, &[]))
                    .await;
                return Ok(());
            }
        }
    }
}

/// A client frame: opcode, then FIN and the unmasked payload.
type Frame = (Opcode, (bool, Vec<u8>));

/// The next complete client frame in `buf` (removed from it). `Ok(None)`:
/// more bytes needed.
fn next_frame(buf: &mut Vec<u8>) -> io::Result<Option<Frame>> {
    let Some(h) = parse_header(buf).map_err(|e| io::Error::other(e.to_string()))? else {
        return Ok(None);
    };
    if h.len > MAX_TO_BROWSER as u64 {
        return Err(io::Error::other("frame over the cap"));
    }
    if h.rsv != 0 {
        return Err(io::Error::other("RSV bits set (no extension negotiated)"));
    }
    // Under the cap checked above, so it fits usize.
    let total = h.header_len + h.len as usize;
    if buf.len() < total {
        return Ok(None);
    }
    let mut payload = buf.get(h.header_len..total).unwrap_or_default().to_vec();
    if let Some(m) = h.mask {
        apply_mask(&mut payload, m, 0);
    }
    buf.drain(..total);
    Ok(Some((h.opcode, (h.fin, payload))))
}

/// NUL-terminated messages from the browser's fd 4 → text frames.
async fn pipe_to_ws<R>(mut pipe: R, tx: mpsc::Sender<Vec<u8>>) -> io::Result<()>
where
    R: AsyncRead + Unpin,
{
    let mut message: Vec<u8> = Vec::new();
    let mut chunk = vec![0u8; 256 * 1024];
    loop {
        let n = pipe.read(&mut chunk).await?;
        if n == 0 {
            let _ = tx
                .send(encode_frame(true, 0, Opcode::Close, None, &[]))
                .await;
            return Ok(());
        }
        let mut rest = chunk.get(..n).unwrap_or_default();
        while let Some(i) = rest.iter().position(|b| *b == 0) {
            let (part, tail) = rest.split_at(i);
            if message.len() + part.len() > MAX_FROM_BROWSER {
                return Err(io::Error::other("message from the browser over the cap"));
            }
            message.extend_from_slice(part);
            let frame = encode_frame(true, 0, Opcode::Text, None, &message);
            message.clear();
            if tx.send(frame).await.is_err() {
                return Ok(());
            }
            rest = tail.get(1..).unwrap_or_default();
        }
        if message.len() + rest.len() > MAX_FROM_BROWSER {
            return Err(io::Error::other("message from the browser over the cap"));
        }
        message.extend_from_slice(rest);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;

    type Ws = tokio_tungstenite::WebSocketStream<TcpStream>;

    /// A WebSocket client for `url` (`ws://127.0.0.1:<port>/…`).
    async fn connect(url: &str) -> Result<Ws, String> {
        let host = url
            .strip_prefix("ws://")
            .and_then(|r| r.split('/').next())
            .ok_or("bad url")?;
        let tcp = TcpStream::connect(host).await.map_err(|e| e.to_string())?;
        tokio_tungstenite::client_async(url, tcp)
            .await
            .map(|(ws, _)| ws)
            .map_err(|e| e.to_string())
    }

    #[test]
    fn accept_key_matches_rfc_6455() {
        // RFC 6455 §1.3's example.
        assert_eq!(
            accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }

    #[test]
    fn requests_are_checked() {
        let ok = "GET /devtools/browser/t HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\n\
                  Connection: Upgrade\r\nSec-WebSocket-Key: abc\r\nSec-WebSocket-Version: 13";
        assert_eq!(check_request(ok, "/devtools/browser/t"), Ok("abc".into()));
        assert!(check_request(ok, "/devtools/browser/u").is_err());
        let origin = format!("{ok}\r\nOrigin: http://evil.example");
        assert!(check_request(&origin, "/devtools/browser/t").is_err());
        let post = ok.replacen("GET", "POST", 1);
        assert!(check_request(&post, "/devtools/browser/t").is_err());
        let no_key = ok.replace("Sec-WebSocket-Key: abc\r\n", "");
        assert!(check_request(&no_key, "/devtools/browser/t").is_err());
        let no_upgrade = ok.replace("Upgrade: websocket\r\n", "");
        assert!(check_request(&no_upgrade, "/devtools/browser/t").is_err());
    }

    /// The bridge relays both ways, NUL-framed on the pipe side, refuses a
    /// wrong token and serves only one session.
    #[tokio::test]
    async fn relays_messages_and_serves_one_session() {
        let (browser_out, ours_in) = tokio::io::duplex(1 << 20);
        let (ours_out, mut browser_in) = tokio::io::duplex(1 << 20);
        let bridge = start(ours_in, ours_out).await.unwrap();
        // A wrong token is refused.
        let wrong = bridge.url.rsplit_once('/').unwrap().0.to_owned() + "/nope";
        assert!(connect(&wrong).await.is_err());
        let mut ws = connect(&bridge.url).await.unwrap();
        ws.send(Message::text(r#"{"id":1,"method":"Browser.getVersion"}"#))
            .await
            .unwrap();
        ws.send(Message::text(r#"{"id":2}"#)).await.unwrap();
        let mut got = vec![0u8; 64];
        let mut seen = Vec::new();
        while seen.iter().filter(|b| **b == 0).count() < 2 {
            let n = browser_in.read(&mut got).await.unwrap();
            seen.extend_from_slice(&got[..n]);
        }
        assert_eq!(
            seen,
            b"{\"id\":1,\"method\":\"Browser.getVersion\"}\0{\"id\":2}\0"
        );
        // Browser → client: two messages in one write, one split.
        let mut browser_out = browser_out;
        browser_out
            .write_all(b"{\"id\":1,\"result\":{}}\0{\"method\":")
            .await
            .unwrap();
        browser_out.write_all(b"\"X\"}\0").await.unwrap();
        let a = ws.next().await.unwrap().unwrap();
        let b = ws.next().await.unwrap().unwrap();
        assert_eq!(a, Message::text(r#"{"id":1,"result":{}}"#));
        assert_eq!(b, Message::text(r#"{"method":"X"}"#));
        // A second client cannot attach.
        assert!(connect(&bridge.url).await.is_err());
        // The browser going away closes the session.
        drop(browser_out);
        let end = ws.next().await;
        assert!(
            matches!(end, Some(Ok(Message::Close(_))) | None | Some(Err(_))),
            "{end:?}"
        );
    }

    #[tokio::test]
    async fn oversized_frames_end_the_session() {
        let (_browser_out, ours_in) = tokio::io::duplex(1024);
        let (ours_out, _browser_in) = tokio::io::duplex(1024);
        let bridge = start(ours_in, ours_out).await.unwrap();
        let mut ws = connect(&bridge.url).await.unwrap();
        // Header claiming a frame over the cap; the bridge ends the session.
        let _ = ws
            .send(Message::binary(vec![b'x'; MAX_TO_BROWSER + 1]))
            .await;
        let end = tokio::time::timeout(Duration::from_secs(10), ws.next()).await;
        assert!(end.is_ok(), "the session ends");
        tokio::time::timeout(Duration::from_secs(10), async {
            while !bridge.is_finished() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    }

    #[test]
    fn frames_are_parsed_across_reads() {
        let f = encode_frame(true, 0, Opcode::Text, Some([9, 8, 7, 6]), b"hello");
        let mut buf = f[..4].to_vec();
        assert!(next_frame(&mut buf).unwrap().is_none());
        buf.extend_from_slice(&f[4..]);
        buf.extend_from_slice(&f[..2]);
        let (op, (fin, p)) = next_frame(&mut buf).unwrap().unwrap();
        assert_eq!((op, fin, p.as_slice()), (Opcode::Text, true, &b"hello"[..]));
        assert_eq!(buf.len(), 2);
        let rsv = encode_frame(true, 0b100, Opcode::Text, Some([1, 2, 3, 4]), b"x");
        assert!(next_frame(&mut rsv.clone()).is_err());
    }
}
