//! The tree watch off Linux: it does not start (the peer check needs
//! `SO_PEERCRED`).

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::Shared;

/// Nothing to remove.
pub fn remove_live_socket() {}

/// No socket directory here.
pub fn default_dir() -> Option<PathBuf> {
    None
}

/// Never built.
#[derive(Debug)]
pub struct Server {
    path: PathBuf,
    shared: Arc<Shared>,
}

impl Server {
    /// Refuses.
    pub fn start(_dir: &Path, _shared: Arc<Shared>) -> io::Result<Self> {
        Err(io::Error::other("the tree watch needs Linux"))
    }

    /// The socket's path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// What the threads read.
    pub fn shared(&self) -> &Shared {
        &self.shared
    }
}
