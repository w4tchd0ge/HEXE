//! The bridge's WebSocket server side: the upgrade request and text messages.
//!
//! Built on HEXE's own frame codec ([`crate::websocket::frame`]), like the CDP
//! bridge (`render/chromium/bridge.rs`), so the release binary gains no
//! WebSocket library. Deliberately small: text messages only, client frames
//! must be masked, no extensions, every message capped at [`MAX_MESSAGE`].

use std::io;
use std::time::Duration;

use base64::Engine as _;
use sha1::{Digest, Sha1};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::websocket::frame::{apply_mask, encode_frame, parse_header, MAX_CONTROL_PAYLOAD};
use crate::websocket::Opcode;

use super::protocol::MAX_FRAME;

/// Largest text message accepted (the protocol's frame cap).
pub const MAX_MESSAGE: usize = MAX_FRAME;
/// Largest message before the handshake ends (`hello` is far smaller): an
/// unauthenticated peer cannot make HEXE buffer more than this.
pub const MAX_PRE_AUTH_MESSAGE: usize = 4 * 1024;
/// Longest upgrade request head, bytes.
pub const MAX_HEAD: usize = 8 * 1024;
/// How long a client has to send its upgrade request.
pub const HEAD_TIMEOUT: Duration = Duration::from_secs(5);
/// Longest a frame may take to write before the peer counts as gone.
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(5);

/// Close codes the bridge sends (RFC 6455 §7.4; 4xxx are the bridge's own).
pub mod close {
    /// Normal closure.
    pub const NORMAL: u16 = 1000;
    /// Going away (HEXE stops the bridge, or a newer connection replaced this one).
    pub const GOING_AWAY: u16 = 1001;
    /// Protocol error (unmasked, reserved opcode, RSV bits).
    pub const PROTOCOL: u16 = 1002;
    /// A binary message.
    pub const UNSUPPORTED_DATA: u16 = 1003;
    /// Text that is not UTF-8.
    pub const INVALID_DATA: u16 = 1007;
    /// Over [`super::MAX_MESSAGE`].
    pub const TOO_BIG: u16 = 1009;
    /// No common protocol version.
    pub const UNSUPPORTED_VERSION: u16 = 4001;
    /// Handshake failed (bad MAC, no hello in time).
    pub const UNAUTHORIZED: u16 = 4003;
}

/// The parts of an upgrade request the bridge looks at.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UpgradeHead {
    /// Every `Host` value.
    pub hosts: Vec<Vec<u8>>,
    /// Every `Origin` value.
    pub origins: Vec<Vec<u8>>,
    /// `Sec-WebSocket-Key`.
    pub key: Option<String>,
}

/// Parse an upgrade request head (without the final blank line).
///
/// Refuses anything that is not `GET <path> HTTP/1.1` with `Upgrade:
/// websocket`, `Sec-WebSocket-Version: 13` and a key. `Host` and `Origin` are
/// collected, not judged: that is [`super::gate::check_upgrade`]'s job.
pub fn parse_upgrade(head: &[u8]) -> Result<UpgradeHead, &'static str> {
    let mut lines = head
        .split(|b| *b == b'\n')
        .map(|l| l.strip_suffix(b"\r").unwrap_or(l));
    let start = lines.next().unwrap_or_default();
    let parts: Vec<&[u8]> = start.split(|b| *b == b' ').collect();
    match parts.as_slice() {
        [b"GET", path, b"HTTP/1.1"] if path.first() == Some(&b'/') => {}
        _ => return Err("not a GET /… HTTP/1.1 request"),
    }
    let mut out = UpgradeHead::default();
    let (mut upgrade, mut version, mut connection) = (0u8, 0u8, false);
    for line in lines {
        let Some(colon) = line.iter().position(|b| *b == b':') else {
            return Err("malformed header line");
        };
        let (name, value) = (&line[..colon], line[colon + 1..].trim_ascii());
        match name.to_ascii_lowercase().as_slice() {
            b"host" => out.hosts.push(value.to_vec()),
            b"origin" => out.origins.push(value.to_vec()),
            // Repeated upgrade headers are refused, not resolved.
            b"upgrade" if value.eq_ignore_ascii_case(b"websocket") => upgrade += 1,
            b"upgrade" => upgrade = u8::MAX,
            b"sec-websocket-version" if value == b"13" => version += 1,
            b"sec-websocket-version" => version = u8::MAX,
            b"connection" => {
                connection |= value
                    .split(|b| *b == b',')
                    .any(|t| t.trim_ascii().eq_ignore_ascii_case(b"upgrade"));
            }
            b"sec-websocket-key" if out.key.is_some() => return Err("repeated Sec-WebSocket-Key"),
            b"sec-websocket-key" if !value.is_empty() => {
                out.key = Some(String::from_utf8_lossy(value).into_owned());
            }
            _ => {}
        }
    }
    if upgrade != 1 || !connection {
        return Err("not a WebSocket upgrade");
    }
    if version != 1 {
        return Err("not WebSocket version 13");
    }
    if out.key.is_none() {
        return Err("no Sec-WebSocket-Key");
    }
    Ok(out)
}

/// Read an upgrade request head from `stream` (bounded in size and time).
pub async fn read_head<S: AsyncRead + Unpin>(stream: &mut S) -> io::Result<Vec<u8>> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    tokio::time::timeout(HEAD_TIMEOUT, async {
        loop {
            if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                buf.truncate(i);
                return Ok(buf);
            }
            if buf.len() > MAX_HEAD {
                return Err(io::Error::other("upgrade request too long"));
            }
            let n = stream.read(&mut chunk).await?;
            if n == 0 {
                return Err(io::Error::other("closed during the upgrade"));
            }
            buf.extend_from_slice(&chunk[..n]);
        }
    })
    .await
    .map_err(|_| io::Error::other("upgrade request timed out"))?
}

/// RFC 6455 §1.3.
const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// `Sec-WebSocket-Accept` for `key` (the same as the CDP bridge's, which is
/// behind the `render-chromium` feature).
pub fn accept_key(key: &str) -> String {
    let mut h = Sha1::new();
    h.update(key.as_bytes());
    h.update(WS_GUID.as_bytes());
    base64::engine::general_purpose::STANDARD.encode(h.finalize())
}

/// The 101 answer for `key`.
pub fn switching_protocols(key: &str) -> String {
    format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Accept: {}\r\n\r\n",
        accept_key(key)
    )
}

/// A 403 answer naming `why` (a fixed, short reason).
pub fn forbidden(why: &str) -> String {
    format!(
        "HTTP/1.1 403 Forbidden\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{why}",
        why.len()
    )
}

/// What [`TextReader::recv`] got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Incoming {
    /// A complete text message.
    Text(String),
    /// A ping; the writer answers it with a pong carrying this payload.
    Ping(Vec<u8>),
    /// An unsolicited pong (ignored, but counted toward the session's rate).
    Pong,
    /// The peer closed (or the stream ended).
    Closed,
    /// The peer broke a rule; the connection must close with this code.
    Violation(u16, &'static str),
}

/// The read half: complete text messages out of client frames.
#[derive(Debug)]
pub struct TextReader<R> {
    stream: R,
    buf: Vec<u8>,
    message: Vec<u8>,
    in_message: bool,
    limit: usize,
}

impl<R: AsyncRead + Unpin> TextReader<R> {
    /// Wrap the read half of a stream already switched to WebSocket.
    pub fn new(stream: R) -> Self {
        Self {
            stream,
            buf: Vec::new(),
            message: Vec::new(),
            in_message: false,
            limit: MAX_MESSAGE,
        }
    }

    /// Caps one message at `limit` bytes (at most [`MAX_MESSAGE`]); a larger
    /// one is a [`close::TOO_BIG`] violation.
    pub fn set_limit(&mut self, limit: usize) {
        self.limit = limit.min(MAX_MESSAGE);
    }

    /// The next text message, ping, close or violation.
    pub async fn recv(&mut self) -> io::Result<Incoming> {
        loop {
            let header = match parse_header(&self.buf) {
                Ok(Some(h)) => h,
                Ok(None) => {
                    if !self.fill().await? {
                        return Ok(Incoming::Closed);
                    }
                    continue;
                }
                Err(_) => return Ok(Incoming::Violation(close::PROTOCOL, "bad frame length")),
            };
            if header.rsv != 0 {
                return Ok(Incoming::Violation(close::PROTOCOL, "RSV bits set"));
            }
            let Some(mask) = header.mask else {
                return Ok(Incoming::Violation(
                    close::PROTOCOL,
                    "client frame not masked",
                ));
            };
            if header.opcode.is_control() && (header.len > MAX_CONTROL_PAYLOAD || !header.fin) {
                return Ok(Incoming::Violation(close::PROTOCOL, "bad control frame"));
            }
            if !header.opcode.is_control()
                && header.len > self.limit.saturating_sub(self.message.len()) as u64
            {
                return Ok(Incoming::Violation(close::TOO_BIG, "message too big"));
            }
            // Under the limit (≤ MAX_MESSAGE), so it fits usize.
            let total = header.header_len + header.len as usize;
            while self.buf.len() < total {
                if !self.fill().await? {
                    return Ok(Incoming::Closed);
                }
            }
            let mut payload: Vec<u8> = self.buf.drain(..total).skip(header.header_len).collect();
            apply_mask(&mut payload, mask, 0);
            match header.opcode {
                Opcode::Ping => return Ok(Incoming::Ping(payload)),
                Opcode::Pong => return Ok(Incoming::Pong),
                Opcode::Close => return Ok(Incoming::Closed),
                Opcode::Binary => {
                    return Ok(Incoming::Violation(
                        close::UNSUPPORTED_DATA,
                        "binary message",
                    ))
                }
                Opcode::Reserved(_) => {
                    return Ok(Incoming::Violation(close::PROTOCOL, "reserved opcode"))
                }
                Opcode::Text if self.in_message => {
                    return Ok(Incoming::Violation(
                        close::PROTOCOL,
                        "new message inside a fragmented one",
                    ))
                }
                Opcode::Continuation if !self.in_message => {
                    return Ok(Incoming::Violation(
                        close::PROTOCOL,
                        "continuation without a message",
                    ))
                }
                Opcode::Text | Opcode::Continuation => {
                    self.in_message = true;
                    self.message.extend_from_slice(&payload);
                    if header.fin {
                        self.in_message = false;
                        let message = std::mem::take(&mut self.message);
                        return Ok(match String::from_utf8(message) {
                            Ok(s) => Incoming::Text(s),
                            Err(_) => Incoming::Violation(close::INVALID_DATA, "text is not UTF-8"),
                        });
                    }
                }
            }
        }
    }

    /// Read more bytes; `false` at end of stream.
    async fn fill(&mut self) -> io::Result<bool> {
        let mut chunk = [0u8; 16 * 1024];
        let n = self.stream.read(&mut chunk).await?;
        self.buf.extend_from_slice(&chunk[..n]);
        Ok(n > 0)
    }
}

/// The write half: unmasked server frames.
#[derive(Debug)]
pub struct TextWriter<W> {
    stream: W,
    timeout: Duration,
}

impl<W: AsyncWrite + Unpin> TextWriter<W> {
    /// Wrap the write half of a stream already switched to WebSocket.
    pub fn new(stream: W) -> Self {
        Self {
            stream,
            timeout: WRITE_TIMEOUT,
        }
    }

    /// The same with another write timeout (tests).
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Send one text message (one frame).
    pub async fn send(&mut self, text: &str) -> io::Result<()> {
        self.frame(Opcode::Text, text.as_bytes()).await
    }

    /// Answer a ping.
    pub async fn pong(&mut self, payload: &[u8]) -> io::Result<()> {
        self.frame(Opcode::Pong, payload).await
    }

    /// Send a Close frame with `code` and a short reason, then shut down.
    pub async fn close(&mut self, code: u16, reason: &str) -> io::Result<()> {
        let mut payload = code.to_be_bytes().to_vec();
        // A control payload is at most 125 bytes; reasons are short ASCII.
        payload.extend(reason.bytes().take(123));
        self.frame(Opcode::Close, &payload).await?;
        tokio::time::timeout(self.timeout, self.stream.shutdown())
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "peer stopped reading"))?
    }

    /// One frame, within [`WRITE_TIMEOUT`]: a peer that stops reading cannot
    /// hold the session (or its replace and shutdown) forever.
    async fn frame(&mut self, opcode: Opcode, payload: &[u8]) -> io::Result<()> {
        let bytes = encode_frame(true, 0, opcode, None, payload);
        tokio::time::timeout(self.timeout, async {
            self.stream.write_all(&bytes).await?;
            self.stream.flush().await
        })
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "peer stopped reading"))?
    }
}

/// Test helpers: a masked client frame.
#[cfg(test)]
pub(crate) fn client_frame(fin: bool, opcode: Opcode, payload: &[u8]) -> Vec<u8> {
    encode_frame(fin, 0, opcode, Some([0x11, 0x22, 0x33, 0x44]), payload)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use tokio::io::duplex;

    const HEAD: &[u8] =
        b"GET / HTTP/1.1\r\nHost: 127.0.0.1:4000\r\nOrigin: chrome-extension://x\r\n\
        Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\n\
        Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==";

    #[test]
    fn parses_a_good_upgrade() {
        let h = parse_upgrade(HEAD).unwrap();
        assert_eq!(h.hosts, vec![b"127.0.0.1:4000".to_vec()]);
        assert_eq!(h.origins, vec![b"chrome-extension://x".to_vec()]);
        // RFC 6455 §1.3's example.
        assert!(
            switching_protocols(h.key.as_deref().unwrap()).contains("s3pPLMBiTxaQ9kYGzzhZRbK+xOo=")
        );
    }

    #[test]
    fn refuses_bad_upgrades() {
        let swap = |from: &str, to: &str| String::from_utf8_lossy(HEAD).replace(from, to);
        assert!(parse_upgrade(swap("GET", "POST").as_bytes()).is_err());
        assert!(parse_upgrade(swap("HTTP/1.1", "HTTP/1.0").as_bytes()).is_err());
        assert!(parse_upgrade(swap("websocket", "h2c").as_bytes()).is_err());
        assert!(parse_upgrade(swap("Version: 13", "Version: 8").as_bytes()).is_err());
        assert!(parse_upgrade(
            swap("Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==", "X: y").as_bytes()
        )
        .is_err());
        assert!(
            parse_upgrade(swap("Connection: Upgrade", "Connection: close").as_bytes()).is_err()
        );
        assert!(parse_upgrade(
            swap("Connection: Upgrade", "Connection: keep-alive, Upgrade").as_bytes()
        )
        .is_ok());
        assert!(parse_upgrade(swap("Connection: Upgrade", "garbage").as_bytes()).is_err());
        assert!(parse_upgrade(swap("GET / ", "GET  ").as_bytes()).is_err());
        assert!(parse_upgrade(swap("GET / ", "GET / x ").as_bytes()).is_err());
        assert!(parse_upgrade(swap("GET / ", "GET x ").as_bytes()).is_err());
        let twice = swap(
            "Upgrade: websocket",
            "Upgrade: websocket\r\nUpgrade: websocket",
        );
        assert!(parse_upgrade(twice.as_bytes()).is_err());
        let mixed = swap("Upgrade: websocket", "Upgrade: websocket\r\nUpgrade: h2c");
        assert!(parse_upgrade(mixed.as_bytes()).is_err());
        let keys = swap(
            "Sec-WebSocket-Version: 13",
            "Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: b3RoZXI=",
        );
        assert!(parse_upgrade(keys.as_bytes()).is_err());
        let two = swap("Host: 127.0.0.1:4000", "Host: a\r\nHost: b");
        assert_eq!(parse_upgrade(two.as_bytes()).unwrap().hosts.len(), 2);
    }

    #[tokio::test]
    async fn reads_head_and_bounds_it() {
        let (mut a, mut b) = duplex(64 * 1024);
        a.write_all(&[HEAD, b"\r\n\r\n"].concat()).await.unwrap();
        assert_eq!(read_head(&mut b).await.unwrap(), HEAD);
        let (mut a, mut b) = duplex(64 * 1024);
        a.write_all(&vec![b'x'; MAX_HEAD + 2048]).await.unwrap();
        assert!(read_head(&mut b).await.is_err());
    }

    async fn recv_from(bytes: Vec<u8>) -> Incoming {
        let (mut client, server) = duplex(4 * 1024 * 1024);
        client.write_all(&bytes).await.unwrap();
        drop(client);
        TextReader::new(server).recv().await.unwrap()
    }

    #[tokio::test]
    async fn text_fragmented_and_with_a_ping_between() {
        let mut bytes = client_frame(false, Opcode::Text, b"he");
        bytes.extend(client_frame(true, Opcode::Ping, b"p"));
        bytes.extend(client_frame(true, Opcode::Continuation, b"llo"));
        bytes.extend(client_frame(true, Opcode::Text, b"next"));
        let (mut client, server) = duplex(64 * 1024);
        client.write_all(&bytes).await.unwrap();
        drop(client);
        let mut r = TextReader::new(server);
        assert_eq!(r.recv().await.unwrap(), Incoming::Ping(b"p".to_vec()));
        assert_eq!(r.recv().await.unwrap(), Incoming::Text("hello".into()));
        assert_eq!(r.recv().await.unwrap(), Incoming::Text("next".into()));
        assert_eq!(r.recv().await.unwrap(), Incoming::Closed);
    }

    #[tokio::test]
    async fn violations_close_with_their_code() {
        let unmasked = encode_frame(true, 0, Opcode::Text, None, b"x");
        assert_eq!(
            recv_from(unmasked).await,
            Incoming::Violation(close::PROTOCOL, "client frame not masked")
        );
        assert!(matches!(
            recv_from(client_frame(true, Opcode::Binary, b"x")).await,
            Incoming::Violation(close::UNSUPPORTED_DATA, _)
        ));
        assert!(matches!(
            recv_from(client_frame(true, Opcode::Text, &[0xff])).await,
            Incoming::Violation(close::INVALID_DATA, _)
        ));
        assert!(matches!(
            recv_from(client_frame(true, Opcode::Continuation, b"x")).await,
            Incoming::Violation(close::PROTOCOL, _)
        ));
        assert!(matches!(
            recv_from(client_frame(true, Opcode::Reserved(3), b"x")).await,
            Incoming::Violation(close::PROTOCOL, _)
        ));
        let big = client_frame(true, Opcode::Text, &vec![b'a'; MAX_MESSAGE + 1]);
        assert!(matches!(
            recv_from(big).await,
            Incoming::Violation(close::TOO_BIG, _)
        ));
        let mut two = client_frame(false, Opcode::Text, &vec![b'a'; MAX_MESSAGE]);
        two.extend(client_frame(true, Opcode::Continuation, b"a"));
        assert!(matches!(
            recv_from(two).await,
            Incoming::Violation(close::TOO_BIG, _)
        ));
    }

    #[tokio::test]
    async fn close_and_eof_end_the_connection() {
        assert_eq!(
            recv_from(client_frame(true, Opcode::Close, &1000u16.to_be_bytes())).await,
            Incoming::Closed
        );
        assert_eq!(
            recv_from(client_frame(false, Opcode::Text, b"half")).await,
            Incoming::Closed
        );
        assert_eq!(recv_from(Vec::new()).await, Incoming::Closed);
    }

    #[tokio::test]
    async fn sends_unmasked_text_and_close() {
        let (client, server) = duplex(1024);
        let mut w = TextWriter::new(server);
        w.send("hi").await.unwrap();
        w.close(close::UNAUTHORIZED, "bad mac").await.unwrap();
        drop(w);
        let mut got = Vec::new();
        let mut client = client;
        client.read_to_end(&mut got).await.unwrap();
        assert_eq!(&got[..4], &[0x81, 2, b'h', b'i']);
        assert_eq!(got[4], 0x88);
        assert_eq!(&got[6..8], &4003u16.to_be_bytes());
    }

    #[tokio::test]
    async fn a_ping_inside_a_full_message_is_not_too_big() {
        let mut bytes = client_frame(false, Opcode::Text, &vec![b'a'; MAX_MESSAGE - 5]);
        bytes.extend(client_frame(true, Opcode::Ping, &[b'p'; 100]));
        bytes.extend(client_frame(true, Opcode::Continuation, b"bbbbb"));
        let (mut client, server) = duplex(4 * 1024 * 1024);
        client.write_all(&bytes).await.unwrap();
        drop(client);
        let mut r = TextReader::new(server);
        assert_eq!(r.recv().await.unwrap(), Incoming::Ping(vec![b'p'; 100]));
        assert!(matches!(r.recv().await.unwrap(), Incoming::Text(t) if t.len() == MAX_MESSAGE));
    }

    #[tokio::test]
    async fn a_peer_that_stops_reading_times_the_writer_out() {
        let (_client, server) = duplex(64);
        let mut w = TextWriter::new(server).with_timeout(Duration::from_millis(100));
        let err = w.send(&"x".repeat(4096)).await.unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
    }

    proptest::proptest! {
        #[test]
        fn parse_upgrade_never_panics(head in proptest::collection::vec(proptest::num::u8::ANY, 0..2048)) {
            let _ = parse_upgrade(&head);
        }

        #[test]
        fn recv_never_panics(bytes in proptest::collection::vec(proptest::num::u8::ANY, 0..4096)) {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            rt.block_on(async {
                let (mut client, server) = duplex(64 * 1024);
                client.write_all(&bytes).await.unwrap();
                drop(client);
                let mut r = TextReader::new(server);
                for _ in 0..64 {
                    match r.recv().await {
                        Ok(Incoming::Text(_) | Incoming::Ping(_)) => {}
                        _ => break,
                    }
                }
            });
        }
    }
}
