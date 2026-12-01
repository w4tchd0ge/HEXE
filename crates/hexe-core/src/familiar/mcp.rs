//! The Familiar's MCP stream, served by the Apprentice tool dispatcher (T2-A).
//!
//! After the bind, the mux's `MCP` stream ([`tag::MCP`]) carries
//! newline-delimited JSON-RPC. [`serve_mcp`] hands that stream to the one MCP
//! server HEXE has, [`serve_connection_allowing`], so the Familiar reaches the
//! same tools, through the same dispatch, gates and input checks, as every
//! other caller. There is no second tool system here.
//!
//! # Who the Familiar is to the dispatcher
//!
//! The Familiar is a **Tier-3 worker**: [`FAMILIAR_ROLE`] is [`Role::Worker`],
//! and the offer is the worker's ([`familiar_offer`]). [`serve_mcp`] refuses
//! any facade whose [`ApprenticeTools::role`] is something else, so the role
//! cannot be chosen by the caller of this function, and never by the peer.
//! The [`Tier`] is the caller's (the operator's opt-in): at
//! [`Tier::ReadOnly`] a worker is offered no target-touching tool at all; the
//! send tools and the external-tool shell exist only at [`Tier::Send`].
//!
//! # The allow-list never widens the offer
//!
//! `BindContext::allowed_tools` becomes a [`ToolAllow`]. A tool is listed and
//! dispatched only when the worker's offer includes it **and** the list names
//! it ([`effective_tool_names`]). A name on the list that the offer does not
//! include is an unknown tool, as it is for every caller. An empty list
//! permits nothing.
//!
//! # Hostile input
//!
//! Frames are joined into one byte stream and read by the protocol's own
//! line reader, so its caps apply unchanged (a line over 1 MiB is a parse
//! error, not memory). Nothing here parses a payload or panics on one.

use std::io;

use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader, DuplexStream};

use super::transport::{tag, StreamEndpoint, StreamSender, MAX_FRAME};
use crate::apprentice::protocol::{serve_connection_allowing, ToolAllow};
use crate::apprentice::role::{Offer, Role};
use crate::apprentice::tier::Tier;
use crate::apprentice::tier3::worker_offer;
use crate::apprentice::tools::{self, ApprenticeTools};

/// The role every Familiar MCP stream is served as: a Tier-3 worker.
pub const FAMILIAR_ROLE: Role = Role::Worker;

/// Bytes buffered between the mux and the protocol loop, per direction.
const PIPE: usize = 64 * 1024;

/// The Familiar's MCP stream could not be served, or ended with an error.
#[derive(Debug, thiserror::Error)]
pub enum McpServeError {
    /// The endpoint is not the mux's MCP stream.
    #[error("stream tag {0:#04x} is not the MCP stream")]
    WrongStream(u8),
    /// The facade is not a worker's; the Familiar is served as a worker only.
    #[error("the Familiar is served as a worker; this facade belongs to {0}")]
    NotWorker(&'static str),
    /// The worker's offer breaks the Tier-3 confinement invariant.
    #[error("refusing to serve: the Tier-3 worker offer is not confined")]
    Unconfined,
    /// The stream failed while a response was being written.
    #[error("MCP stream I/O: {0}")]
    Io(#[from] io::Error),
}

/// What the Familiar is offered at `tier`, before its allow-list: exactly the
/// Tier-3 worker's offer ([`worker_offer`]: memory off, no tasks).
pub fn familiar_offer(tier: Tier) -> Offer {
    worker_offer(tier)
}

/// The names of every tool a Familiar can be offered at `tier`. A bind
/// provider fills `BindContext::allowed_tools` from this (or from a subset).
pub fn offered_tool_names(tier: Tier) -> Vec<String> {
    tools::offered(familiar_offer(tier))
        .map(|t| t.name.to_owned())
        .collect()
}

/// The tools a Familiar bound with `allowed_tools` reaches at `tier`: the
/// worker's offer narrowed by the list, in listing order. This is what
/// `tools/list` answers.
pub fn effective_tool_names(tier: Tier, allowed_tools: &[String]) -> Vec<String> {
    offered_tool_names(tier)
        .into_iter()
        .filter(|name| allowed_tools.iter().any(|a| a == name))
        .collect()
}

/// Serves the Familiar's MCP stream to its end (the peer hung up or the mux
/// closed), dispatching to `tools` as a worker at `tier`, narrowed by the
/// bind's `allowed_tools`. `on_call` gets each called tool's name and whether
/// the call failed, as in [`serve_connection`](crate::apprentice::serve_connection).
///
/// Fails closed before reading a byte when `mcp` is not the MCP stream, when
/// `tools` is not a worker's facade, or when the worker offer is not confined.
/// A hang-up while a call is held tells the facade at once
/// ([`ApprenticeTools::client_gone`]). Dropping the future stops the service.
pub async fn serve_mcp<T, F>(
    tools: &T,
    tier: Tier,
    allowed_tools: &[String],
    mut mcp: StreamEndpoint,
    on_call: F,
) -> Result<(), McpServeError>
where
    T: ApprenticeTools,
    F: FnMut(&str, bool),
{
    if mcp.tag() != tag::MCP {
        return Err(McpServeError::WrongStream(mcp.tag()));
    }
    let role = tools.role();
    if role != FAMILIAR_ROLE {
        return Err(McpServeError::NotWorker(role.label()));
    }
    if !tools::tier3_roles_are_confined() {
        return Err(McpServeError::Unconfined);
    }
    let allow = ToolAllow::only(allowed_tools.iter().cloned());
    let sender = mcp.sender();
    let (mut to_server, from_peer) = tokio::io::duplex(PIPE);
    let (to_peer, mut from_server) = tokio::io::duplex(PIPE);

    // Frames in: payloads joined into the byte stream the line reader reads.
    // When the stream ends, `to_server` drops and the server sees EOF.
    let inbound = async move {
        while let Some(payload) = mcp.recv().await {
            if to_server.write_all(&payload).await.is_err() {
                break;
            }
        }
    };
    let serving = async move {
        let serve = serve_connection_allowing(
            tools,
            tier,
            &allow,
            BufReader::new(from_peer),
            to_peer,
            on_call,
        );
        tokio::pin!(serve);
        tokio::pin!(inbound);
        tokio::select! {
            served = &mut serve => served,
            // The peer is gone: the server still answers what it has read.
            () = &mut inbound => serve.await,
        }
        // `serve` and its writer drop here, which ends `outbound`.
    };
    let outbound = pump_out(&mut from_server, &sender);
    let (served, ()) = tokio::join!(serving, outbound);
    Ok(served?)
}

/// Frames out: whole response lines, one frame per write where they fit.
async fn pump_out(from_server: &mut DuplexStream, sender: &StreamSender) {
    let mut pending: Vec<u8> = Vec::new();
    let mut chunk = vec![0u8; PIPE];
    loop {
        let n = match from_server.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        pending.extend_from_slice(chunk.get(..n).unwrap_or_default());
        // Send up to the last complete line; a line longer than a frame
        // (responses are bounded digests, so this is not expected) is sent in
        // frame-sized pieces instead of growing without bound.
        let cut = match memchr::memrchr(b'\n', &pending) {
            Some(pos) => pos + 1,
            None if pending.len() >= MAX_FRAME => pending.len(),
            None => continue,
        };
        let rest = pending.split_off(cut);
        let ready = std::mem::replace(&mut pending, rest);
        if !send_all(sender, ready).await {
            return;
        }
    }
    if !pending.is_empty() {
        send_all(sender, pending).await;
    }
}

/// Queues `bytes` in frames of at most [`MAX_FRAME`]; `false` once the channel
/// is closed.
async fn send_all(sender: &StreamSender, bytes: Vec<u8>) -> bool {
    if bytes.len() <= MAX_FRAME {
        return sender.send(bytes).await.is_ok();
    }
    for part in bytes.chunks(MAX_FRAME) {
        if sender.send(part.to_vec()).await.is_err() {
            return false;
        }
    }
    true
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::apprentice::test_support::MockTools;
    use crate::familiar::transport::{Channel, MUX_TAGS};

    #[test]
    fn the_familiar_offer_is_the_tier3_workers() {
        for tier in [Tier::ReadOnly, Tier::Send] {
            let offer = familiar_offer(tier);
            assert_eq!(offer.role, FAMILIAR_ROLE);
            assert_eq!(offer.role, Role::Worker);
            assert_eq!(offer.tier, tier);
            assert!(!offer.memory.enabled() && !offer.tasks);
        }
    }

    #[test]
    fn a_read_only_familiar_is_offered_no_target_touching_tool() {
        for name in offered_tool_names(Tier::ReadOnly) {
            let def = tools::tool(&name).unwrap();
            assert!(!def.touches_target, "{name} touches the target at Tier 1");
            assert!(!tools::FORBIDDEN_TOOL_NAMES.contains(&name.as_str()));
        }
        let send = offered_tool_names(Tier::Send);
        for name in ["send_request", "run_check", "run_tool"] {
            assert!(send.iter().any(|n| n == name), "{name} at the send tier");
        }
    }

    #[test]
    fn the_allow_list_only_narrows() {
        let offered = offered_tool_names(Tier::Send);
        // Everything HEXE has, plus names it does not have.
        let mut wide: Vec<String> = [
            "add_note",
            "cook_recipe",
            "memory_write",
            "task_start",
            "set_goals",
            "record_intent",
            "run_nmap",
            "",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        wide.extend(offered.iter().cloned());
        assert_eq!(effective_tool_names(Tier::Send, &wide), offered);
        // A read-only tier is not widened by naming a send tool.
        let at_read = effective_tool_names(Tier::ReadOnly, &wide);
        assert_eq!(at_read, offered_tool_names(Tier::ReadOnly));
        assert!(!at_read.iter().any(|n| n == "send_request"));
        // A subset narrows; nothing permits nothing.
        assert_eq!(
            effective_tool_names(Tier::Send, &["query_history".to_owned()]),
            ["query_history"]
        );
        assert!(effective_tool_names(Tier::Send, &[]).is_empty());
    }

    #[tokio::test]
    async fn a_facade_that_is_not_a_workers_is_refused() {
        // `MockTools` is an MCP client's facade.
        let (ours, _theirs) = tokio::io::duplex(1024);
        let (r, w) = tokio::io::split(ours);
        let (_ch, mut eps) = Channel::start(r, w, &MUX_TAGS);
        let mcp = eps.remove(&tag::MCP).unwrap();
        let err = serve_mcp(&MockTools::default(), Tier::Send, &[], mcp, |_, _| {})
            .await
            .unwrap_err();
        assert!(matches!(err, McpServeError::NotWorker("an MCP client")));
    }

    #[tokio::test]
    async fn another_stream_is_refused() {
        let (ours, _theirs) = tokio::io::duplex(1024);
        let (r, w) = tokio::io::split(ours);
        let (_ch, mut eps) = Channel::start(r, w, &MUX_TAGS);
        let api = eps.remove(&tag::API).unwrap();
        let err = serve_mcp(&MockTools::default(), Tier::Send, &[], api, |_, _| {})
            .await
            .unwrap_err();
        assert!(matches!(err, McpServeError::WrongStream(t) if t == tag::API));
    }
}
