//! The semantic tree (`docs/arch/semantic-tree.md`, decision D13, WP-T1):
//! the [`Tree`] built each frame from `NodeSpec`s, its [`diff`] between
//! two frames, and the text [`snapshot`] format tree tests pin.
//!
//! The vocabulary (keys, ids, roles, state, actions, origins) is
//! `hexe_core::tree`. The Recast pilot (ST2, `tools/recast/tree.rs`) is
//! the first builder; its role renderers live in `ui/roles/`.
//!
//! Self-contained on purpose (only `std` and `hexe_core`): the build/diff
//! bench (`benches/tree.rs`) includes this module by path, as the binary
//! crate has no library target.

// Recast draws from the tree (ST2); the diff, the snapshot text and most
// of `Tree`'s accessors have their binary callers in ST3 (dispatcher) and
// ST4 (export) and are used by tests, captures and the bench until then.
#![allow(dead_code, unused_imports)]

pub mod build;
pub mod diff;
pub mod snapshot;

pub use build::{BuildProblem, Node, Tree, TreeBuilder};
pub use diff::diff;
pub use snapshot::{capture_file_name, escape_untrusted, snapshot};

#[cfg(test)]
mod tests;
