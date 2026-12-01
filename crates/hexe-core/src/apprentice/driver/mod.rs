//! The built-in Apprentice model driver (AP6, `docs/design/apprentice-driver.md`).
//!
//! A second client of the [`ApprenticeTools`](super::ApprenticeTools) facade,
//! next to the MCP server: it talks to one OpenAI-compatible
//! `chat/completions` endpoint and can do exactly what an MCP client can do,
//! call the tools of the tier it is given through
//! [`tools::call_tool`](super::tools::call_tool).
//!
//! - [`endpoint`]: parse `[apprentice] endpoint`, classify loopback vs remote
//!   from the literal host, resolve-and-check `localhost`, refuse HEXE's own
//!   listeners.
//! - [`sse`]: the server-sent-events subset of a streamed reply.
//! - [`wire`]: the request builder, the delta structs and the tool-call
//!   assembler.
//! - [`prompt`], [`convo`]: the fixed system prompt and the bounded context.
//! - [`run`]: the loop, generic over the facade, a [`run::ModelTransport`],
//!   the shared model slot ([`run::ModelGate`]) and the tier it is given.
//! - [`thread`]: the main and task thread files (§16.5): records, JSONL
//!   encode, hostile-safe decode, bounded appends and compaction.
//!
//! Pure engine code: no terminal, no config loading, no engine glue.

pub mod convo;
pub mod endpoint;
pub mod http;
pub mod prompt;
pub mod run;
pub mod sse;
pub mod thread;
pub mod wire;

pub use convo::{Ask, Earlier, EarlierCall, MemoryBlock};
pub use run::{
    run, run_gated, DriverEvent, Ending, ModelBody, ModelGate, ModelReply, ModelTransport, NoGate,
    Outcome, RunConfig, Stop, ToolLine, TransportError,
};
