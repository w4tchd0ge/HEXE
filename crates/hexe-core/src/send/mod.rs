//! The shared send-plan primitive (spec §6/§8, checklist F2).
//!
//! One send engine for Recast's bound-tab casts and the scanner's sequence
//! checks — "binding, connection strategy and sync implemented once, consumed
//! twice". A scanner sequence is `steps + send plan + payloads + detect`; a
//! Recast bound group is the same thing **minus** payloads and matcher. This
//! module owns everything up to that line.
//!
//! - [`SendPlan`] — the two orthogonal axes: `parallel` + [`Sync`]
//!   (simultaneity: limit-overrun races) and `repeat` + `rate` (volume /
//!   throughput), plus the [`SendMode`].
//! - [`SendMode`] — the four modes over [`net::Client`](crate::net::Client):
//!   [`Single`](SendMode::Single), [`SequenceSharedConn`](SendMode::SequenceSharedConn),
//!   [`SequenceMultiConn`](SendMode::SequenceMultiConn) and
//!   [`ParallelSinglePacket`](SendMode::ParallelSinglePacket) (the single-packet
//!   / last-byte race, synchronised for real via a shared barrier over
//!   [`Connection::prime_race`](crate::net::Connection::prime_race)).
//! - [`Step`] — the shared atom: a request (with `{{var}}` interpolation),
//!   [`Capture`]s (regex / JSON / header → named var), [`Rewrite`]s (a
//!   context-addressed [`PointLabel`] + a `{{var}}` value) and a shared
//!   [`CookieJar`] (opt-out per step).
//! - [`SendEngine`] — runs a plan of steps and reports every [`Exchange`](crate::net::Exchange).
//!
//! **A target per step (Q3).** A [`Step`] may name its own target, timeout
//! and a post-render `Content-Length` fix; every field defaults to the
//! plan's behaviour, so single-target callers (the scanner, Ritual, Recast's
//! single cast, the Apprentice send) are unchanged. A Recast group mixes
//! targets: `sequence.shared_conn` keeps one connection per run of
//! consecutive same-target steps, and the race fires either N copies of one
//! step or N different steps once each, one HTTP/1.1 connection each
//! (last-byte sync; nothing is coalesced into one TCP packet).
//!
//! Scope is enforced by callers before a plan runs (Recast pins and
//! scope-checks its target; the scanner will too); the engine itself only
//! sends what it is handed. Nothing blocks the UI thread — every run is async.
//!
//! The F3 hierarchical context taxonomy does not exist on `main` yet, so
//! [`Rewrite`] addresses points by a [`PointLabel`] newtype over the dotted
//! string label, swappable for the real taxonomy once F3 lands (today only
//! header-value labels resolve; see [`step`]). Ritual keeps its own runner for
//! now; it would later migrate onto this primitive (its `concurrency`/
//! `reuse_connections` map onto `parallel`+`sync` and `repeat`+`rate`). Send
//! pacing is already shared: both Ritual and the scanner space requests through
//! one [`Throttle`]/[`Pace`] (RT1), the scanner's gate riding this engine (see
//! [`SendEngine::with_throttle`]).

mod cookies;
mod engine;
mod plan;
mod race;
mod step;
mod throttle;
mod vars;

pub use cookies::CookieJar;
pub use engine::{Iteration, SendEngine, SendError, SendGate, SendParams, SendReport, StepRun};
pub use plan::{PlanError, SendMode, SendPlan, Sync, MAX_PARALLEL, MAX_REPEAT};
pub use step::{
    Capture, CaptureSource, CaptureVia, PointLabel, Rewrite, Step, StepError, StepSource,
    MAX_JSON_CAPTURE_BODY,
};
pub use throttle::{Pace, Throttle, MAX_PACE_MS};
pub(crate) use vars::placeholders_where;
pub use vars::{is_seeded, placeholders, Placeholder, Vars, MAX_PLACEHOLDERS};
