//! The remote tree's types: what a producer hands in ([`Listing`]) and
//! what the store hands out ([`Root`], [`Node`]).

use serde::{Deserialize, Serialize};

use crate::assets::ServiceId;

/// Longest name of one entry, in bytes (SMB's own limit is 255 UTF-16
/// units; an http segment may be longer).
pub const MAX_NAME: usize = 1024;
/// Deepest directory a listing may name, in segments.
pub const MAX_DEPTH: usize = 64;

/// Whether `name` may be a node's name: one non-empty path segment of at
/// most `max` bytes, not `.` or `..`, with no `/`, no `\` and no control
/// character. Producers refuse anything else.
pub fn valid_segment(name: &str, max: usize) -> bool {
    !name.is_empty()
        && name.len() <= max
        && name != "."
        && name != ".."
        && !name.contains(['\\', '/'])
        && !name.chars().any(char::is_control)
}

/// Whether `name` may be a [`Root`]'s name for `kind`: an SMB share is
/// one [`valid_segment`]; an HTTP origin is the empty name; an NFS export
/// or an FTP subtree is a server path (slashes allowed, each component
/// non-empty and not `.`/`..`, no control character, capped); the one FTP
/// root is `/`. Producers refuse anything else.
pub fn valid_root(kind: RootKind, name: &str) -> bool {
    match kind {
        RootKind::HttpOrigin => name.is_empty(),
        RootKind::SmbShare => valid_segment(name, 255),
        RootKind::Ftp if name == "/" => true,
        // An export is an absolute server path (and so never reads as an
        // option on nxc's command line).
        RootKind::NfsExport => name.starts_with('/') && valid_export(name),
        RootKind::Ftp => false,
    }
}

/// A server path used as a root name (NFS export, FTP subtree): non-empty,
/// capped, no control character, and every `/`-separated component is
/// non-empty and not `.` or `..`.
fn valid_export(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME
        && !name.chars().any(char::is_control)
        && name
            .split('/')
            .all(|c| c.is_empty() || (c != "." && c != ".."))
}

/// A root's id in the store.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct RootId(pub i64);

/// A node's id in the store.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct NodeId(pub i64);

/// What kind of tree a root is. It decides how names compare.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RootKind {
    /// An SMB share (names compare case-folded, as Windows does).
    SmbShare,
    /// An HTTP origin (names compare exactly).
    HttpOrigin,
    /// An FTP root (exact).
    Ftp,
    /// An NFS export (exact).
    NfsExport,
}

impl RootKind {
    /// The stored word.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SmbShare => "smb_share",
            Self::HttpOrigin => "http_origin",
            Self::Ftp => "ftp",
            Self::NfsExport => "nfs_export",
        }
    }

    /// The kind stored as `s`.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "smb_share" => Self::SmbShare,
            "http_origin" => Self::HttpOrigin,
            "ftp" => Self::Ftp,
            "nfs_export" => Self::NfsExport,
            _ => return None,
        })
    }

    /// The word for one root of this kind in the UI.
    pub fn noun(self) -> &'static str {
        match self {
            Self::SmbShare => "share",
            Self::HttpOrigin => "origin",
            Self::Ftp => "FTP root",
            Self::NfsExport => "export",
        }
    }

    /// What separates the folders of a path as the user reads it: `\\`
    /// on a share, `/` everywhere else.
    pub fn separator(self) -> char {
        match self {
            Self::SmbShare => '\\',
            Self::HttpOrigin | Self::Ftp | Self::NfsExport => '/',
        }
    }

    /// Whether a listing of this kind prints a file's exact size (nxc
    /// rounds an export's: `1.5KB`).
    pub fn exact_sizes(self) -> bool {
        matches!(self, Self::SmbShare | Self::Ftp)
    }

    /// [`Self::noun`] for several.
    pub fn nouns(self) -> &'static str {
        match self {
            Self::SmbShare => "shares",
            Self::HttpOrigin => "origins",
            Self::Ftp => "FTP roots",
            Self::NfsExport => "exports",
        }
    }

    /// The key two names of this kind of tree are compared by.
    pub fn fold(self, name: &str) -> String {
        match self {
            Self::SmbShare => name.to_lowercase(),
            Self::HttpOrigin | Self::Ftp | Self::NfsExport => name.to_owned(),
        }
    }
}

/// What an entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    /// A directory: it can be listed.
    Dir,
    /// A file.
    File,
    /// Not known (an http path).
    Unknown,
}

impl EntryKind {
    pub(crate) fn code(self) -> i64 {
        match self {
            Self::Dir => 0,
            Self::File => 1,
            Self::Unknown => 2,
        }
    }

    pub(crate) fn from_code(c: i64) -> Self {
        match c {
            0 => Self::Dir,
            1 => Self::File,
            _ => Self::Unknown,
        }
    }
}

/// One child of a listed directory, as the tool reported it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Entry {
    /// The name: one segment ([`valid_segment`]).
    pub name: String,
    /// Directory or file.
    pub kind: EntryKind,
    /// Size in bytes, if reported.
    pub size: Option<u64>,
    /// Modification time (Unix seconds, UTC, the server's clock), if read.
    pub mtime: Option<i64>,
}

/// How much a listing may be believed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// The whole directory: only this may mark an entry gone.
    #[default]
    Complete,
    /// Not the whole directory (a cap cut it, a row was refused, or the
    /// producer only proves presence, as links and ffuf do).
    Partial,
    /// The server refused it.
    Denied,
    /// It failed otherwise (no output, an error line).
    Error,
}

impl Outcome {
    /// The stored word.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Partial => "partial",
            Self::Denied => "denied",
            Self::Error => "error",
        }
    }

    /// The outcome stored as `s` (unknown words read as an error).
    pub fn parse(s: &str) -> Self {
        match s {
            "complete" => Self::Complete,
            "partial" => Self::Partial,
            "denied" => Self::Denied,
            _ => Self::Error,
        }
    }

    /// The listing carries entries (complete or partial).
    pub fn listed(self) -> bool {
        matches!(self, Self::Complete | Self::Partial)
    }
}

/// One directory's immediate children from one tool run.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Listing {
    /// The listed directory, as segments from the root (empty: the root).
    pub dir: Vec<String>,
    /// The tool (`nxc --dir`, later `links`, `ffuf`, `ftp LIST`).
    pub tool: String,
    /// Who listed it (`null`, `guest`, `domain\user`), if it matters.
    pub identity: Option<String>,
    /// How much it may be believed.
    pub outcome: Outcome,
    /// The tool's error for a denied or failed listing
    /// (`STATUS_ACCESS_DENIED`).
    pub error: Option<String>,
    /// The children.
    pub entries: Vec<Entry>,
    /// Rows the producer refused (hostile or unreadable names, cut rows).
    pub refused: u32,
}

/// A listing with where it belongs: what a tool adapter reports
/// ([`crate::tools::Discovery::RemoteListing`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Filed {
    /// The host the tool was pointed at (its address as given).
    pub host: String,
    /// The port.
    pub port: u16,
    /// The kind of root (not `kind`: that is the tag of a
    /// [`Discovery`](crate::tools::Discovery) in its stored JSON).
    pub tree: RootKind,
    /// The root's name (the share).
    pub root: String,
    /// The listing.
    pub listing: Listing,
}

/// One root a tool found, with what the account it looked as may do.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RootInfo {
    /// The root's name (share, export path, `/`; untrusted).
    pub name: String,
    /// The account may read it.
    pub read: bool,
    /// The account may write it.
    pub write: bool,
    /// A remark the tool printed (NFS: the export's access list; untrusted).
    pub remark: Option<String>,
}

/// The roots a tool listed on one service
/// ([`crate::tools::Discovery::RemoteRoots`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FiledRoots {
    /// The host the tool was pointed at (its address as given).
    pub host: String,
    /// The port the tool printed.
    pub port: u16,
    /// The kind of root.
    pub tree: RootKind,
    /// The account the tool looked as, as a key.
    pub identity: String,
    /// The roots.
    pub roots: Vec<RootInfo>,
}

/// One downloaded file, as the job manager reports it
/// ([`crate::tools::Discovery::Download`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Downloaded {
    /// The host the tool was pointed at.
    pub host: String,
    /// The port.
    pub port: u16,
    /// The kind of root (not `kind`: that is the tag of a
    /// [`Discovery`](crate::tools::Discovery) in its stored JSON).
    pub tree: RootKind,
    /// The root's name (the share).
    pub root: String,
    /// The file, as segments from the root.
    pub path: Vec<String>,
    /// Who fetched it.
    pub identity: Option<String>,
    /// SHA-256 of the bytes, lowercase hex.
    pub sha256: String,
    /// Length in bytes.
    pub len: u64,
    /// Where it is, relative to the project's evidence folder.
    pub file: String,
}

/// What the parent's last listing changed about a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Change {
    /// `+`: not there at the listing before.
    New,
    /// `−`: there before, not in the last listing. It stays until the
    /// next re-list of its folder.
    Gone,
    /// `~`: size or time differ ([`Node::was_size`], [`Node::was_mtime`]).
    Changed,
}

impl Change {
    /// The gutter mark.
    pub fn mark(self) -> char {
        match self {
            Self::New => '+',
            Self::Gone => '−',
            Self::Changed => '~',
        }
    }
}

/// What one merged listing changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Diff {
    /// The directory had no complete listing by this identity before:
    /// nothing is marked.
    pub first: bool,
    /// `+`
    pub new: u32,
    /// `−`
    pub gone: u32,
    /// `~`
    pub changed: u32,
    /// Entries the store refused (duplicates, over a cap).
    pub refused: u32,
}

/// What one identity may do on a root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Access {
    /// Who (`null`, `guest`, `domain\user`).
    pub identity: String,
    /// May read.
    pub read: bool,
    /// May write.
    pub write: bool,
    /// When that was seen (Unix microseconds).
    pub at_us: i64,
}

/// One browsable tree on a service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Root {
    /// Its id.
    pub id: RootId,
    /// The service it is on.
    pub service: ServiceId,
    /// Its kind.
    pub kind: RootKind,
    /// Its name (the share; untrusted).
    pub name: String,
    /// The share's type as the tool printed it (`DISK`, `IPC`; untrusted).
    pub share_type: Option<String>,
    /// Its remark (untrusted).
    pub remark: Option<String>,
    /// The node that stands for its top directory.
    pub top: NodeId,
    /// What each identity may do there, newest first.
    pub access: Vec<Access>,
    /// When it was first seen (Unix microseconds).
    pub first_seen_us: i64,
    /// When it was last seen.
    pub last_seen_us: i64,
    /// Nodes under it carrying a change mark.
    pub changed: u64,
    /// Nodes under it with an interesting name.
    pub interesting: u64,
    /// Directories under it nobody has listed.
    pub unopened: u64,
    /// Its top directory has been listed (there is something to browse).
    pub listed: bool,
}

/// One listing as the store remembers it (who, with what, when).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListingInfo {
    /// The tool.
    pub tool: String,
    /// The account.
    pub identity: Option<String>,
    /// When (Unix microseconds, HEXE's clock).
    pub at_us: i64,
    /// How it ended.
    pub outcome: Outcome,
    /// The job that ran it, if one did.
    pub job: Option<crate::jobs::JobId>,
}

/// A directory or file of the local tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    /// Its id.
    pub id: NodeId,
    /// Its root.
    pub root: RootId,
    /// Its parent (`None`: the root's top directory itself).
    pub parent: Option<NodeId>,
    /// The name (untrusted; the top directory's is empty).
    pub name: String,
    /// Directory or file.
    pub kind: EntryKind,
    /// Size in bytes.
    pub size: Option<u64>,
    /// Modification time (Unix seconds, the server's clock).
    pub mtime: Option<i64>,
    /// The listing that first reported it (`None`: a root's top
    /// directory, which no listing reports).
    pub first_seen: Option<ListingInfo>,
    /// The listing that last reported it.
    pub last_seen: Option<ListingInfo>,
    /// A directory: the last listing of its own children (`None`: only
    /// seen in its parent, never opened).
    pub listed: Option<ListingInfo>,
    /// How many children the store holds for it (gone ones included).
    pub children: u64,
    /// The directory's own time when it was listed.
    pub listed_mtime: Option<i64>,
    /// The last listing of it failed with this (untrusted).
    pub denied: Option<String>,
    /// What the parent's last listing changed about it.
    pub change: Option<Change>,
    /// The size before a [`Change::Changed`].
    pub was_size: Option<u64>,
    /// The time before a [`Change::Changed`].
    pub was_mtime: Option<i64>,
    /// Why its name is worth a look.
    pub interest: Option<super::interest::Interest>,
    /// The newest download of it, if any.
    pub download: Option<Download>,
}

impl Node {
    /// A listed directory whose own time moved since it was listed:
    /// something directly under it changed (known from the parent's
    /// listing, without a request). Both times are the server's clock.
    pub fn stale(&self) -> bool {
        self.listed.is_some()
            && matches!((self.listed_mtime, self.mtime), (Some(l), Some(m)) if m > l)
    }

    /// The parent's last listing no longer had it.
    pub fn gone(&self) -> bool {
        self.change == Some(Change::Gone)
    }
}

/// A file downloaded as evidence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Download {
    /// SHA-256, lowercase hex.
    pub sha256: String,
    /// Length in bytes.
    pub len: u64,
    /// Where it is, relative to the project's evidence folder.
    pub file: String,
    /// Who fetched it.
    pub identity: Option<String>,
    /// When (Unix microseconds).
    pub at_us: i64,
}

/// One node of a flat answer (a find, a filter chip) with where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// The node.
    pub node: Node,
    /// The root's name (the share).
    pub root_name: String,
    /// The service the root is on.
    pub service: ServiceId,
    /// Its folder, as segments from the root.
    pub dir: Vec<String>,
}
