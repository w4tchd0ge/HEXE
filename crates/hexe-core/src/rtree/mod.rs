//! The remote tree (Map sources, `MAP-SRC`): one store for every tree HEXE
//! learns about a host without owning it. Today an SMB share's folders
//! (`nxc smb --dir`); the same model takes links found in bodies already
//! seen, ffuf hits, FTP and NFS listings later (`docs/arch/remote-tree.md`).
//!
//! - A **root** ([`Root`]) is one browsable tree on a service: an SMB
//!   share, later an HTTP origin, an FTP root, an NFS export.
//! - A **node** ([`Node`]) is a directory or file under a root: name,
//!   kind, size, modification time, and which listing first and last
//!   reported it (tool, account, when).
//! - A **listing** ([`Listing`]) is what one tool run said about the
//!   immediate children of one directory. It is the only way the tree
//!   changes ([`store::apply`], rules in [`merge`]).
//!
//! The tables live in the engagement DB with the assets
//! ([`crate::assets::AssetStore`], methods `rtree_*`); the Map draws from
//! them and never asks the host. Metadata only: a file's contents come
//! through an explicit per-file download ([`evidence`]), never through a
//! listing.
//!
//! # Trust
//!
//! Every name here came from the remote host: untrusted. [`valid_segment`]
//! is the one rule for a name (one path segment, no separator, no control
//! character, capped); producers refuse anything else and count it, which
//! makes their listing [`Outcome::Partial`], and a partial or failed
//! listing never marks a node gone. A name is never used as a local path:
//! [`evidence::evidence_rel`] builds the evidence path from sanitised
//! components. The UI renders names escaped and marks them untrusted.
//!
//! # Sending traffic
//!
//! Reading the store costs no request. Listing a folder and downloading a
//! file are jobs built by [`browse`], which checks scope and the session's
//! browse grant first; nothing in this module spawns a process.

pub mod browse;
pub mod evidence;
pub mod interest;
pub mod merge;
mod model;
pub mod source;
pub mod source_ftp;
pub mod source_nfs;
pub mod store;

pub use model::{
    valid_root, valid_segment, Access, Change, Diff, Download, Downloaded, Entry, EntryKind, Filed,
    FiledRoots, Hit, Listing, ListingInfo, Node, NodeId, Outcome, Root, RootId, RootInfo, RootKind,
    MAX_DEPTH, MAX_NAME,
};

#[cfg(test)]
mod tests;
