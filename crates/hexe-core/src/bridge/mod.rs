//! The bridge: HEXE's control channel to Hexglass, the extension in HEXE's own
//! browser (`docs/design/hexglass.md`, phase BX).
//!
//! This module is the transport-free core: the wire codec ([`protocol`]) and
//! the mutual handshake ([`auth`]). The listener lives in the engine
//! (`hexe-tui/src/engine/bridge.rs`) and is bound only while HEXE's browser
//! runs, on loopback, behind a Host and Origin check.
//!
//! **Invariant:** no message makes HEXE send a request to a target
//! ([`protocol::RequestType::sends_to_target`]).

pub mod auth;
pub mod capture;
pub mod gate;
pub mod login;
pub mod observations;
pub mod protocol;
pub mod server;
pub mod template;
pub mod ws;
