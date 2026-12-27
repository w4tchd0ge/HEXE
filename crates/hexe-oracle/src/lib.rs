//! `hexe-oracle`: a self-hosted out-of-band interaction server for hexe's
//! Oracle tool (checklist K3).
//!
//! It is the authoritative name server for a delegated domain and records
//! every DNS lookup, HTTP(S) request and SMTP(S) session addressed to a
//! hexe payload label under it. Clients authenticate polls with their
//! secret key; the server derives the same correlation id the client
//! stamps into every payload (`hexe-oast-correlation-v1`), so payloads need
//! no registration of their own. See `docs/ORACLE.md` for the threat model
//! and the deployment guide.
//!
//! Layout: [`dns`] / [`http`] / [`smtp`] are the hand-rolled, bounded
//! protocol pieces; [`api`] the polling API; [`store`] the registrations
//! and interactions; [`responses`] what a client's links answer;
//! [`ratelimit`] per-address limits; [`server`] the listeners.

pub mod api;
pub mod config;
pub mod correlate;
pub mod dns;
pub mod http;
pub mod ratelimit;
pub mod responses;
pub mod server;
pub mod smtp;
pub mod store;
pub mod tls;

pub use config::{Config, ConfigError, ConfigFile};
pub use server::{start, start_with_tls, Bound, Running, StartError};
