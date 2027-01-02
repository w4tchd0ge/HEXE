//! Engine core for hexe.
//!
//! Everything that is not the terminal UI lives here: the HTTP message model,
//! the intercepting proxy, the request engine, tool adapters and persistence.
//! This crate must never depend on `ratatui` or `crossterm`; the TUI talks to
//! it only through typed commands and events.
//!
//! Diagnostics go through the `tracing` facade only; the binary decides where
//! they end up (a log file, never the terminal).

pub mod actions;
pub mod apispec;
pub mod apprentice;
pub mod assets;
pub mod bridge;
pub mod browser;
pub mod canary;
pub mod cast;
pub mod cert;
pub mod childenv;
pub mod compare;
pub mod contain;
pub mod creds;
pub mod demo;
pub mod event;
pub mod familiar;
pub mod field;
pub mod find;
pub mod findings;
pub mod fuzzy;
pub mod generation;
pub mod graph;
pub mod history;
pub mod hooks;
pub mod http;
pub mod insertion;
pub mod intercept;
pub mod jobs;
pub mod matcher;
pub mod net;
pub mod oast;
pub mod ops;
pub mod page;
pub mod pieces;
pub mod pipe;
pub mod plugin;
pub mod process_host;
pub mod project;
pub mod proxy;
pub mod recast;
pub mod recipe;
pub mod recorder;
pub mod redact;
pub mod render;
pub mod replay;
pub mod ritual;
pub mod rtree;
pub mod scanner;
pub mod scope;
pub mod send;
pub mod signals;
pub mod sitemap;
pub mod surface;
pub mod sys;
pub mod tag;
pub mod tools;
pub mod transmuter;
pub mod tree;
pub mod vars;
pub mod waiting;
pub mod websocket;

pub use event::EngineEvent;

/// Crate version, surfaced in the UI and crash reports.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod test_clock;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_set() {
        assert!(!VERSION.is_empty());
    }
}
