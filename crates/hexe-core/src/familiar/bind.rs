//! The bind handshake, server side.
//!
//! The Familiar opens the channel with one `HANDSHAKE` frame holding a JSON
//! [`Hello`]. HEXE answers with one `HANDSHAKE` frame holding a JSON
//! [`BindResponse`]: `{"status":"ok", …BindContext}` or
//! `{"status":"rejected","reason":…}`. Only after an `ok` do the same stream
//! halves go to the mux.
//!
//! [`accept_bind`] is fail-closed. A `Hello` that is late, oversized, on the
//! wrong tag, not JSON, of another protocol version, or refused by the
//! [`BindContextProvider`] ends in a typed [`BindError`], and the caller must
//! not start the mux. What is in the [`BindContext`] is the provider's
//! business; this module only carries it.

use std::fmt;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncWrite};

use super::transport::{read_frame_limited, tag, write_frame, FrameError};

/// The protocol version HEXE speaks. Any other version is refused.
pub const PROTO_VERSION: u32 = 1;

/// Largest `Hello` payload accepted (a version and a token; far below
/// [`MAX_FRAME`](super::transport::MAX_FRAME)).
pub const MAX_HELLO: usize = 64 * 1024;

/// How long the peer has to complete the handshake.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// The Familiar's opening message.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    /// The protocol version the Familiar speaks.
    pub proto_version: u32,
    /// The per-session token handed to the qube at spawn.
    pub token: String,
}

impl fmt::Debug for Hello {
    // The token is a secret: never let it reach a log line.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Hello")
            .field("proto_version", &self.proto_version)
            .field("token", &"<redacted>")
            .finish()
    }
}

/// The project a Familiar is bound to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    /// HEXE's project id.
    pub id: String,
    /// Human-readable project name.
    pub name: String,
}

/// The read-only copy of the scope the Familiar is told about.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scope {
    /// In-scope hosts / CIDRs / URL prefixes, in HEXE's spelling.
    pub targets: Vec<String>,
}

/// The egress policy HEXE assigns to this bind.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EgressPolicy {
    /// The egress mode label (for example `research` or `attack`).
    pub mode: String,
    /// The tag values the Familiar forwards on network tool calls.
    pub tags: Vec<String>,
}

/// Everything HEXE tells the Familiar at bind.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BindContext {
    /// The active project.
    pub project: Project,
    /// The target scope.
    pub scope: Scope,
    /// The egress policy.
    pub egress: EgressPolicy,
    /// The tool names allowed for this session.
    pub allowed_tools: Vec<String>,
}

/// The body of a refused bind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BindRejected {
    /// The reason shown to the Familiar's operator.
    pub reason: String,
}

/// HEXE's reply to a [`Hello`], as it is on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum BindResponse {
    /// Bound: the context follows, flattened beside `status`.
    Ok(BindContext),
    /// Refused.
    Rejected(BindRejected),
}

/// A provider's refusal. The reason goes to the (untrusted) peer, so it must
/// say nothing the qube should not learn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindRefusal {
    /// The reason sent to the peer.
    pub reason: String,
}

impl BindRefusal {
    /// A refusal with the given reason.
    pub fn new(reason: impl Into<String>) -> Self {
        BindRefusal {
            reason: reason.into(),
        }
    }
}

/// Decides a bind: checks the token and names the context for the session.
///
/// Called only for a well-formed `Hello` of the supported version.
pub trait BindContextProvider: Send + Sync {
    /// The context for this session, or a refusal.
    fn bind(&self, hello: &Hello) -> Result<BindContext, BindRefusal>;
}

/// A provider with one fixed token and one fixed context. Stands in until the
/// spawner mints tokens and the project supplies scope and egress.
#[derive(Clone)]
pub struct FixedBindContext {
    token_digest: [u8; 32],
    context: BindContext,
}

impl FixedBindContext {
    /// Accepts exactly `token` and answers with `context`. An empty token is
    /// never accepted.
    pub fn new(token: &str, context: BindContext) -> Self {
        FixedBindContext {
            token_digest: digest(token),
            context,
        }
    }
}

impl fmt::Debug for FixedBindContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FixedBindContext")
            .field("context", &self.context)
            .finish_non_exhaustive()
    }
}

impl BindContextProvider for FixedBindContext {
    fn bind(&self, hello: &Hello) -> Result<BindContext, BindRefusal> {
        // Compare digests without an early exit, so neither the token's
        // length nor a matching prefix shows in the timing.
        let got = digest(&hello.token);
        let diff = got
            .iter()
            .zip(self.token_digest.iter())
            .fold(0u8, |acc, (a, b)| acc | (a ^ b));
        if hello.token.is_empty() || diff != 0 {
            return Err(BindRefusal::new("bind refused"));
        }
        Ok(self.context.clone())
    }
}

fn digest(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}

/// The handshake failed. Every variant is final: do not start the mux.
#[derive(Debug, thiserror::Error)]
pub enum BindError {
    /// The `Hello` frame could not be read or the reply not written.
    #[error("handshake frame: {0}")]
    Frame(#[from] FrameError),
    /// The first frame was not on the handshake tag.
    #[error("unexpected stream tag {0:#04x} during the handshake")]
    UnexpectedTag(u8),
    /// The `Hello` payload was not a valid `Hello`.
    #[error("handshake decode: {0}")]
    Decode(#[source] serde_json::Error),
    /// The reply could not be serialised.
    #[error("handshake encode: {0}")]
    Encode(#[source] serde_json::Error),
    /// The peer speaks another protocol version.
    #[error("unsupported protocol version {got} (this side speaks {supported})")]
    UnsupportedVersion {
        /// The version the peer sent.
        got: u32,
        /// The version this side speaks.
        supported: u32,
    },
    /// The provider refused the bind.
    #[error("bind refused: {0}")]
    Refused(String),
    /// The peer did not complete the handshake in time.
    #[error("handshake timed out")]
    Timeout,
}

/// Runs the server side of the handshake with [`HANDSHAKE_TIMEOUT`].
pub async fn accept_bind<R, W, P>(
    read: &mut R,
    write: &mut W,
    provider: &P,
) -> Result<BindContext, BindError>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
    P: BindContextProvider + ?Sized,
{
    accept_bind_within(read, write, provider, HANDSHAKE_TIMEOUT).await
}

/// Runs the server side of the handshake: reads the `Hello`, checks the
/// version, asks `provider`, writes the reply. Returns the context only when
/// an `ok` reply was written in full; the whole exchange must finish within
/// `limit`. Reads exactly one frame, so the halves can go to the mux after.
pub async fn accept_bind_within<R, W, P>(
    read: &mut R,
    write: &mut W,
    provider: &P,
    limit: Duration,
) -> Result<BindContext, BindError>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
    P: BindContextProvider + ?Sized,
{
    match tokio::time::timeout(limit, handshake(read, write, provider)).await {
        Ok(result) => result,
        Err(_) => Err(BindError::Timeout),
    }
}

async fn handshake<R, W, P>(
    read: &mut R,
    write: &mut W,
    provider: &P,
) -> Result<BindContext, BindError>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
    P: BindContextProvider + ?Sized,
{
    match decide(read, provider).await {
        Ok(context) => {
            let reply = BindResponse::Ok(context);
            let bytes = serde_json::to_vec(&reply).map_err(BindError::Encode)?;
            write_frame(write, tag::HANDSHAKE, &bytes).await?;
            match reply {
                BindResponse::Ok(context) => Ok(context),
                // Built as `Ok` three lines up; kept total instead of a panic.
                BindResponse::Rejected(r) => Err(BindError::Refused(r.reason)),
            }
        }
        Err(error) => {
            // Tell the peer why, best effort; the error we return is the
            // refusal itself, not a failure to deliver it.
            if let Some(reason) = peer_reason(&error) {
                let reply = BindResponse::Rejected(BindRejected { reason });
                if let Ok(bytes) = serde_json::to_vec(&reply) {
                    let _ = write_frame(write, tag::HANDSHAKE, &bytes).await;
                }
            }
            Err(error)
        }
    }
}

/// Reads and judges the `Hello`.
async fn decide<R, P>(read: &mut R, provider: &P) -> Result<BindContext, BindError>
where
    R: AsyncRead + Unpin,
    P: BindContextProvider + ?Sized,
{
    let frame = read_frame_limited(read, MAX_HELLO).await?;
    if frame.tag != tag::HANDSHAKE {
        return Err(BindError::UnexpectedTag(frame.tag));
    }
    let hello: Hello = serde_json::from_slice(&frame.payload).map_err(BindError::Decode)?;
    if hello.proto_version != PROTO_VERSION {
        return Err(BindError::UnsupportedVersion {
            got: hello.proto_version,
            supported: PROTO_VERSION,
        });
    }
    provider
        .bind(&hello)
        .map_err(|refusal| BindError::Refused(refusal.reason))
}

/// What a refused peer is told. `None` when the stream itself is broken.
fn peer_reason(error: &BindError) -> Option<String> {
    match error {
        BindError::UnsupportedVersion { got, supported } => Some(format!(
            "unsupported protocol version {got} (HEXE speaks {supported})"
        )),
        BindError::Refused(reason) => Some(reason.clone()),
        BindError::Decode(_) | BindError::UnexpectedTag(_) => Some("malformed hello".to_owned()),
        BindError::Frame(FrameError::Oversize { .. }) => Some("hello too large".to_owned()),
        BindError::Frame(_) | BindError::Encode(_) | BindError::Timeout => None,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::familiar::transport::{encode_frame, read_frame, MAX_FRAME};
    use tokio::io::{duplex, split, AsyncWriteExt};

    fn demo() -> BindContext {
        BindContext {
            project: Project {
                id: "p1".into(),
                name: "demo".into(),
            },
            scope: Scope {
                targets: vec!["10.0.0.0/24".into()],
            },
            egress: EgressPolicy {
                mode: "research".into(),
                tags: vec!["research".into()],
            },
            allowed_tools: vec!["send_request".into()],
        }
    }

    fn provider() -> FixedBindContext {
        FixedBindContext::new("good", demo())
    }

    /// Feeds `wire` to the server and returns its result and its reply bytes.
    async fn run(wire: &[u8]) -> (Result<BindContext, BindError>, Vec<u8>) {
        let mut reply = Vec::new();
        let result = accept_bind(&mut &wire[..], &mut reply, &provider()).await;
        (result, reply)
    }

    async fn rejected_reason(reply: &[u8]) -> String {
        let frame = read_frame(&mut &reply[..]).await.unwrap();
        assert_eq!(frame.tag, tag::HANDSHAKE);
        match serde_json::from_slice::<BindResponse>(&frame.payload).unwrap() {
            BindResponse::Rejected(r) => r.reason,
            BindResponse::Ok(_) => panic!("expected a rejection"),
        }
    }

    fn hello(version: u32, token: &str) -> Vec<u8> {
        let json = serde_json::to_vec(&Hello {
            proto_version: version,
            token: token.into(),
        })
        .unwrap();
        encode_frame(tag::HANDSHAKE, &json).unwrap()
    }

    #[tokio::test]
    async fn good_token_binds_and_the_reply_is_the_ok_envelope() {
        let (result, reply) = run(&hello(PROTO_VERSION, "good")).await;
        assert_eq!(result.unwrap(), demo());
        let frame = read_frame(&mut &reply[..]).await.unwrap();
        assert_eq!(frame.tag, tag::HANDSHAKE);
        assert_eq!(
            String::from_utf8(frame.payload).unwrap(),
            r#"{"status":"ok","project":{"id":"p1","name":"demo"},"scope":{"targets":["10.0.0.0/24"]},"egress":{"mode":"research","tags":["research"]},"allowed_tools":["send_request"]}"#
        );
    }

    #[tokio::test]
    async fn bad_or_empty_token_is_refused_without_detail() {
        for token in ["wrong", "", "goo", "good "] {
            let (result, reply) = run(&hello(PROTO_VERSION, token)).await;
            assert!(matches!(result, Err(BindError::Refused(_))), "{token:?}");
            assert_eq!(rejected_reason(&reply).await, "bind refused");
        }
        // An empty configured token accepts nothing, the empty token included.
        let open = FixedBindContext::new("", demo());
        let mut reply = Vec::new();
        let wire = hello(PROTO_VERSION, "");
        let result = accept_bind(&mut &wire[..], &mut reply, &open).await;
        assert!(matches!(result, Err(BindError::Refused(_))));
    }

    #[tokio::test]
    async fn wrong_version_is_refused_before_the_provider_is_asked() {
        struct Never;
        impl BindContextProvider for Never {
            fn bind(&self, _: &Hello) -> Result<BindContext, BindRefusal> {
                panic!("the provider must not see another version");
            }
        }
        for version in [0, 2, u32::MAX] {
            let wire = hello(version, "good");
            let mut reply = Vec::new();
            let result = accept_bind(&mut &wire[..], &mut reply, &Never).await;
            assert!(matches!(
                result,
                Err(BindError::UnsupportedVersion { got, supported: PROTO_VERSION }) if got == version
            ));
            assert!(rejected_reason(&reply)
                .await
                .contains("unsupported protocol version"));
        }
    }

    #[tokio::test]
    async fn garbage_hello_payloads_are_decode_errors() {
        let payloads: [&[u8]; 12] = [
            b"",
            b"{",
            b"null",
            b"[]",
            b"\xff\xfe\x00garbage",
            br#"{"proto_version":1}"#,
            br#"{"token":"good"}"#,
            br#"{"proto_version":"1","token":"good"}"#,
            br#"{"proto_version":-1,"token":"good"}"#,
            br#"{"proto_version":4294967296,"token":"good"}"#,
            br#"{"proto_version":1,"token":7}"#,
            br#"{"proto_version":1,"token":"good","token":"good"}"#,
        ];
        for payload in payloads {
            let wire = encode_frame(tag::HANDSHAKE, payload).unwrap();
            let (result, reply) = run(&wire).await;
            assert!(matches!(result, Err(BindError::Decode(_))), "{payload:?}");
            assert_eq!(rejected_reason(&reply).await, "malformed hello");
        }
        // Deep nesting hits serde_json's recursion limit, not the stack.
        let deep = vec![b'['; 60_000];
        let wire = encode_frame(tag::HANDSHAKE, &deep).unwrap();
        assert!(matches!(run(&wire).await.0, Err(BindError::Decode(_))));
    }

    #[tokio::test]
    async fn a_hello_on_another_tag_is_refused() {
        let json = serde_json::to_vec(&Hello {
            proto_version: PROTO_VERSION,
            token: "good".into(),
        })
        .unwrap();
        for t in [tag::MCP, tag::API, tag::PROXY, 0x04, 0xff] {
            let wire = encode_frame(t, &json).unwrap();
            let (result, reply) = run(&wire).await;
            assert!(matches!(result, Err(BindError::UnexpectedTag(got)) if got == t));
            assert_eq!(rejected_reason(&reply).await, "malformed hello");
        }
    }

    #[tokio::test]
    async fn oversize_hello_is_refused_before_it_is_read() {
        for claimed in [MAX_HELLO as u32 + 1, MAX_FRAME as u32, u32::MAX] {
            let mut wire = claimed.to_le_bytes().to_vec();
            wire.push(tag::HANDSHAKE);
            let (result, reply) = run(&wire).await;
            assert!(matches!(
                result,
                Err(BindError::Frame(FrameError::Oversize {
                    max: MAX_HELLO,
                    ..
                }))
            ));
            assert_eq!(rejected_reason(&reply).await, "hello too large");
        }
    }

    #[tokio::test]
    async fn truncated_hello_is_a_frame_error_and_gets_no_reply() {
        let wire = hello(PROTO_VERSION, "good");
        let (result, reply) = run(&wire[..0]).await;
        assert!(matches!(result, Err(BindError::Frame(FrameError::Closed))));
        assert!(reply.is_empty());
        for cut in 1..wire.len() {
            let (result, reply) = run(&wire[..cut]).await;
            assert!(
                matches!(result, Err(BindError::Frame(FrameError::Truncated))),
                "cut at {cut}"
            );
            assert!(reply.is_empty());
        }
    }

    #[tokio::test]
    async fn a_silent_peer_times_out() {
        let (_client, server) = duplex(64);
        let (mut sr, mut sw) = split(server);
        let result =
            accept_bind_within(&mut sr, &mut sw, &provider(), Duration::from_millis(30)).await;
        assert!(matches!(result, Err(BindError::Timeout)));
    }

    #[tokio::test]
    async fn a_peer_that_never_reads_the_reply_times_out() {
        // The pipe is too small for the reply and the client never reads it.
        let (mut client, server) = duplex(16);
        let (mut sr, mut sw) = split(server);
        let wire = hello(PROTO_VERSION, "good");
        let feeder = tokio::spawn(async move {
            client.write_all(&wire).await.unwrap();
            client
        });
        let result =
            accept_bind_within(&mut sr, &mut sw, &provider(), Duration::from_millis(100)).await;
        assert!(matches!(result, Err(BindError::Timeout)));
        drop(feeder);
    }

    #[tokio::test]
    async fn the_handshake_reads_exactly_one_frame() {
        let mut wire = hello(PROTO_VERSION, "good");
        wire.extend(encode_frame(tag::MCP, b"first mux frame").unwrap());
        let mut r = &wire[..];
        let mut reply = Vec::new();
        accept_bind(&mut r, &mut reply, &provider()).await.unwrap();
        let next = read_frame(&mut r).await.unwrap();
        assert_eq!(
            (next.tag, &next.payload[..]),
            (tag::MCP, &b"first mux frame"[..])
        );
    }

    #[test]
    fn debug_never_prints_the_token() {
        let h = Hello {
            proto_version: 1,
            token: "s3cret-token".into(),
        };
        assert!(!format!("{h:?}").contains("s3cret"));
        let p = FixedBindContext::new("s3cret-token", demo());
        assert!(!format!("{p:?}").contains("s3cret"));
    }

    #[test]
    fn the_rejected_envelope_matches_the_reference_shape() {
        let reply = BindResponse::Rejected(BindRejected {
            reason: "bad token".into(),
        });
        assert_eq!(
            serde_json::to_string(&reply).unwrap(),
            r#"{"status":"rejected","reason":"bad token"}"#
        );
    }
}
