//! Byte counters of a proxy listener (the lens shell's throughput figure):
//! every byte read from and written to the listener's clients, counted on
//! the client side of the listener by [`Counted`], a wrapper around the
//! accepted stream. Plain HTTP, CONNECT tunnels, TLS (as ciphertext),
//! HTTP/2 and WebSockets all pass through the one wrapper.
//!
//! The counters are two relaxed atomics: a reader takes a snapshot with
//! [`ProxyCounters::totals`] from any thread, without a lock.

use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// Bytes a listener's clients sent (`up`) and received (`down`), since the
/// counters were made. Shared by every connection of the listener.
#[derive(Debug, Default)]
pub struct ProxyCounters {
    up: AtomicU64,
    down: AtomicU64,
}

impl ProxyCounters {
    /// Fresh counters at zero.
    pub fn new() -> Arc<Self> {
        Arc::default()
    }

    /// `(up, down)`: bytes read from clients and bytes written to them.
    pub fn totals(&self) -> (u64, u64) {
        (
            self.up.load(Ordering::Relaxed),
            self.down.load(Ordering::Relaxed),
        )
    }

    fn add_up(&self, n: usize) {
        self.up
            .fetch_add(u64::try_from(n).unwrap_or(u64::MAX), Ordering::Relaxed);
    }

    fn add_down(&self, n: usize) {
        self.down
            .fetch_add(u64::try_from(n).unwrap_or(u64::MAX), Ordering::Relaxed);
    }
}

/// A stream whose reads and writes are added to [`ProxyCounters`].
#[derive(Debug)]
pub struct Counted<S> {
    inner: S,
    counters: Arc<ProxyCounters>,
}

impl<S> Counted<S> {
    /// Counts `inner`'s traffic into `counters`.
    pub fn new(inner: S, counters: Arc<ProxyCounters>) -> Self {
        Self { inner, counters }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Counted<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let r = Pin::new(&mut self.inner).poll_read(cx, buf);
        if let Poll::Ready(Ok(())) = r {
            let n = buf.filled().len().saturating_sub(before);
            self.counters.add_up(n);
        }
        r
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Counted<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        let r = Pin::new(&mut self.inner).poll_write(cx, data);
        if let Poll::Ready(Ok(n)) = r {
            self.counters.add_down(n);
        }
        r
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let r = Pin::new(&mut self.inner).poll_write_vectored(cx, bufs);
        if let Poll::Ready(Ok(n)) = r {
            self.counters.add_down(n);
        }
        r
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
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
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;

    #[tokio::test]
    async fn reads_count_up_and_writes_count_down() {
        let (a, mut b) = tokio::io::duplex(64);
        let counters = ProxyCounters::new();
        let mut c = Counted::new(a, counters.clone());
        b.write_all(b"hello").await.unwrap_or_default();
        let mut buf = [0u8; 16];
        let n = c.read(&mut buf).await.unwrap_or(0);
        assert_eq!(n, 5);
        c.write_all(b"abc").await.unwrap_or_default();
        assert_eq!(counters.totals(), (5, 3));
        drop(c);
        let mut rest = Vec::new();
        b.read_to_end(&mut rest).await.unwrap_or(0);
        assert_eq!(rest, b"abc");
    }
}
