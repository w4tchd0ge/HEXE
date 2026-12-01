//! The Familiar channel, HEXE side: transport, framing and the bind handshake.
//!
//! A Familiar is an agent runtime in a separate, **untrusted** qube. It reaches
//! HEXE over one byte duplex (qrexec in production). This module is the server
//! end of that pipe:
//!
//! - [`transport`]: the frame codec (`len || tag || payload`, 16 MiB cap) and
//!   the mux [`Channel`](transport::Channel) that splits the pipe into the MCP,
//!   API and PROXY streams;
//! - [`bind`]: the handshake that runs first — read `Hello`, check the
//!   protocol version, ask a [`BindContextProvider`], reply;
//! - [`duplex`]: where connections come from ([`FamiliarListener`]), with an
//!   in-memory and a loopback provider. No qrexec code lives here.
//!
//! [`accept`] ties them together: handshake, then mux, as one [`Session`].
//!
//! Every byte read here is hostile until proven otherwise. Nothing in this
//! module panics on input: lengths are bounded before anything is allocated,
//! and every malformed case is a typed error. The wire format is pinned by
//! `tests/fixtures/familiar/wire-v1.hex`, which the Familiar repository
//! checks its own codec against.
//!
//! - [`mcp`]: the MCP stream served by the Apprentice tool dispatcher, the
//!   Familiar bound as a Tier-3 worker and narrowed by the bind's
//!   `allowed_tools` (T2-A).
//!
//! What flows on the other two streams (the control API, the egress proxy)
//! and where tokens, scope and egress come from are later work; for those
//! this module only moves the bytes and carries the context it is given.

pub mod bind;
pub mod duplex;
pub mod mcp;
pub mod transport;

use tokio::io::{AsyncRead, AsyncWrite};

pub use bind::{
    accept_bind, accept_bind_within, BindContext, BindContextProvider, BindError, BindRefusal,
    BindRejected, BindResponse, EgressPolicy, FixedBindContext, Hello, Project, Scope,
    HANDSHAKE_TIMEOUT, MAX_HELLO, PROTO_VERSION,
};
pub use duplex::{FamiliarListener, LoopbackListener, MemoryDialer, MemoryListener};
pub use mcp::{
    effective_tool_names, familiar_offer, offered_tool_names, serve_mcp, McpServeError,
    FAMILIAR_ROLE,
};
pub use transport::{
    encode_frame, read_frame, read_frame_limited, tag, write_frame, Channel, Closed, Frame,
    FrameError, SendError, StreamEndpoint, StreamSender, Tag, UnknownTag, MAX_FRAME, MUX_TAGS,
};

/// A bound Familiar connection: the context it was given and its streams.
#[derive(Debug)]
pub struct Session {
    /// What the Familiar was told at bind.
    pub context: BindContext,
    /// The mux; dropping it closes the connection's tasks.
    pub channel: Channel,
    /// The MCP stream.
    pub mcp: StreamEndpoint,
    /// The control/read API stream.
    pub api: StreamEndpoint,
    /// The egress proxy stream.
    pub proxy: StreamEndpoint,
}

/// Serves the start of one connection: runs the bind handshake and, only when
/// it succeeds, starts the mux over the same halves. On any [`BindError`] the
/// halves are dropped and no stream is opened.
///
/// Must be called inside a tokio runtime.
pub async fn accept<R, W, P>(mut read: R, mut write: W, provider: &P) -> Result<Session, BindError>
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
    P: BindContextProvider + ?Sized,
{
    let context = accept_bind(&mut read, &mut write, provider).await?;
    let (channel, mut streams) = Channel::start(read, write, &MUX_TAGS);
    let (Some(mcp), Some(api), Some(proxy)) = (
        streams.remove(&tag::MCP),
        streams.remove(&tag::API),
        streams.remove(&tag::PROXY),
    ) else {
        // `Channel::start` opens one endpoint per tag in `MUX_TAGS`, so this
        // arm is not reached; it fails closed instead of panicking.
        return Err(BindError::Frame(FrameError::Closed));
    };
    Ok(Session {
        context,
        channel,
        mcp,
        api,
        proxy,
    })
}
