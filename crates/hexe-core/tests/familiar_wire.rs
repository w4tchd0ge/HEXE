//! FT1: the Familiar channel against its golden wire fixture, and a whole
//! session (handshake, then mux) over the in-memory and loopback providers.
//!
//! The fixture `fixtures/familiar/wire-v1.hex` is the cross-repository
//! contract: the Familiar checks its own codec against the same file.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;

use hexe_core::familiar::{
    self, accept_bind, encode_frame, read_frame, tag, write_frame, BindContext, BindError,
    BindRejected, BindResponse, EgressPolicy, FamiliarListener, FixedBindContext, Frame,
    FrameError, Hello, LoopbackListener, MemoryListener, Project, Scope, MAX_FRAME, PROTO_VERSION,
};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};

const FIXTURE: &str = include_str!("fixtures/familiar/wire-v1.hex");
const TOKEN: &str = "fixture-token";

fn fixture() -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    for line in FIXTURE.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (name, hex) = line.split_once(' ').expect("`<name> <hex>`");
        assert_eq!(hex.len() % 2, 0, "{name}: odd hex length");
        let bytes = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("hex"))
            .collect();
        assert!(out.insert(name.to_owned(), bytes).is_none(), "{name} twice");
    }
    out
}

fn context() -> BindContext {
    BindContext {
        project: Project {
            id: "p1".into(),
            name: "demo".into(),
        },
        scope: Scope {
            targets: vec!["10.0.0.0/24".into(), "https://app.example.test/".into()],
        },
        egress: EgressPolicy {
            mode: "research".into(),
            tags: vec!["research".into()],
        },
        allowed_tools: vec!["query_history".into(), "send_request".into()],
    }
}

fn provider() -> FixedBindContext {
    FixedBindContext::new(TOKEN, context())
}

/// The canonical value of every fixture frame: `(name, tag, payload)`.
fn canonical() -> Vec<(&'static str, u8, Vec<u8>)> {
    let hello = Hello {
        proto_version: PROTO_VERSION,
        token: TOKEN.into(),
    };
    let rejected = BindResponse::Rejected(BindRejected {
        reason: "bind refused".into(),
    });
    vec![
        ("hello", tag::HANDSHAKE, serde_json::to_vec(&hello).unwrap()),
        (
            "bind_ok",
            tag::HANDSHAKE,
            serde_json::to_vec(&BindResponse::Ok(context())).unwrap(),
        ),
        (
            "bind_rejected",
            tag::HANDSHAKE,
            serde_json::to_vec(&rejected).unwrap(),
        ),
        (
            "mcp",
            tag::MCP,
            b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n".to_vec(),
        ),
        ("api", tag::API, b"api-probe".to_vec()),
        ("proxy", tag::PROXY, b"\x00\xff\x80\r\nraw".to_vec()),
        ("empty", tag::MCP, Vec::new()),
    ]
}

#[tokio::test]
async fn the_codec_produces_exactly_the_fixture_bytes() {
    let fixture = fixture();
    let canonical = canonical();
    assert_eq!(fixture.len(), canonical.len(), "fixture and test disagree");
    for (name, tag, payload) in canonical {
        let golden = &fixture[name];
        assert_eq!(&encode_frame(tag, &payload).unwrap(), golden, "{name}");
        let mut written = Vec::new();
        write_frame(&mut written, tag, &payload).await.unwrap();
        assert_eq!(&written, golden, "{name}");
    }
}

#[tokio::test]
async fn the_codec_consumes_the_fixture_bytes() {
    let fixture = fixture();
    for (name, tag, payload) in canonical() {
        let mut wire = &fixture[name][..];
        let frame = read_frame(&mut wire).await.unwrap();
        assert_eq!(frame, Frame { tag, payload }, "{name}");
        assert!(wire.is_empty(), "{name}: bytes left over");
    }
    // The typed messages decode from the golden payloads.
    let hello = read_frame(&mut &fixture["hello"][..]).await.unwrap();
    let hello: Hello = serde_json::from_slice(&hello.payload).unwrap();
    assert_eq!((hello.proto_version, hello.token.as_str()), (1, TOKEN));
    let ok = read_frame(&mut &fixture["bind_ok"][..]).await.unwrap();
    assert_eq!(
        serde_json::from_slice::<BindResponse>(&ok.payload).unwrap(),
        BindResponse::Ok(context())
    );
    let no = read_frame(&mut &fixture["bind_rejected"][..])
        .await
        .unwrap();
    assert!(matches!(
        serde_json::from_slice::<BindResponse>(&no.payload).unwrap(),
        BindResponse::Rejected(r) if r.reason == "bind refused"
    ));
}

#[tokio::test]
async fn the_server_answers_the_golden_hello_with_the_golden_replies() {
    let fixture = fixture();
    let mut reply = Vec::new();
    let bound = accept_bind(&mut &fixture["hello"][..], &mut reply, &provider())
        .await
        .unwrap();
    assert_eq!(bound, context());
    assert_eq!(reply, fixture["bind_ok"]);

    let other = FixedBindContext::new("another-token", context());
    let mut reply = Vec::new();
    let refused = accept_bind(&mut &fixture["hello"][..], &mut reply, &other).await;
    assert!(matches!(refused, Err(BindError::Refused(_))));
    assert_eq!(reply, fixture["bind_rejected"]);
}

/// The Familiar's side of the handshake, written out by hand from the
/// protocol: one `Hello` frame out, one reply frame in.
async fn dial<R, W>(read: &mut R, write: &mut W, version: u32, token: &str) -> BindResponse
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let hello = format!(r#"{{"proto_version":{version},"token":"{token}"}}"#);
    write_frame(write, tag::HANDSHAKE, hello.as_bytes())
        .await
        .unwrap();
    let frame = read_frame(read).await.unwrap();
    assert_eq!(frame.tag, tag::HANDSHAKE);
    serde_json::from_slice(&frame.payload).unwrap()
}

/// Binds, then exchanges one payload per stream in each direction.
async fn whole_session<L: FamiliarListener>(
    listener: &mut L,
    mut client_read: impl AsyncRead + Unpin,
    mut client_write: impl AsyncWrite + Unpin,
) {
    let provider = provider();
    let (server, reply) = tokio::join!(
        async {
            let (r, w) = listener.accept().await.unwrap();
            familiar::accept(r, w, &provider).await
        },
        dial(&mut client_read, &mut client_write, PROTO_VERSION, TOKEN),
    );
    let mut session = server.unwrap();
    assert_eq!(reply, BindResponse::Ok(context()));
    assert_eq!(session.context, context());

    // Familiar → HEXE: each tag lands on its own stream; a stray tag is dropped.
    write_frame(&mut client_write, tag::PROXY, b"to-proxy")
        .await
        .unwrap();
    write_frame(&mut client_write, 0x2a, b"stray")
        .await
        .unwrap();
    write_frame(&mut client_write, tag::MCP, b"to-mcp")
        .await
        .unwrap();
    write_frame(&mut client_write, tag::API, b"to-api")
        .await
        .unwrap();
    assert_eq!(session.mcp.recv().await.unwrap(), b"to-mcp");
    assert_eq!(session.api.recv().await.unwrap(), b"to-api");
    assert_eq!(session.proxy.recv().await.unwrap(), b"to-proxy");
    assert_eq!(session.channel.dropped_frames(), 1);

    // HEXE → Familiar: plain tagged frames, in the order they were queued.
    session.api.send(b"from-api".to_vec()).await.unwrap();
    session.mcp.send(b"from-mcp".to_vec()).await.unwrap();
    session.proxy.send(b"from-proxy".to_vec()).await.unwrap();
    for (tag, payload) in [
        (tag::API, &b"from-api"[..]),
        (tag::MCP, b"from-mcp"),
        (tag::PROXY, b"from-proxy"),
    ] {
        let frame = read_frame(&mut client_read).await.unwrap();
        assert_eq!((frame.tag, &frame.payload[..]), (tag, payload));
    }

    // The Familiar hangs up: every stream ends, nothing panics.
    client_write.shutdown().await.unwrap();
    drop(client_write);
    drop(client_read);
    session.channel.closed().await;
    assert!(session.mcp.recv().await.is_none());
    assert!(session.api.recv().await.is_none());
    assert!(session.proxy.recv().await.is_none());
}

#[tokio::test]
async fn a_whole_session_over_the_memory_provider() {
    let (mut listener, dialer) = MemoryListener::new();
    let client = dialer.dial().await.unwrap();
    let (r, w) = tokio::io::split(client);
    whole_session(&mut listener, r, w).await;
}

#[tokio::test]
async fn a_whole_session_over_loopback_tcp() {
    let mut listener = LoopbackListener::bind("127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    let client = tokio::net::TcpStream::connect(listener.local_addr().unwrap())
        .await
        .unwrap();
    let (r, w) = client.into_split();
    whole_session(&mut listener, r, w).await;
}

/// Runs `familiar::accept` against a client that sends `wire` and returns the
/// server's result with whatever the client was told.
async fn refused(wire: Vec<u8>) -> (BindError, Option<BindResponse>) {
    let (mut listener, dialer) = MemoryListener::new();
    let mut client = dialer.dial().await.unwrap();
    client.write_all(&wire).await.unwrap();
    client.shutdown().await.unwrap();
    let (r, w) = listener.accept().await.unwrap();
    let error = familiar::accept(r, w, &provider())
        .await
        .expect_err("the bind must be refused");
    let reply = match read_frame(&mut client).await {
        Ok(frame) => Some(serde_json::from_slice(&frame.payload).unwrap()),
        Err(_) => None,
    };
    // No mux was started: the server's halves are gone, so the pipe is at EOF.
    assert!(matches!(
        read_frame(&mut client).await,
        Err(FrameError::Closed)
    ));
    (error, reply)
}

#[tokio::test]
async fn hostile_openings_are_typed_errors_and_never_start_the_mux() {
    let hello = |version: u32, token: &str| {
        let json = format!(r#"{{"proto_version":{version},"token":"{token}"}}"#);
        encode_frame(tag::HANDSHAKE, json.as_bytes()).unwrap()
    };

    // Wrong protocol version.
    let (error, reply) = refused(hello(PROTO_VERSION + 1, TOKEN)).await;
    assert!(matches!(
        error,
        BindError::UnsupportedVersion {
            got: 2,
            supported: 1
        }
    ));
    assert!(matches!(reply, Some(BindResponse::Rejected(_))));

    // Wrong token.
    let (error, reply) = refused(hello(PROTO_VERSION, "nope")).await;
    assert!(matches!(error, BindError::Refused(_)));
    assert!(matches!(reply, Some(BindResponse::Rejected(_))));

    // Garbage handshake payload.
    let (error, reply) = refused(encode_frame(tag::HANDSHAKE, b"\x00\xffnot json").unwrap()).await;
    assert!(matches!(error, BindError::Decode(_)));
    assert!(matches!(reply, Some(BindResponse::Rejected(_))));

    // A mux frame, or an unknown tag, before any handshake.
    for t in [tag::MCP, 0x99] {
        let (error, _) = refused(encode_frame(t, b"{}").unwrap()).await;
        assert!(matches!(error, BindError::UnexpectedTag(got) if got == t));
    }

    // Oversize length prefix: refused from the five header bytes alone.
    for claimed in [MAX_FRAME as u32 + 1, u32::MAX] {
        let mut wire = claimed.to_le_bytes().to_vec();
        wire.push(tag::HANDSHAKE);
        let (error, _) = refused(wire).await;
        assert!(matches!(
            error,
            BindError::Frame(FrameError::Oversize { .. })
        ));
    }

    // Truncated frame, and a peer that says nothing at all.
    let mut cut = hello(PROTO_VERSION, TOKEN);
    cut.truncate(cut.len() - 3);
    let (error, reply) = refused(cut).await;
    assert!(matches!(error, BindError::Frame(FrameError::Truncated)));
    assert!(reply.is_none());
    let (error, reply) = refused(Vec::new()).await;
    assert!(matches!(error, BindError::Frame(FrameError::Closed)));
    assert!(reply.is_none());
}
