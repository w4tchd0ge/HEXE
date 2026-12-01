//! The graph overlay (EG3, design `docs/arch/entity-graph-ecs.md` §9): the
//! only part of the entity-graph world that is saved with the project.
//!
//! The world is derived from the stores and rebuilt on open. What the stores
//! cannot hold is saved here, **one row per value**:
//!
//! - components that declared themselves persistent
//!   ([`Persistent`](super::world::Persistent): `tags`, `note`);
//! - every dynamic (`plugin.*`) component;
//! - plugin relations ([`RelKind::Plugin`](super::world::RelKind)).
//!
//! Two halves:
//!
//! - [`GraphOverlayStore`] ([`store`]): its own connection on the one
//!   engagement database (decision F5), two tables versioned by a
//!   `subsystem_schema('graph', 1)` row. It reads everything within caps and
//!   writes row by row; **there is no "rewrite the overlay" call**.
//! - [`Tracker`] ([`track`]): pure bookkeeping, no I/O. It knows which stored
//!   row feeds which entity, keeps rows whose entity does not exist yet
//!   (pending), and turns a [`ChangeLog`](super::world::ChangeLog) into the
//!   [`WriteOp`]s that keep the file current.
//!
//! # Rules
//!
//! **Unknown rows survive.** A row whose component name no registered type
//! claims and that is not a `plugin.` name is never read into the world,
//! never rewritten and never deleted. A row of a known type whose `version`
//! is newer than this build's, whose JSON does not deserialise, or whose
//! value is too large to read ([`Limits::value_bytes`]) is *frozen*: kept
//! exactly as it is, reported once in the log, and a write that would land
//! on the same row is skipped. The frozen rows of the built-in typed
//! components are listed with why ([`Tracker::kept`], published in the
//! coverage as `OverlayLoad::kept_rows`), so an edit that would land on one
//! is refused up front with the reason (EG5b, QA-EG5b-1): the world never
//! holds a user's edit that is not saved. A valid value of the current
//! version that is only over a component's caps (more than 256 tags, a note
//! over 16 KiB) is **not** frozen: it is cut when loaded, exactly as
//! `Persistent::normalise` cuts it on save, and the next write saves the
//! cut value (QA-EG5b-2).
//!
//! **The key is the durable key text** ([`DurableKey`](super::world::DurableKey)).
//! A row is written under its entity's primary key. A row found under
//! another key of the same entity (an alias, or the key of an entity that
//! was merged away) keeps working and is moved to the primary key, in one
//! transaction, the next time that component is written.
//!
//! **A removed entity is not a removed value.** Entities come and go with
//! the stores (a sync, a rebuild). When one goes its rows go back to
//! *pending* in memory and stay on disk; they attach again when an entity
//! with that key appears. Only an explicit `remove` of the component (or
//! `unrelate` of the relation) deletes a row.
//!
//! **Merge.** When entity `a` is merged into `b`: a typed component both
//! had is combined by [`Component::merge`](super::world::Component::merge)
//! and written under `b`'s primary key while `a`'s row is deleted, in one
//! transaction. A dynamic value has no merge rule: **`b`'s value wins and is
//! (re)written under `b`'s primary key; `a`'s row, when its value differs,
//! is kept on disk untouched as a shadow** (it sits under what is now an
//! alias key of `b`). On a later load the row under the primary key wins
//! (else the smallest key text) and the others are shadows again. Shadows
//! are deleted only by an explicit `remove` of that component on the
//! entity. Two stored rows that resolve to one entity at load are combined
//! by the same rules.
//!
//! **Loading never writes.** Attaching a stored row to its entity is not a
//! change of the saved value. The one exception is a typed row that attaches
//! to an entity which already carries a different value of that component:
//! the combined value is new, so it is written (and the extra row removed).
//!
//! **Bounds.** A load reads at most [`Limits::rows`] component rows and
//! [`Limits::relations`] relation rows, values up to [`Limits::value_bytes`]
//! and [`Limits::total_bytes`] in all; a file with more is loaded in part and
//! [`Loaded::truncated`] says so. The pending set holds at most
//! [`PENDING_MAX`] rows; past it a row is dropped **from memory only** (it
//! stays on disk and is read again on the next open), which is counted in
//! [`TrackerStats::pending_dropped`].
//!
//! **A row is read before it is written.** After a load that a cap cut
//! short, and once a waiting row was dropped from memory, the tracker no
//! longer knows every stored row: it is in *partial knowledge*
//! ([`Tracker::partial`]) for the rest of the session. From then on every
//! component write is a [`WriteOp::ReadFirst`] carrying the row the tracker
//! [`Held`] under that key (or none); so is, after a load that left rows
//! out for an over-long key ([`Loaded::longer_than`]), a write under a key
//! that long. The store reads that one row
//! **inside the write's own transaction**: no row, or exactly the held one,
//! and the write runs. Any other row is one this session never read: the
//! whole batch is rolled back and the row goes to [`Tracker::read_late`],
//! which treats it exactly as a loaded row (a typed value is combined with
//! the entity's, a dynamic one loses to a value set this session, an
//! unreadable or newer one is frozen and the write dropped); the write is
//! then made again from what the world holds. A component `remove` that
//! finds such a row does not delete it: the row is read and its value shows
//! on the entity again. So an unread row, valid or not, is never written
//! over or deleted. A fully loaded overlay (the common case) emits plain
//! ops and reads nothing. Relation rows have no value (the row is its key),
//! so reading one first could tell nothing the write does not already say:
//! they stay plain.

mod store;
mod track;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod props;

pub use store::{
    Applied, GraphOverlayStore, Held, Limits, Loaded, OverlayError, OverlayResult, StoredComponent,
    StoredRelation, WriteOp, SCHEMA_VERSION, SUBSYSTEM,
};
pub use track::{Tracker, TrackerStats, PENDING_MAX};
