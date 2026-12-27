//! `permessage-deflate` (RFC 7692): negotiated parameters and a bounded,
//! display-only inflater.
//!
//! The proxy never re-compresses: compressed frames are relayed as read and
//! decoded on the side for history and intercept. With context takeover the
//! inflater must see every compressed message of its direction in order;
//! once it misses one (too large to buffer, corrupt data) it is *poisoned*
//! and later messages of that direction are recorded undecoded.

use flate2::{Decompress, FlushDecompress, Status};

use crate::http::HttpMessage;
use crate::net::h1;

/// The `permessage-deflate` parameters a server accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DeflateParams {
    /// The server resets its compressor per message (server → client).
    pub server_no_context_takeover: bool,
    /// The client resets its compressor per message (client → server).
    pub client_no_context_takeover: bool,
}

/// What the handshake response negotiated.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Negotiated {
    /// `permessage-deflate`, if accepted.
    pub deflate: Option<DeflateParams>,
    /// Another extension was accepted: its use of RSV bits and payloads is
    /// unknown, so messages are relayed and recorded but never edited.
    pub unknown: bool,
    /// The response's `Sec-WebSocket-Extensions` value(s), for display.
    pub raw: String,
}

/// Splits an extension header value into extensions, each a list of
/// `;`-separated, trimmed, lower-cased parts (quoted strings kept whole).
fn extension_list(value: &[u8]) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    let mut ext: Vec<String> = Vec::new();
    let mut part = Vec::new();
    let mut quoted = false;
    let flush_part = |part: &mut Vec<u8>, ext: &mut Vec<String>| {
        let s = String::from_utf8_lossy(part.trim_ascii()).to_ascii_lowercase();
        ext.push(s);
        part.clear();
    };
    for &b in value {
        match b {
            b'"' => {
                quoted = !quoted;
                part.push(b);
            }
            b';' if !quoted => flush_part(&mut part, &mut ext),
            b',' if !quoted => {
                flush_part(&mut part, &mut ext);
                out.push(std::mem::take(&mut ext));
            }
            _ => part.push(b),
        }
    }
    flush_part(&mut part, &mut ext);
    out.push(ext);
    out.retain(|e| e.first().is_some_and(|n| !n.is_empty()));
    out
}

/// Reads the extensions a `101` response accepted.
pub fn negotiated(response: &HttpMessage) -> Negotiated {
    let mut n = Negotiated::default();
    let mut raw = Vec::new();
    for h in response.headers_named("sec-websocket-extensions") {
        let value = response.span_bytes(h.value);
        raw.push(String::from_utf8_lossy(value).into_owned());
        for ext in extension_list(value) {
            let name = ext.first().map(String::as_str).unwrap_or_default();
            if name == "permessage-deflate" && n.deflate.is_none() {
                let has = |p: &str| ext.iter().skip(1).any(|x| x == p);
                n.deflate = Some(DeflateParams {
                    server_no_context_takeover: has("server_no_context_takeover"),
                    client_no_context_takeover: has("client_no_context_takeover"),
                });
            } else {
                n.unknown = true;
            }
        }
    }
    n.raw = raw.join(", ");
    n
}

/// True if `request` and `response` are a WebSocket handshake (`101` with
/// `Upgrade: websocket` on both).
pub fn is_websocket_upgrade(request: &HttpMessage, response: &HttpMessage) -> bool {
    let websocket = |m: &HttpMessage| {
        h1::header_tokens(m, "upgrade")
            .iter()
            .any(|t| t == b"websocket")
    };
    response.status_code() == Some(101) && websocket(request) && websocket(response)
}

/// `request` without any compression extension offer
/// (`permessage-deflate`, legacy `x-webkit-deflate-frame`), keeping the
/// other offers. Returns `None` when nothing was offered (no change).
pub fn strip_deflate_offer(request: &HttpMessage) -> Option<HttpMessage> {
    let mut kept = Vec::new();
    let mut stripped = false;
    for h in request.headers_named("sec-websocket-extensions") {
        let value = request.span_bytes(h.value);
        for offer in value.split(|b| *b == b',') {
            let name = offer
                .split(|b| *b == b';')
                .next()
                .unwrap_or_default()
                .trim_ascii()
                .to_ascii_lowercase();
            if name == b"permessage-deflate" || name == b"x-webkit-deflate-frame" {
                stripped = true;
            } else if !offer.trim_ascii().is_empty() {
                kept.push(offer.trim_ascii().to_vec());
            }
        }
    }
    if !stripped {
        return None;
    }
    let mut msg = request.clone();
    msg.remove_header("sec-websocket-extensions").ok()?;
    if !kept.is_empty() {
        msg.set_header("Sec-WebSocket-Extensions", &kept.join(&b", "[..]))
            .ok()?;
    }
    Some(msg)
}

/// Why a compressed message was not decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum InflateError {
    /// The data is not valid DEFLATE.
    #[error("not valid DEFLATE data")]
    Corrupt,
    /// The decoded message is longer than the cap.
    #[error("decompressed message exceeds {0} bytes")]
    TooLarge(usize),
    /// An earlier message in this direction could not be decoded, so the
    /// shared window is unknown.
    #[error("an earlier compressed message could not be decoded")]
    Poisoned,
}

/// One direction's decompressor.
pub struct Inflater {
    inner: Decompress,
    takeover: bool,
    poisoned: bool,
}

impl std::fmt::Debug for Inflater {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Inflater")
            .field("takeover", &self.takeover)
            .field("poisoned", &self.poisoned)
            .finish_non_exhaustive()
    }
}

/// The tail RFC 7692 §7.2.2 strips from every compressed message.
const TAIL: [u8; 4] = [0x00, 0x00, 0xff, 0xff];

impl Inflater {
    /// A decompressor; `takeover` keeps the window between messages.
    pub fn new(takeover: bool) -> Self {
        Self {
            inner: Decompress::new(false),
            takeover,
            poisoned: false,
        }
    }

    /// True once a message was missed (see the module docs).
    pub fn is_poisoned(&self) -> bool {
        self.poisoned
    }

    /// Records that a compressed message of this direction was not fed to
    /// the inflater (e.g. too large to buffer).
    pub fn skip(&mut self) {
        if self.takeover {
            self.poisoned = true;
        }
    }

    /// Decodes one compressed message (the concatenated frame payloads),
    /// producing at most `max_out` bytes.
    pub fn inflate(&mut self, data: &[u8], max_out: usize) -> Result<Vec<u8>, InflateError> {
        if self.poisoned {
            return Err(InflateError::Poisoned);
        }
        if !self.takeover {
            self.inner.reset(false);
        }
        let result = self.run(data, max_out);
        if result.is_err() {
            if self.takeover {
                self.poisoned = true;
            } else {
                self.inner.reset(false);
            }
        }
        result
    }

    fn run(&mut self, data: &[u8], max_out: usize) -> Result<Vec<u8>, InflateError> {
        let mut out = Vec::new();
        let mut chunk = vec![0u8; 32 * 1024];
        let mut feed = |input: &[u8], out: &mut Vec<u8>| -> Result<bool, InflateError> {
            let mut input = input;
            loop {
                let (in0, out0) = (self.inner.total_in(), self.inner.total_out());
                let status = self
                    .inner
                    .decompress(input, &mut chunk, FlushDecompress::Sync)
                    .map_err(|_| InflateError::Corrupt)?;
                let used = usize::try_from(self.inner.total_in() - in0).unwrap_or(usize::MAX);
                let made = usize::try_from(self.inner.total_out() - out0).unwrap_or(usize::MAX);
                input = input.get(used..).unwrap_or_default();
                if out.len().saturating_add(made) > max_out {
                    return Err(InflateError::TooLarge(max_out));
                }
                out.extend_from_slice(chunk.get(..made).unwrap_or_default());
                if status == Status::StreamEnd {
                    // A final block ends the stream; the next message starts
                    // a new one.
                    self.inner.reset(false);
                    return Ok(true);
                }
                if (input.is_empty() && made < chunk.len()) || (used == 0 && made == 0) {
                    return Ok(false);
                }
            }
        };
        if !feed(data, &mut out)? {
            feed(&TAIL, &mut out)?;
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use proptest::prelude::*;

    use super::*;
    use flate2::{Compress, Compression, FlushCompress};

    /// Compresses like a permessage-deflate sender: sync flush, tail cut.
    pub(crate) fn compress(c: &mut Compress, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(data.len() + 64);
        c.compress_vec(data, &mut out, FlushCompress::Sync).unwrap();
        while out.capacity() == out.len() {
            out.reserve(64);
            c.compress_vec(&[], &mut out, FlushCompress::Sync).unwrap();
        }
        assert!(out.ends_with(&TAIL));
        out.truncate(out.len() - 4);
        out
    }

    #[test]
    fn context_takeover_round_trip() {
        let mut c = Compress::new(Compression::default(), false);
        let mut i = Inflater::new(true);
        for msg in [&b"hello hello hello"[..], b"hello again", b""] {
            let z = compress(&mut c, msg);
            assert_eq!(i.inflate(&z, 1 << 20).unwrap(), msg);
        }
    }

    #[test]
    fn caps_and_poisoning() {
        let mut c = Compress::new(Compression::default(), false);
        let big = vec![b'a'; 100_000];
        let z = compress(&mut c, &big);
        let mut i = Inflater::new(true);
        assert_eq!(i.inflate(&z, 1000), Err(InflateError::TooLarge(1000)));
        assert!(i.is_poisoned());
        assert_eq!(i.inflate(&z, 1 << 20), Err(InflateError::Poisoned));

        // Without takeover every message stands alone.
        let mut c = Compress::new(Compression::default(), false);
        let mut i = Inflater::new(false);
        assert_eq!(i.inflate(b"\xff\xff\xff", 100), Err(InflateError::Corrupt));
        c.reset();
        let z = compress(&mut c, b"fine");
        assert_eq!(i.inflate(&z, 100).unwrap(), b"fine");
    }

    #[test]
    fn negotiation_and_offer_stripping() {
        let resp = HttpMessage::response(
            b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
              Sec-WebSocket-Extensions: permessage-deflate; client_no_context_takeover\r\n\r\n"
                .to_vec(),
        );
        let req = HttpMessage::request(
            b"GET /ws HTTP/1.1\r\nHost: a\r\nUpgrade: WebSocket\r\nConnection: Upgrade\r\n\
              Sec-WebSocket-Extensions: permessage-deflate; client_max_window_bits, x-foo\r\n\r\n"
                .to_vec(),
        );
        assert!(is_websocket_upgrade(&req, &resp));
        let n = negotiated(&resp);
        assert_eq!(
            n.deflate,
            Some(DeflateParams {
                server_no_context_takeover: false,
                client_no_context_takeover: true,
            })
        );
        assert!(!n.unknown);
        let stripped = strip_deflate_offer(&req).unwrap();
        assert_eq!(
            stripped.header_value("sec-websocket-extensions"),
            Some(&b"x-foo"[..])
        );
        assert_eq!(strip_deflate_offer(&stripped), None);
        let only = HttpMessage::request(
            b"GET / HTTP/1.1\r\nSec-WebSocket-Extensions: permessage-deflate\r\n\r\n".to_vec(),
        );
        assert_eq!(
            strip_deflate_offer(&only)
                .unwrap()
                .header_value("sec-websocket-extensions"),
            None
        );
        let other = HttpMessage::response(
            b"HTTP/1.1 101 OK\r\nSec-WebSocket-Extensions: x-foo; a=\"b,c\"\r\n\r\n".to_vec(),
        );
        let n = negotiated(&other);
        assert!(n.unknown && n.deflate.is_none());
    }

    proptest! {
        /// Whatever a peer sends, the inflater ends, keeps to its cap and
        /// only refuses later messages when it lost the shared window.
        #[test]
        fn hostile_messages_never_panic_and_respect_the_cap(
            messages in proptest::collection::vec(
                proptest::collection::vec(any::<u8>(), 0..256), 0..6),
            takeover in any::<bool>(),
            cap in 0usize..5000,
        ) {
            let mut i = Inflater::new(takeover);
            for m in &messages {
                match i.inflate(m, cap) {
                    Ok(out) => prop_assert!(out.len() <= cap),
                    Err(_) => prop_assert_eq!(i.is_poisoned(), takeover),
                }
            }
        }

        /// A valid message cut or damaged anywhere.
        #[test]
        fn damaged_messages_never_panic(
            data in proptest::collection::vec(any::<u8>(), 1..2048),
            at in any::<proptest::sample::Index>(),
            flip in any::<u8>(),
            cut in any::<bool>(),
        ) {
            let mut c = Compress::new(Compression::default(), false);
            let mut z = compress(&mut c, &data);
            prop_assert_eq!(Inflater::new(true).inflate(&z, 1 << 16).unwrap(), data);
            let at = at.index(z.len());
            if cut {
                z.truncate(at);
            } else if let Some(b) = z.get_mut(at) {
                *b ^= flip;
            }
            if let Ok(out) = Inflater::new(true).inflate(&z, 4096) {
                prop_assert!(out.len() <= 4096);
            }
        }

        #[test]
        fn hostile_extension_headers_never_panic(
            values in proptest::collection::vec(prop_oneof![
                "[a-z\",;= -]{0,40}".prop_map(String::into_bytes),
                "(permessage-deflate|x-foo)[\",; ]{0,3}(permessage-deflate|x-webkit-deflate-frame)?"
                    .prop_map(String::into_bytes),
                proptest::collection::vec(any::<u8>(), 0..40),
            ], 0..4),
        ) {
            let mut raw = b"GET / HTTP/1.1\r\n".to_vec();
            for v in values {
                raw.extend_from_slice(b"Sec-WebSocket-Extensions: ");
                raw.extend(v.into_iter().filter(|b| !matches!(b, b'\r' | b'\n')));
                raw.extend_from_slice(b"\r\n");
            }
            raw.extend_from_slice(b"\r\n");
            let _ = negotiated(&HttpMessage::response(raw.clone()));
            if let Some(stripped) = strip_deflate_offer(&HttpMessage::request(raw)) {
                prop_assert_eq!(strip_deflate_offer(&stripped), None);
            }
        }
    }
}
