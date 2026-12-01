//! Frame codec and stream mux for the Familiar channel.
//!
//! One frame on the wire is
//!
//! ```text
//! len (u32, little-endian, payload only) || tag (u8) || payload[len]
//! ```
//!
//! The length never counts the tag byte. [`read_frame`] refuses a length over
//! its cap **before** it allocates, and then grows the payload buffer only as
//! bytes actually arrive, so a peer that claims 16 MiB and sends nothing costs
//! a few bytes, not 16 MiB.
//!
//! [`Channel::start`] splits one duplex into a reader task (demux by tag into
//! per-stream queues) and a writer task (serialises outbound frames), and
//! hands back one [`StreamEndpoint`] per requested tag. The bytes it reads and
//! writes are the same as the Familiar's `Channel::start`.
//!
//! This module carries bytes only. It never parses a payload.

use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinHandle;

/// Stream tags multiplexed over the one channel.
pub mod tag {
    /// Bind handshake (`Hello` → bind reply). Used before the mux starts.
    pub const HANDSHAKE: u8 = 0x00;
    /// MCP (JSON-RPC 2.0, newline-delimited) tool traffic.
    pub const MCP: u8 = 0x01;
    /// Control/read API that drives the Familiar tab.
    pub const API: u8 = 0x02;
    /// Egress proxy passthrough.
    pub const PROXY: u8 = 0x03;
}

/// The tags the mux carries after a successful bind.
pub const MUX_TAGS: [u8; 3] = [tag::MCP, tag::API, tag::PROXY];

/// Largest payload of one frame (16 MiB). Part of the wire contract.
pub const MAX_FRAME: usize = 16 * 1024 * 1024;

/// Bytes of frame header: the length prefix plus the tag.
pub const HEADER_LEN: usize = 5;

/// Frames queued per stream (and outbound) before backpressure.
const STREAM_QUEUE: usize = 64;

/// Payload bytes one inbound stream may hold queued before the reader stops
/// reading the pipe. Two full frames: one always fits, and a slow consumer
/// cannot make an untrusted peer park more than this in memory.
const STREAM_BYTE_BUDGET: usize = 2 * MAX_FRAME;

/// Payload bytes reserved up front for a frame; the buffer grows past this
/// only as bytes arrive.
const FIRST_RESERVE: usize = 64 * 1024;

/// A frame could not be read or written.
#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    /// The peer closed the stream cleanly between two frames.
    #[error("stream closed")]
    Closed,
    /// The stream ended inside a frame (header or payload).
    #[error("stream ended inside a frame")]
    Truncated,
    /// The length prefix (or an outbound payload) is over the cap.
    #[error("frame of {len} bytes is over the {max}-byte limit")]
    Oversize {
        /// The claimed payload length.
        len: u64,
        /// The cap that applied.
        max: usize,
    },
    /// The underlying stream failed.
    #[error("frame I/O: {0}")]
    Io(#[from] io::Error),
}

/// A tag byte outside the four the protocol defines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("unknown stream tag {0:#04x}")]
pub struct UnknownTag(pub u8);

/// The four streams of the protocol, as a checked view of the tag byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tag {
    /// [`tag::HANDSHAKE`].
    Handshake,
    /// [`tag::MCP`].
    Mcp,
    /// [`tag::API`].
    Api,
    /// [`tag::PROXY`].
    Proxy,
}

impl Tag {
    /// The byte this tag is on the wire.
    pub fn byte(self) -> u8 {
        match self {
            Tag::Handshake => tag::HANDSHAKE,
            Tag::Mcp => tag::MCP,
            Tag::Api => tag::API,
            Tag::Proxy => tag::PROXY,
        }
    }
}

impl TryFrom<u8> for Tag {
    type Error = UnknownTag;

    fn try_from(byte: u8) -> Result<Self, UnknownTag> {
        match byte {
            tag::HANDSHAKE => Ok(Tag::Handshake),
            tag::MCP => Ok(Tag::Mcp),
            tag::API => Ok(Tag::Api),
            tag::PROXY => Ok(Tag::Proxy),
            other => Err(UnknownTag(other)),
        }
    }
}

/// One decoded frame: the raw tag byte and its payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// The tag byte as read (not validated; see [`Frame::known_tag`]).
    pub tag: u8,
    /// The payload bytes.
    pub payload: Vec<u8>,
}

impl Frame {
    /// The tag as one of the protocol's four streams, or [`UnknownTag`].
    pub fn known_tag(&self) -> Result<Tag, UnknownTag> {
        Tag::try_from(self.tag)
    }
}

/// The exact wire bytes of one frame, or [`FrameError::Oversize`].
pub fn encode_frame(tag: u8, payload: &[u8]) -> Result<Vec<u8>, FrameError> {
    let header = header(tag, payload.len())?;
    let mut out = Vec::with_capacity(HEADER_LEN + payload.len());
    out.extend_from_slice(&header);
    out.extend_from_slice(payload);
    Ok(out)
}

/// Builds the five header bytes after checking the payload length.
fn header(tag: u8, len: usize) -> Result<[u8; HEADER_LEN], FrameError> {
    let oversize = || FrameError::Oversize {
        len: len as u64,
        max: MAX_FRAME,
    };
    if len > MAX_FRAME {
        return Err(oversize());
    }
    let [a, b, c, d] = u32::try_from(len).map_err(|_| oversize())?.to_le_bytes();
    Ok([a, b, c, d, tag])
}

/// Writes one frame (`len || tag || payload`) and flushes.
pub async fn write_frame<W>(w: &mut W, tag: u8, payload: &[u8]) -> Result<(), FrameError>
where
    W: AsyncWrite + Unpin,
{
    let header = header(tag, payload.len())?;
    w.write_all(&header).await?;
    w.write_all(payload).await?;
    w.flush().await?;
    Ok(())
}

/// Reads one frame with the protocol cap [`MAX_FRAME`].
pub async fn read_frame<R>(r: &mut R) -> Result<Frame, FrameError>
where
    R: AsyncRead + Unpin,
{
    read_frame_limited(r, MAX_FRAME).await
}

/// Reads one frame, refusing a payload over `max` (itself clamped to
/// [`MAX_FRAME`]) before allocating. Reads exactly one frame's bytes and no
/// more, so the stream stays aligned for the next reader.
pub async fn read_frame_limited<R>(r: &mut R, max: usize) -> Result<Frame, FrameError>
where
    R: AsyncRead + Unpin,
{
    let max = max.min(MAX_FRAME);
    let mut head = [0u8; HEADER_LEN];
    let mut filled = 0usize;
    while filled < HEADER_LEN {
        // `filled < HEADER_LEN`, so the range is inside the array.
        let Some(rest) = head.get_mut(filled..) else {
            break;
        };
        match r.read(rest).await? {
            0 if filled == 0 => return Err(FrameError::Closed),
            0 => return Err(FrameError::Truncated),
            n => filled += n,
        }
    }
    let [a, b, c, d, tag] = head;
    let claimed = u32::from_le_bytes([a, b, c, d]);
    let len = match usize::try_from(claimed) {
        Ok(len) if len <= max => len,
        _ => {
            return Err(FrameError::Oversize {
                len: u64::from(claimed),
                max,
            })
        }
    };
    let mut payload = Vec::with_capacity(len.min(FIRST_RESERVE));
    // `take` stops at the frame boundary; the buffer grows with real bytes.
    let got = (&mut *r).take(len as u64).read_to_end(&mut payload).await?;
    if got < len {
        return Err(FrameError::Truncated);
    }
    Ok(Frame { tag, payload })
}

/// The channel is closed: the peer hung up or the mux was dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("channel closed")]
pub struct Closed;

/// A stream payload could not be queued for sending.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SendError {
    /// The channel is closed.
    #[error("channel closed")]
    Closed,
    /// The payload is over [`MAX_FRAME`] and was not queued.
    #[error("payload of {0} bytes is over the frame limit")]
    Oversize(usize),
}

impl From<Closed> for SendError {
    fn from(_: Closed) -> Self {
        SendError::Closed
    }
}

type Outbound = mpsc::Sender<(u8, Vec<u8>)>;
/// An inbound payload plus the byte-budget permits it holds while queued.
type Inbound = (Vec<u8>, OwnedSemaphorePermit);

/// Queues one payload on the shared writer after the size check.
async fn queue(tx: &Outbound, tag: u8, payload: Vec<u8>) -> Result<(), SendError> {
    if payload.len() > MAX_FRAME {
        return Err(SendError::Oversize(payload.len()));
    }
    tx.send((tag, payload)).await.map_err(|_| SendError::Closed)
}

/// One logical stream over the shared channel: whole payloads in and out,
/// framed with this stream's tag on the wire.
#[derive(Debug)]
pub struct StreamEndpoint {
    tag: u8,
    tx: Outbound,
    rx: mpsc::Receiver<Inbound>,
}

impl StreamEndpoint {
    /// This endpoint's tag byte.
    pub fn tag(&self) -> u8 {
        self.tag
    }

    /// Queues one payload to be framed and written on this stream.
    pub async fn send(&self, payload: Vec<u8>) -> Result<(), SendError> {
        queue(&self.tx, self.tag, payload).await
    }

    /// The next payload on this stream, or `None` once the channel is closed.
    pub async fn recv(&mut self) -> Option<Vec<u8>> {
        // Dropping the permit here returns the payload's bytes to the budget.
        self.rx.recv().await.map(|(payload, _permit)| payload)
    }

    /// A cloneable send-only handle for this stream.
    pub fn sender(&self) -> StreamSender {
        StreamSender {
            tag: self.tag,
            tx: self.tx.clone(),
        }
    }
}

/// A cloneable send-only handle to one stream (see [`StreamEndpoint::sender`]).
#[derive(Debug, Clone)]
pub struct StreamSender {
    tag: u8,
    tx: Outbound,
}

impl StreamSender {
    /// Queues one payload to be framed and written on this stream.
    pub async fn send(&self, payload: Vec<u8>) -> Result<(), SendError> {
        queue(&self.tx, self.tag, payload).await
    }
}

/// Owns the reader and writer tasks of one channel. Dropping it stops both.
#[derive(Debug)]
pub struct Channel {
    reader: JoinHandle<()>,
    writer: JoinHandle<()>,
    dropped: Arc<AtomicU64>,
}

impl Channel {
    /// Splits a duplex into reader/writer tasks and opens one endpoint per tag
    /// in `tags`. A frame with a tag not in `tags` is read and dropped (see
    /// [`Channel::dropped_frames`]). The channel closes when the peer hangs
    /// up, sends a malformed frame, or a stream's consumer is gone.
    ///
    /// Must be called inside a tokio runtime.
    pub fn start<R, W>(
        mut read: R,
        mut write: W,
        tags: &[u8],
    ) -> (Channel, HashMap<u8, StreamEndpoint>)
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let (writer_tx, mut writer_rx) = mpsc::channel::<(u8, Vec<u8>)>(STREAM_QUEUE);

        let writer = tokio::spawn(async move {
            while let Some((tag, payload)) = writer_rx.recv().await {
                if let Err(e) = write_frame(&mut write, tag, &payload).await {
                    tracing::debug!(error = %e, "familiar channel writer stopped");
                    break;
                }
            }
        });

        let mut demux: HashMap<u8, (mpsc::Sender<Inbound>, Arc<Semaphore>)> = HashMap::new();
        let mut endpoints: HashMap<u8, StreamEndpoint> = HashMap::new();
        for &t in tags {
            let (tx, rx) = mpsc::channel::<Inbound>(STREAM_QUEUE);
            demux.insert(t, (tx, Arc::new(Semaphore::new(STREAM_BYTE_BUDGET))));
            endpoints.insert(
                t,
                StreamEndpoint {
                    tag: t,
                    tx: writer_tx.clone(),
                    rx,
                },
            );
        }
        drop(writer_tx);

        let dropped = Arc::new(AtomicU64::new(0));
        let dropped_in_task = Arc::clone(&dropped);
        let reader = tokio::spawn(async move {
            loop {
                let frame = match read_frame(&mut read).await {
                    Ok(frame) => frame,
                    Err(FrameError::Closed) => break,
                    Err(e) => {
                        tracing::debug!(error = %e, "familiar channel reader stopped");
                        break;
                    }
                };
                let Some((tx, budget)) = demux.get(&frame.tag) else {
                    dropped_in_task.fetch_add(1, Ordering::Relaxed);
                    tracing::debug!(tag = frame.tag, "frame for unregistered tag dropped");
                    continue;
                };
                // A payload is at most MAX_FRAME (16 MiB), which fits in u32
                // and in the budget, so this can always be granted in time.
                let permits = u32::try_from(frame.payload.len()).unwrap_or(u32::MAX);
                let Ok(permit) = Arc::clone(budget).acquire_many_owned(permits).await else {
                    break;
                };
                if tx.send((frame.payload, permit)).await.is_err() {
                    tracing::debug!(tag = frame.tag, "stream consumer gone; closing channel");
                    break;
                }
            }
            // `demux` drops here: every endpoint's `recv` then yields `None`.
        });

        (
            Channel {
                reader,
                writer,
                dropped,
            },
            endpoints,
        )
    }

    /// Frames read and discarded because their tag had no endpoint.
    pub fn dropped_frames(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Waits until the inbound side has ended (peer hung up, a malformed
    /// frame, or a consumer went away).
    pub async fn closed(&mut self) {
        // A join error means the task was aborted or panicked; either way the
        // inbound side is over, which is all this reports.
        let _ = (&mut self.reader).await;
    }
}

impl Drop for Channel {
    fn drop(&mut self) {
        self.reader.abort();
        self.writer.abort();
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use tokio::io::{duplex, split};

    #[tokio::test]
    async fn every_tag_round_trips() {
        for t in [tag::HANDSHAKE, tag::MCP, tag::API, tag::PROXY, 0x7f, 0xff] {
            for payload in [&b""[..], b"x", b"hello \x00\xff world"] {
                let (mut a, mut b) = duplex(1024);
                write_frame(&mut a, t, payload).await.unwrap();
                let frame = read_frame(&mut b).await.unwrap();
                assert_eq!(frame.tag, t);
                assert_eq!(frame.payload, payload);
            }
        }
    }

    #[tokio::test]
    async fn encode_matches_what_write_frame_puts_on_the_wire() {
        let mut wire = Vec::new();
        write_frame(&mut wire, tag::API, b"hello").await.unwrap();
        assert_eq!(wire, b"\x05\x00\x00\x00\x02hello");
        assert_eq!(encode_frame(tag::API, b"hello").unwrap(), wire);
    }

    #[tokio::test]
    async fn a_large_frame_round_trips_through_a_small_pipe() {
        let payload: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        let (mut a, mut b) = duplex(512);
        let sent = payload.clone();
        let w = tokio::spawn(async move { write_frame(&mut a, tag::PROXY, &sent).await });
        let frame = read_frame(&mut b).await.unwrap();
        w.await.unwrap().unwrap();
        assert_eq!(frame.payload, payload);
    }

    #[tokio::test]
    async fn oversize_length_is_refused_before_any_payload_is_read() {
        for claimed in [MAX_FRAME as u32 + 1, u32::MAX] {
            let mut wire = claimed.to_le_bytes().to_vec();
            wire.push(tag::API);
            let err = read_frame(&mut &wire[..]).await.unwrap_err();
            assert!(
                matches!(err, FrameError::Oversize { len, max } if len == u64::from(claimed) && max == MAX_FRAME)
            );
        }
        // Exactly MAX_FRAME is a legal length (the stream then just ends).
        let mut wire = (MAX_FRAME as u32).to_le_bytes().to_vec();
        wire.push(tag::API);
        let err = read_frame(&mut &wire[..]).await.unwrap_err();
        assert!(matches!(err, FrameError::Truncated));
    }

    #[tokio::test]
    async fn the_tighter_cap_applies_and_a_bigger_one_is_clamped() {
        let wire = encode_frame(tag::HANDSHAKE, &[b'a'; 100]).unwrap();
        let err = read_frame_limited(&mut &wire[..], 99).await.unwrap_err();
        assert!(matches!(err, FrameError::Oversize { len: 100, max: 99 }));
        assert!(read_frame_limited(&mut &wire[..], 100).await.is_ok());

        let mut wire = (MAX_FRAME as u32 + 1).to_le_bytes().to_vec();
        wire.push(0);
        let err = read_frame_limited(&mut &wire[..], usize::MAX)
            .await
            .unwrap_err();
        assert!(matches!(err, FrameError::Oversize { max: MAX_FRAME, .. }));
    }

    #[tokio::test]
    async fn truncation_at_every_byte_is_a_typed_error() {
        let wire = encode_frame(tag::MCP, b"payload").unwrap();
        let err = read_frame(&mut &wire[..0]).await.unwrap_err();
        assert!(matches!(err, FrameError::Closed));
        for cut in 1..wire.len() {
            let err = read_frame(&mut &wire[..cut]).await.unwrap_err();
            assert!(matches!(err, FrameError::Truncated), "cut at {cut}");
        }
        assert!(read_frame(&mut &wire[..]).await.is_ok());
    }

    #[tokio::test]
    async fn read_frame_takes_exactly_one_frame() {
        let mut wire = encode_frame(tag::MCP, b"one").unwrap();
        wire.extend(encode_frame(tag::API, b"two").unwrap());
        let mut r = &wire[..];
        assert_eq!(read_frame(&mut r).await.unwrap().payload, b"one");
        assert_eq!(read_frame(&mut r).await.unwrap().payload, b"two");
        assert!(matches!(read_frame(&mut r).await, Err(FrameError::Closed)));
    }

    #[tokio::test]
    async fn oversize_payload_is_not_written() {
        let big = vec![0u8; MAX_FRAME + 1];
        let mut wire = Vec::new();
        let err = write_frame(&mut wire, tag::API, &big).await.unwrap_err();
        assert!(matches!(err, FrameError::Oversize { .. }));
        assert!(wire.is_empty());
        assert!(encode_frame(tag::API, &big).is_err());
    }

    #[test]
    fn unknown_tags_are_a_typed_error() {
        for b in 0..=u8::MAX {
            match Tag::try_from(b) {
                Ok(t) => assert_eq!(t.byte(), b),
                Err(UnknownTag(got)) => {
                    assert_eq!(got, b);
                    assert!(b > tag::PROXY);
                }
            }
        }
        let frame = Frame {
            tag: 0x04,
            payload: Vec::new(),
        };
        assert_eq!(frame.known_tag(), Err(UnknownTag(0x04)));
    }

    #[tokio::test]
    async fn garbage_never_panics() {
        // A deterministic xorshift stream cut into many slices.
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut bytes = Vec::new();
        for _ in 0..4096 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            bytes.push(state as u8);
        }
        for start in 0..256 {
            let mut r = &bytes[start..];
            // Small lengths so some frames decode and the loop goes on.
            while let Ok(frame) = read_frame_limited(&mut r, 512).await {
                let _ = frame.known_tag();
            }
        }
    }

    fn pair(
        tags: &[u8],
    ) -> (
        Channel,
        HashMap<u8, StreamEndpoint>,
        tokio::io::DuplexStream,
    ) {
        let (ours, theirs) = duplex(64 * 1024);
        let (r, w) = split(ours);
        let (ch, eps) = Channel::start(r, w, tags);
        (ch, eps, theirs)
    }

    #[tokio::test]
    async fn mux_routes_each_tag_to_its_stream_both_ways() {
        let (left, right) = duplex(4096);
        let (lr, lw) = split(left);
        let (rr, rw) = split(right);
        let (_lc, le) = Channel::start(lr, lw, &MUX_TAGS);
        let (_rc, mut re) = Channel::start(rr, rw, &MUX_TAGS);

        for &t in &MUX_TAGS {
            le[&t].send(vec![t; 3]).await.unwrap();
            le[&t].sender().send(vec![t; 4]).await.unwrap();
        }
        for &t in &MUX_TAGS {
            let ep = re.get_mut(&t).unwrap();
            assert_eq!(ep.tag(), t);
            assert_eq!(ep.recv().await.unwrap(), vec![t; 3]);
            assert_eq!(ep.recv().await.unwrap(), vec![t; 4]);
        }
        re[&tag::API].send(b"back".to_vec()).await.unwrap();
        let mut le = le;
        assert_eq!(
            le.get_mut(&tag::API).unwrap().recv().await.unwrap(),
            b"back"
        );
    }

    #[tokio::test]
    async fn mux_writes_plain_frames() {
        let (_ch, eps, mut theirs) = pair(&MUX_TAGS);
        eps[&tag::MCP].send(b"ping".to_vec()).await.unwrap();
        let frame = read_frame(&mut theirs).await.unwrap();
        assert_eq!((frame.tag, &frame.payload[..]), (tag::MCP, &b"ping"[..]));
    }

    #[tokio::test]
    async fn unknown_and_handshake_tags_are_dropped_and_the_mux_goes_on() {
        let (ch, mut eps, mut theirs) = pair(&MUX_TAGS);
        write_frame(&mut theirs, 0x7f, b"junk").await.unwrap();
        write_frame(&mut theirs, tag::HANDSHAKE, b"late hello")
            .await
            .unwrap();
        write_frame(&mut theirs, tag::API, b"real").await.unwrap();
        assert_eq!(
            eps.get_mut(&tag::API).unwrap().recv().await.unwrap(),
            b"real"
        );
        assert_eq!(ch.dropped_frames(), 2);
    }

    #[tokio::test]
    async fn oversize_frame_closes_the_mux_without_a_panic() {
        let (mut ch, mut eps, mut theirs) = pair(&MUX_TAGS);
        theirs.write_all(&u32::MAX.to_le_bytes()).await.unwrap();
        theirs.write_all(&[tag::MCP]).await.unwrap();
        ch.closed().await;
        for ep in eps.values_mut() {
            assert!(ep.recv().await.is_none());
        }
    }

    #[tokio::test]
    async fn truncated_frame_then_hangup_closes_every_stream() {
        let (mut ch, mut eps, mut theirs) = pair(&MUX_TAGS);
        theirs
            .write_all(&[9, 0, 0, 0, tag::MCP, b'x'])
            .await
            .unwrap();
        drop(theirs);
        ch.closed().await;
        for ep in eps.values_mut() {
            assert!(ep.recv().await.is_none());
        }
    }

    #[tokio::test]
    async fn send_after_the_channel_is_dropped_is_closed_not_a_panic() {
        let (ch, eps, _theirs) = pair(&MUX_TAGS);
        drop(ch);
        // The writer task is aborted; give the runtime a turn to drop its queue.
        let mut closed = false;
        for _ in 0..100 {
            if eps[&tag::MCP].send(b"x".to_vec()).await == Err(SendError::Closed) {
                closed = true;
                break;
            }
            tokio::task::yield_now().await;
        }
        assert!(closed);
    }

    #[tokio::test]
    async fn oversize_send_is_refused_and_the_stream_still_works() {
        let (_ch, eps, mut theirs) = pair(&MUX_TAGS);
        let err = eps[&tag::MCP].send(vec![0; MAX_FRAME + 1]).await;
        assert_eq!(err, Err(SendError::Oversize(MAX_FRAME + 1)));
        eps[&tag::MCP].send(b"ok".to_vec()).await.unwrap();
        assert_eq!(read_frame(&mut theirs).await.unwrap().payload, b"ok");
    }

    #[tokio::test]
    async fn a_flood_on_one_stream_is_held_by_the_byte_budget() {
        // Nobody reads PROXY. The peer may park at most the budget (plus one
        // frame the reader holds while it waits) before its writes stall.
        let (ours, mut theirs) = duplex(64 * 1024);
        let (r, w) = split(ours);
        let (_ch, _eps) = Channel::start(r, w, &MUX_TAGS);
        let chunk = vec![0u8; 4 * 1024 * 1024];
        let sent = AtomicU64::new(0);
        let flood = async {
            while write_frame(&mut theirs, tag::PROXY, &chunk).await.is_ok() {
                sent.fetch_add(chunk.len() as u64, Ordering::Relaxed);
            }
        };
        let stalled = tokio::time::timeout(std::time::Duration::from_millis(400), flood).await;
        assert!(stalled.is_err(), "the flood was never back-pressured");
        let parked = sent.load(Ordering::Relaxed) as usize;
        assert!(
            parked <= STREAM_BYTE_BUDGET + 2 * chunk.len(),
            "{parked} bytes were accepted from a stream nobody reads"
        );
    }
}
