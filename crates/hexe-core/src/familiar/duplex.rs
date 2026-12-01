//! Where a Familiar connection comes from.
//!
//! The transport works over any pair of byte halves. [`FamiliarListener`] is
//! the seam a real qrexec endpoint will sit behind; until then two providers
//! exist for development and tests: [`MemoryListener`] (an in-process
//! `tokio::io::duplex`) and [`LoopbackListener`] (a loopback-only TCP socket).

use std::future::Future;
use std::io;
use std::net::SocketAddr;

use tokio::io::{AsyncRead, AsyncWrite, DuplexStream, ReadHalf, WriteHalf};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

/// Buffer of one in-memory connection, per direction.
const MEMORY_PIPE: usize = 64 * 1024;

/// Connections waiting to be accepted on a [`MemoryListener`].
const MEMORY_BACKLOG: usize = 16;

/// A source of Familiar connections, each handed out as its two halves.
pub trait FamiliarListener: Send {
    /// The read half of a connection.
    type Read: AsyncRead + Unpin + Send + 'static;
    /// The write half of a connection.
    type Write: AsyncWrite + Unpin + Send + 'static;

    /// Waits for the next connection.
    fn accept(&mut self) -> impl Future<Output = io::Result<(Self::Read, Self::Write)>> + Send;
}

/// An in-process listener; connections are made with its [`MemoryDialer`].
#[derive(Debug)]
pub struct MemoryListener {
    incoming: mpsc::Receiver<DuplexStream>,
}

/// The dialling side of a [`MemoryListener`].
#[derive(Debug, Clone)]
pub struct MemoryDialer {
    outgoing: mpsc::Sender<DuplexStream>,
}

impl MemoryListener {
    /// A listener and the dialer that reaches it.
    pub fn new() -> (MemoryListener, MemoryDialer) {
        let (outgoing, incoming) = mpsc::channel(MEMORY_BACKLOG);
        (MemoryListener { incoming }, MemoryDialer { outgoing })
    }
}

impl MemoryDialer {
    /// Opens a connection and returns the dialling end.
    pub async fn dial(&self) -> io::Result<DuplexStream> {
        let (ours, theirs) = tokio::io::duplex(MEMORY_PIPE);
        self.outgoing
            .send(theirs)
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::ConnectionRefused, "listener is gone"))?;
        Ok(ours)
    }
}

impl FamiliarListener for MemoryListener {
    type Read = ReadHalf<DuplexStream>;
    type Write = WriteHalf<DuplexStream>;

    async fn accept(&mut self) -> io::Result<(Self::Read, Self::Write)> {
        match self.incoming.recv().await {
            Some(stream) => Ok(tokio::io::split(stream)),
            None => Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "every dialer is gone",
            )),
        }
    }
}

/// A TCP listener that only ever binds a loopback address.
#[derive(Debug)]
pub struct LoopbackListener {
    inner: TcpListener,
}

impl LoopbackListener {
    /// Binds `addr`, refusing any address that is not loopback.
    pub async fn bind(addr: SocketAddr) -> io::Result<LoopbackListener> {
        if !addr.ip().is_loopback() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the Familiar development listener binds loopback only",
            ));
        }
        Ok(LoopbackListener {
            inner: TcpListener::bind(addr).await?,
        })
    }

    /// The bound address (useful after binding port 0).
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.inner.local_addr()
    }
}

impl FamiliarListener for LoopbackListener {
    type Read = OwnedReadHalf;
    type Write = OwnedWriteHalf;

    async fn accept(&mut self) -> io::Result<(Self::Read, Self::Write)> {
        let (stream, _peer) = self.inner.accept().await?;
        Ok(stream.into_split())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn memory_listener_hands_out_the_far_end() {
        let (mut listener, dialer) = MemoryListener::new();
        let mut client = dialer.dial().await.unwrap();
        let (mut r, mut w) = listener.accept().await.unwrap();
        client.write_all(b"ping").await.unwrap();
        let mut buf = [0u8; 4];
        r.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"ping");
        w.write_all(b"pong").await.unwrap();
        client.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"pong");
    }

    #[tokio::test]
    async fn memory_listener_reports_gone_peers_as_errors() {
        let (mut listener, dialer) = MemoryListener::new();
        drop(dialer);
        assert!(listener.accept().await.is_err());
        let (listener, dialer) = MemoryListener::new();
        drop(listener);
        assert!(dialer.dial().await.is_err());
    }

    #[tokio::test]
    async fn loopback_listener_refuses_other_addresses() {
        for addr in ["0.0.0.0:0", "192.0.2.1:0", "[::]:0"] {
            let err = LoopbackListener::bind(addr.parse().unwrap())
                .await
                .unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        }
    }
}
