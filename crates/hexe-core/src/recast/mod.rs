//! Recast engine: tabs of editable requests, per-tab send history, and
//! sending through the shared [`Client`](crate::net::Client).
//!
//! - [`RecastTab`] holds one request (the *draft*), its [`Target`] (edited
//!   separately from the request), per-tab [`TabOptions`] and the
//!   tab's send history ([`HistoryItem`]s) with a cursor ([`HistoryView`]).
//!   Navigating history shows an older request/response pair; editing while
//!   an older entry is shown forks a new draft from it.
//! - [`RecastSet`] is the ordered list of tabs (new, close, rename, move,
//!   duplicate, `next_tab`/`prev_tab`). Stepping past either end is *reported*
//!   ([`TabNav::PastEnd`]/[`TabNav::PastStart`]) rather than wrapped, so the
//!   UI can fall through to the neighbouring tool or wrap as it prefers.
//! - [`RecastEngine::send`] snapshots a tab, marks it in flight and runs the
//!   exchange on tokio. Progress is reported as [`RecastEvent`]s; the UI
//!   applies `Completed`/`Failed`/`Cancelled` back to its set with
//!   [`RecastSet::apply`], so the set stays plain UI-owned state with no
//!   locks. Every hop is also recorded in the
//!   [`HistoryStore`](crate::history::HistoryStore) as
//!   [`ToolSource::Recast`](crate::history::ToolSource::Recast).
//!
//! Sending is never implicit (rule 9): [`RecastTab::from_message`] only
//! builds a tab. Bytes go on the wire exactly as stored, except that
//! `Content-Length` is rewritten to the body length while
//! [`TabOptions::update_content_length`] is on (C5; the default, switched off
//! per tab), and the bytes actually sent are what the history records.
//!
//! The whole set is serde-serialisable for project files; message bytes are
//! stored as base64 strings.
//!
//! Smart paste ([`parse_pasted`]) turns a pasted raw request or curl command
//! (bash, `$'…'`, Windows `^`; Chrome/Firefox "Copy as cURL") into a
//! request and target; [`to_curl`] goes the other way (E2 "Copy as curl").
//!
//! [`template`] (L7) builds the request a discovered URL opens with: a
//! same-origin history request's session headers, the ffuf run's own
//! request, or a bare `GET`, pinned to the scanned address.
//!
//! [`Target`]: crate::net::Target

pub mod compact;
pub mod convert;
mod curl;
mod engine;
pub mod group;
mod group_cast;
pub mod marks;
pub mod method;
mod paste;
mod persist;
pub(crate) use persist::bounded::with_entry_budget;
pub(crate) mod redirect;
pub mod search;
mod set;
mod shell;
mod tab;
pub mod template;

pub use curl::to_curl;

pub(crate) use engine::check_cast_scope;
pub use engine::{
    with_length_fix, CastGate, RecastEngine, RecastEvent, SendError, SendHandle, SendOutcome,
    SendSummary, HELD_EXCLUDED,
};
pub use group::{
    CaptureDef, CaptureError, CaptureWhere, GroupError, GroupId, GroupMember, GroupMode,
    RecastGroup,
};
pub use group_cast::{
    capture_problem, uses_var, var_state, CaptureProblem, GroupCastError, GroupCastHandle, VarState,
};
pub use paste::{parse_pasted, tls_like_port, PasteError, PasteFormat, PasteHints, Pasted};
pub use redirect::{hop_risk, same_host, HopConsent, HopRisk};
pub use set::{RecastSet, TabNav};
pub use shell::ShellError;
pub use tab::{
    EditOutcome, HistoryItem, HistoryNav, HistoryView, Hop, NameRefused, NotKept,
    ProtocolPreference, RecastTab, RedirectHop, RedirectPolicy, SendId, SendTimings, TabId,
    TabOptions, TitleBy,
};

use crate::http::HttpError;

/// Errors from Recast operations (not from the network; see [`SendError`]).
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RecastError {
    /// No tab has this id.
    #[error("no Recast tab {0}")]
    NoSuchTab(TabId),
    /// The tab already has a send in flight.
    #[error("Recast tab {0} is already sending")]
    AlreadySending(TabId),
    /// The tab has no target service set.
    #[error("Recast tab {0} has no target")]
    NoTarget(TabId),
    /// The tab's request is empty.
    #[error("Recast tab {0} has an empty request")]
    EmptyRequest(TabId),
    /// `send` was called outside a tokio runtime.
    #[error("no tokio runtime to run the send on")]
    NoRuntime,
    /// The shown attempt is not a redirect that can be followed.
    #[error("Recast tab {0} shows no redirect to follow")]
    NoRedirect(TabId),
    /// The redirect hop's target is out of scope; nothing was sent.
    #[error("redirect to {0} is out of scope")]
    OutOfScope(String),
    /// SCOPE-MAN: a single cast whose target (as rendered) is out of the
    /// engine's scope, sent without the operator's acceptance of that
    /// target. Nothing was sent. Carries the target's host.
    #[error("{0} is out of scope · nothing was sent")]
    CastOutOfScope(String),
    /// A single cast while manual scope enforcement is on, to a request an
    /// exclude rule matches: refused whatever the operator accepted
    /// (SCOPE-MAN, orchestrator decision 2026-12-07). Carries the host.
    #[error("{0} is excluded from the scope · nothing was sent")]
    CastExcluded(String),
    /// The redirect hop needs a yes first (QA-1849): another host, or an
    /// internal address. Nothing was sent.
    #[error("not followed without a confirm · {0}")]
    RedirectNeedsConfirm(HopRisk),
    /// A variable could not be substituted (P0.2: its value has a line
    /// break and its placeholder sits in the request head). Nothing was sent.
    #[error("{0}")]
    Variable(String),
    /// Preparing the request (protocol or `Content-Length` rewrite) failed.
    #[error(transparent)]
    Http(#[from] HttpError),
}

#[cfg(test)]
mod group_tests;
#[cfg(test)]
mod paste_tests;
#[cfg(test)]
mod qa_tests;
#[cfg(test)]
mod tests;
