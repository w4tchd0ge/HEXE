//! Replay-as (BK 1.1): one request sent once per identity, to see who gets
//! what (`docs/ux/replay-as.md`).
//!
//! - [`Identity`] ([`identity`]): a name, the origins it was made for, and
//!   the headers and cookies it sets or removes. [`IdentityFile`] is the
//!   project's `identities.toml`; [`Identity::logged_out`] is built in.
//!   No export reads that file, and it is never part of a Coven sync (CO3,
//!   CO5): it holds live sessions in plain text.
//! - [`apply()`]: the byte-level edit that turns a request into the same
//!   request sent as an identity, with the list of what changed.
//! - [`Replayer`] ([`engine`]): builds a [`ReplayPlan`] (the exact bytes, so
//!   the user confirms what is sent), then sends it one request at a time,
//!   scope-checked on the bytes and paced, and compares every answer with
//!   the original ([`Compared`]).
//!
//! **Credentials stay on their origin.** An identity is refused for a
//! target outside its origins, and for a request that names another `Host`
//! or TLS name than it was made with, when the plan is made and again right before
//! each send, and a redirect is an answer here: it is never followed.
//!
//! Nothing in this module says whether an answer is a problem. It reports
//! that an answer is the same as the original or differs.

pub mod apply;
pub mod compare;
pub mod engine;
mod fields;
mod head;
pub mod identity;

pub use apply::{
    apply, masked, masked_answer, parts_of, Applied, Change, ChangeKind, Item, Part, Place,
};
pub use compare::{compare, mentions, Compared, Difference};
pub use engine::{
    can_change_data, PlannedRow, ReplayError, ReplayPlan, ReplayRow, Replayer, RowError,
};
pub use identity::{
    cookie_path, other_hosts, Identity, IdentityError, IdentityFile, SharedIdentities, LOGGED_OUT,
    MAX_FILE, MAX_IDENTITIES,
};

#[cfg(test)]
mod tests;
