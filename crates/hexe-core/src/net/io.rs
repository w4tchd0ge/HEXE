//! Byte-stream plumbing shared by the client and the proxy.
//!
//! [`BufConn`] is a minimal buffered duplex stream: the HTTP/1 framing layer
//! reads into its buffer, inspects bytes in place and consumes exactly what
//! belongs to the current message, so nothing on the wire is reinterpreted.
//! [`Rewind`] replays bytes that were already read (e.g. the peeked first
//! bytes of a TLS ClientHello) before reading from the inner stream again.

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::{Buf, Bytes, BytesMut};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};

/// Any duplex byte stream we can box (TCP, TLS over TCP, test pipes).
pub trait Io: AsyncRead + AsyncWrite + Send + Unpin {}

impl<T: AsyncRead + AsyncWrite + Send + Unpin> Io for T {}

/// A boxed duplex byte stream.
pub type BoxIo = Box<dyn Io>;

/// Bytes requested from the socket per read.
const READ_CHUNK: usize = 16 * 1024;

/// A buffered duplex stream with an optional per-read idle timeout.
#[derive(Debug)]
pub struct BufConn<S> {
    io: S,
    buf: BytesMut,
    read_timeout: Option<Duration>,
}

impl<S> BufConn<S> {
    /// Wraps `io` with an empty buffer.
    pub fn new(io: S, read_timeout: Option<Duration>) -> Self {
        Self {
            io,
            buf: BytesMut::new(),
            read_timeout,
        }
    }

    /// Wraps `io`, pre-loading bytes that were already read from it.
    pub fn with_buffered(io: S, buffered: &[u8], read_timeout: Option<Duration>) -> Self {
        Self {
            io,
            buf: BytesMut::from(buffered),
            read_timeout,
        }
    }

    /// Bytes read from the stream but not yet consumed.
    pub fn buffer(&self) -> &[u8] {
        &self.buf
    }

    /// Removes and returns the first `n` buffered bytes (clamped to the
    /// buffer length).
    pub fn consume(&mut self, n: usize) -> Bytes {
        let n = n.min(self.buf.len());
        self.buf.split_to(n).freeze()
    }

    /// Drops the first `n` buffered bytes.
    pub fn discard(&mut self, n: usize) {
        let n = n.min(self.buf.len());
        self.buf.advance(n);
    }

    /// Changes the per-read idle timeout.
    pub fn set_read_timeout(&mut self, timeout: Option<Duration>) {
        self.read_timeout = timeout;
    }

    /// The inner stream.
    pub fn get_ref(&self) -> &S {
        &self.io
    }

    /// Splits into the inner stream and any unconsumed buffered bytes.
    pub fn into_parts(self) -> (S, Bytes) {
        (self.io, self.buf.freeze())
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> BufConn<S> {
    /// Reads more bytes into the buffer; `Ok(0)` means end of stream.
    /// Fails with [`io::ErrorKind::TimedOut`] if the read idles too long.
    pub async fn fill(&mut self) -> io::Result<usize> {
        self.buf.reserve(READ_CHUNK);
        let read = self.io.read_buf(&mut self.buf);
        match self.read_timeout {
            Some(limit) => match tokio::time::timeout(limit, read).await {
                Ok(r) => r,
                Err(_) => Err(io::Error::new(io::ErrorKind::TimedOut, "read timed out")),
            },
            None => read.await,
        }
    }

    /// True if the peer has neither closed the connection nor sent anything
    /// that was not asked for: only then may an idle one carry another
    /// request. Does not wait. After `false` the connection is spent (a byte
    /// may have been read off it).
    pub async fn is_quiet(&mut self) -> bool {
        if !self.buf.is_empty() {
            return false;
        }
        std::future::poll_fn(|cx| {
            let mut byte = [0u8; 1];
            let mut buf = ReadBuf::new(&mut byte);
            Poll::Ready(Pin::new(&mut self.io).poll_read(cx, &mut buf).is_pending())
        })
        .await
    }

    /// Writes all of `bytes` and flushes.
    pub async fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.io.write_all(bytes).await?;
        self.io.flush().await
    }

    /// Writes without flushing (for a run of pieces; call [`Self::flush`]).
    pub async fn write_unflushed(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.io.write_all(bytes).await
    }

    /// Flushes the inner stream.
    pub async fn flush(&mut self) -> io::Result<()> {
        self.io.flush().await
    }

    /// Shuts down the write half (best effort).
    pub async fn shutdown(&mut self) {
        let _ = self.io.shutdown().await;
    }
}

/// A stream that yields `prefix` before reading from `inner`.
#[derive(Debug)]
pub struct Rewind<S> {
    prefix: Bytes,
    inner: S,
}

impl<S> Rewind<S> {
    /// Replays `prefix`, then reads from `inner`.
    pub fn new(prefix: Bytes, inner: S) -> Self {
        Self { prefix, inner }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Rewind<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if !self.prefix.is_empty() {
            let n = self.prefix.len().min(buf.remaining());
            let chunk = self.prefix.split_to(n);
            buf.put_slice(&chunk);
            return Poll::Ready(Ok(()));
        }
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Rewind<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[tokio::test]
    async fn rewind_replays_prefix_then_inner() {
        let (mut a, b) = tokio::io::duplex(64);
        a.write_all(b"world").await.unwrap();
        drop(a);
        let mut r = Rewind::new(Bytes::from_static(b"hello "), b);
        let mut out = Vec::new();
        r.read_to_end(&mut out).await.unwrap();
        assert_eq!(out, b"hello world");
    }

    #[tokio::test]
    async fn fill_times_out() {
        let (_a, b) = tokio::io::duplex(64);
        let mut c = BufConn::new(b, Some(Duration::from_millis(20)));
        let err = c.fill().await.unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
    }

    #[tokio::test]
    async fn consume_is_clamped() {
        let (_a, b) = tokio::io::duplex(64);
        let mut c = BufConn::with_buffered(b, b"abc", None);
        assert_eq!(&c.consume(10)[..], b"abc");
        assert!(c.buffer().is_empty());
    }

    #[tokio::test]
    async fn quiet_means_open_and_silent() {
        let (mut a, b) = tokio::io::duplex(64);
        let mut c = BufConn::new(b, None);
        assert!(c.is_quiet().await);
        a.write_all(b"x").await.unwrap();
        assert!(!c.is_quiet().await, "unasked bytes");
        let (a, b) = tokio::io::duplex(64);
        let mut c = BufConn::new(b, None);
        drop(a);
        assert!(!c.is_quiet().await, "closed");
    }
}
