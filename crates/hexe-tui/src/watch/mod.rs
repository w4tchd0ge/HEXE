//! The live tree watch (`[ui] tree_watch`, `docs/arch/semantic-tree.md`
//! §11 "Local watch"): a read-only Unix socket through which a local
//! session (a Claude session running `hexe ui snapshot|watch|focus`) sees
//! what the operator sees, as the semantic tree: the view, the focused
//! node, the actions she runs.
//!
//! - The UI thread, after a drawn frame ([`AppState::watch_drawn`]), stores
//!   the frame's window tree in [`Shared`] and turns what changed (focus,
//!   view, overlay, toast) into [`Event`]s; [`AppState::apply`] adds each
//!   action it runs. Both are a lock and a push: nothing waits on a client.
//! - [`server`] owns the socket: a listener thread and one thread per
//!   client, which read [`Shared`] and never reach `AppState`, so nothing
//!   on the socket can change HEXE's state, send traffic or change scope.
//! - [`client`] is the `hexe ui` command.
//!
//! **Privacy.** The tree carries what is on screen, a target's text too
//! (`Origin::Target`, captured traffic). The socket is local only (no TCP),
//! its directory 0700 and the socket 0600, and a peer of another uid is
//! refused, and the client refuses a server of another uid. `redact`
//! replaces a target's and a plugin's text, plugin keys and entity refs
//! with their byte length.
//!
//! Off by default; with it off nothing is built and no socket exists.
//!
//! **Full control.** Started with `--fully-controlled`, the same socket also
//! takes requests that act ([`control`]); without the flag it stays
//! read-only.

mod app;
#[cfg(target_os = "linux")]
pub mod client;
pub mod control;
#[cfg(target_os = "linux")]
pub mod server;
/// Elsewhere the watch does not start (it needs `SO_PEERCRED`).
#[cfg(not(target_os = "linux"))]
#[path = "server_stub.rs"]
pub mod server;

#[cfg(test)]
mod tests;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use hexe_core::tree::{NodeId, NodeKey};
use serde_json::{json, Value};

use crate::tree::snapshot::{key_text, marked, node_line, subtree};
use crate::tree::{Node, Tree};

/// Events the ring keeps for `watch --since` and slow clients.
pub const EVENT_RING: usize = 500;

/// Where an action came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// A key (or a paste).
    Key,
    /// The mouse, on this node when the pointer was over one.
    Mouse(Option<NodeId>),
    /// A row of the command palette.
    Palette,
    /// Anything else: an agent's `ui_act`, the tutorial, HEXE itself.
    Other,
}

impl Source {
    fn word(self) -> &'static str {
        match self {
            Self::Key => "key",
            Self::Mouse(_) => "mouse",
            Self::Palette => "palette",
            Self::Other => "other",
        }
    }
}

/// A node as an event names it: its id, key path and its own line.
#[derive(Debug, Clone)]
pub struct NodeRef {
    /// The node's id.
    pub id: NodeId,
    /// Its key path, root first.
    pub path: Vec<NodeKey>,
    /// The node itself (role, texts, actions).
    pub node: Node,
}

impl NodeRef {
    /// `node` of `tree`.
    pub fn of(tree: &Tree, node: &Node) -> Self {
        Self {
            id: node.id,
            path: tree.path(node),
            node: node.clone(),
        }
    }

    fn json(&self, redact: bool) -> Value {
        json!({
            "id": self.id.to_string(),
            "path": path_text(&self.path, redact),
            "role": self.node.role.name(),
            "label": marked(&self.node.label, redact),
            "line": node_line(&self.node, 0, redact),
        })
    }
}

/// A key path as text: the segments joined by `/`.
pub fn path_text(path: &[NodeKey], redact: bool) -> String {
    path.iter()
        .map(|k| key_text(k, redact))
        .collect::<Vec<_>>()
        .join("/")
}

/// The node under the pointer: the node region topmost there, else the
/// deepest (last drawn) node whose laid-out area holds the cell.
pub fn node_under(hits: &crate::hit::HitMap, column: u16, row: u16) -> Option<NodeId> {
    let p = ratatui::layout::Position::new(column, row);
    hits.node_at(column, row).or_else(|| {
        hits.layout()
            .iter()
            .rev()
            .find(|(r, _, _)| r.contains(p))
            .map(|(_, id, _)| *id)
    })
}

/// What happened.
#[derive(Debug, Clone)]
pub enum Kind {
    /// The focused node changed.
    Focus(NodeRef),
    /// The view (lens or place) changed.
    View(NodeRef),
    /// An action ran.
    Action {
        /// The action's keymap id.
        id: &'static str,
        /// Where it came from.
        source: Source,
        /// The node it ran on, when one is known.
        target: Option<NodeRef>,
        /// An agent did it, over the full-control socket.
        agent: bool,
    },
    /// An overlay (dialog, menu, palette, …) opened.
    Open(&'static str),
    /// An overlay closed.
    Close(&'static str),
    /// A toast showed.
    Toast {
        /// `info`, `success`, `warn`, `error`.
        level: &'static str,
        /// Its text (it may name a target's host or path: redacted with
        /// the rest).
        text: String,
    },
}

/// One event of the stream.
#[derive(Debug, Clone)]
pub struct Event {
    /// Its number (1, 2, …; a gap is what a slow client missed).
    pub seq: u64,
    /// When, in Unix milliseconds.
    pub at_ms: u64,
    /// What.
    pub kind: Kind,
}

impl Event {
    /// The event as one JSON object (one line of the stream).
    pub fn json(&self, redact: bool) -> Value {
        let mut v = match &self.kind {
            Kind::Focus(n) => json!({ "kind": "focus", "node": n.json(redact) }),
            Kind::View(n) => json!({ "kind": "view", "node": n.json(redact) }),
            Kind::Action {
                id,
                source,
                target,
                agent,
            } => json!({
                "kind": "action",
                "action": id,
                "source": source.word(),
                "agent": agent,
                "node": target.as_ref().map(|n| n.json(redact)),
            }),
            Kind::Open(o) => json!({ "kind": "open", "overlay": o }),
            Kind::Close(o) => json!({ "kind": "close", "overlay": o }),
            Kind::Toast { level, text } => json!({
                "kind": "toast",
                "level": level,
                "text": if redact {
                    format!("‹{} bytes›", text.len())
                } else {
                    crate::tree::escape_untrusted(text)
                },
            }),
        };
        v["seq"] = json!(self.seq);
        v["at"] = json!(self.at_ms);
        v
    }
}

/// The last drawn frame, as clients read it.
#[derive(Debug)]
pub struct Frame {
    /// The window's tree (the view under the root, then the shell).
    pub tree: Tree,
    /// The focus path's ids, root first.
    pub focus: Vec<NodeId>,
    /// The screen's size.
    pub size: (u16, u16),
    /// When it was drawn, in Unix milliseconds.
    pub at_ms: u64,
    /// The open overlay, if any (overlays are not tree nodes yet).
    pub overlay: Option<&'static str>,
}

impl Frame {
    /// The view's part of the tree in the snapshot format: the root's line
    /// and the view's subtree, as the `tree__*` captures pin it.
    pub fn tree_text(&self, redact: bool) -> String {
        let Some(root) = self.tree.root() else {
            return String::new();
        };
        let mut out = node_line(root, 0, redact);
        out.push('\n');
        if let Some(view) = self.tree.children(root).first() {
            out.push_str(&subtree(&self.tree, view, 0, redact));
        }
        out
    }

    /// The shell's navigation (the root's other children), one level up.
    pub fn shell_text(&self, redact: bool) -> String {
        let Some(root) = self.tree.root() else {
            return String::new();
        };
        self.tree
            .children(root)
            .iter()
            .skip(1)
            .map(|n| subtree(&self.tree, n, 1, redact))
            .collect()
    }

    /// The focus path's nodes, root first.
    pub fn focus_nodes(&self) -> Vec<&Node> {
        self.focus
            .iter()
            .filter_map(|id| self.tree.get(*id))
            .collect()
    }

    /// `snapshot`'s answer.
    pub fn snapshot_json(&self, redact: bool) -> Value {
        let focus = self.focus_nodes();
        json!({
            "ok": true,
            "pid": std::process::id(),
            "at": self.at_ms,
            "size": [self.size.0, self.size.1],
            "view": focus.get(1).map(|n| NodeRef::of(&self.tree, n).json(redact)),
            "focus": focus.last().map(|n| NodeRef::of(&self.tree, n).json(redact)),
            "overlay": self.overlay,
            "tree": self.tree_text(redact),
            "shell": self.shell_text(redact),
        })
    }

    /// `nodes`' answer: every node of the window, preorder, with the id and
    /// the actions `act` takes.
    pub fn nodes_json(&self, redact: bool) -> Value {
        let nodes: Vec<Value> = self
            .tree
            .preorder()
            .map(|n| {
                json!({
                    "id": n.id.to_string(),
                    "line": node_line(n, n.depth, redact),
                    "actions": n.actions.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(),
                })
            })
            .collect();
        json!({
            "ok": true,
            "pid": std::process::id(),
            "at": self.at_ms,
            "overlay": self.overlay,
            "nodes": nodes,
        })
    }

    /// `focus`'s answer: the focused node and its ancestors, root first,
    /// each with its actions (its snapshot line carries them).
    pub fn focus_json(&self, redact: bool) -> Value {
        let nodes: Vec<Value> = self
            .focus_nodes()
            .iter()
            .map(|n| {
                let mut v = NodeRef::of(&self.tree, n).json(redact);
                v["actions"] = n
                    .actions
                    .iter()
                    .map(|a| {
                        json!({
                            "name": a.name.as_str(),
                            "label": marked(&a.label, redact),
                            "kind": a.kind.word(),
                        })
                    })
                    .collect();
                v
            })
            .collect();
        json!({
            "ok": true,
            "pid": std::process::id(),
            "at": self.at_ms,
            "overlay": self.overlay,
            "path": nodes,
        })
    }
}

/// The ring of recent events.
#[derive(Debug, Default)]
pub struct Ring {
    /// The next event's number.
    next: u64,
    items: VecDeque<Event>,
}

impl Ring {
    /// Adds an event, dropping the oldest past [`EVENT_RING`].
    pub fn push(&mut self, at_ms: u64, kind: Kind) {
        self.next += 1;
        if self.items.len() >= EVENT_RING {
            self.items.pop_front();
        }
        self.items.push_back(Event {
            seq: self.next,
            at_ms,
            kind,
        });
    }

    /// The events from number `from` on, and how many before them the ring
    /// no longer holds (a client that fell behind).
    pub fn since_seq(&self, from: u64) -> (u64, Vec<Event>) {
        let oldest = self.items.front().map_or(self.next + 1, |e| e.seq);
        let dropped = oldest.saturating_sub(from.max(1));
        let events = self
            .items
            .iter()
            .filter(|e| e.seq >= from)
            .cloned()
            .collect();
        (dropped, events)
    }

    /// The number of the first event at or after `at_ms` (or the next one).
    pub fn first_since(&self, at_ms: u64) -> u64 {
        self.items
            .iter()
            .find(|e| e.at_ms >= at_ms)
            .map_or(self.next + 1, |e| e.seq)
    }

    /// The next event's number.
    pub fn next_seq(&self) -> u64 {
        self.next + 1
    }
}

/// What the UI thread and the socket's threads share.
#[derive(Debug, Default)]
pub struct Shared {
    /// The last drawn frame.
    pub frame: Mutex<Option<Arc<Frame>>>,
    /// Recent events.
    pub events: Mutex<Ring>,
    /// Woken on each new event and on stop.
    pub cond: Condvar,
    /// Set when the watch stops.
    pub stop: AtomicBool,
    /// Where requests that act go; `None`: read-only.
    pub control: Option<tokio::sync::mpsc::Sender<control::Request>>,
}

impl Shared {
    /// Adds an event and wakes the watchers.
    pub fn push(&self, kind: Kind) {
        if let Ok(mut ring) = self.events.lock() {
            ring.push(now_ms(), kind);
        }
        self.cond.notify_all();
    }

    /// Replaces the frame clients read.
    pub fn set_frame(&self, frame: Frame) {
        if let Ok(mut f) = self.frame.lock() {
            *f = Some(Arc::new(frame));
        }
    }
}

/// Now, in Unix milliseconds.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// What the last frame showed, to see what changed.
#[derive(Debug, Default)]
struct Last {
    focus: Option<NodeId>,
    view: Option<NodeId>,
    overlay: Option<&'static str>,
    toast: Option<(String, Instant)>,
}

/// The watch on the UI thread: the server while it runs, and what the
/// last frame showed.
#[derive(Debug, Default)]
pub struct Watch {
    server: Option<server::Server>,
    /// Set by `process_event` for the action it is about to apply.
    pub source: Option<Source>,
    /// How deep `apply` is nested (only the outermost action, and the
    /// palette's run one level down, are events).
    pub depth: u32,
    last: Last,
    /// A directory for the socket instead of the default (tests).
    pub dir: Option<PathBuf>,
    /// Set while an agent's input runs (it marks the events).
    pub agent: bool,
    /// `--fully-controlled`: the socket's way to the event loop.
    control: Option<tokio::sync::mpsc::Sender<control::Request>>,
}

impl Watch {
    /// True while the socket is open.
    pub fn active(&self) -> bool {
        self.server.is_some()
    }

    /// Turns full control on for this run (`--fully-controlled`): the
    /// requests come out of the returned receiver. An open read-only socket
    /// is closed; [`Self::configure`] opens it again.
    pub fn allow_control(&mut self) -> tokio::sync::mpsc::Receiver<control::Request> {
        let (tx, rx) = tokio::sync::mpsc::channel(control::MAX_PENDING);
        self.server = None;
        self.control = Some(tx);
        rx
    }

    /// True when agents have full control of this run.
    pub fn controlled(&self) -> bool {
        self.control.is_some()
    }

    /// The socket's path while it is open.
    #[cfg(test)]
    pub fn socket(&self) -> Option<&std::path::Path> {
        self.server.as_ref().map(|s| s.path())
    }

    /// Turns the watch on or off; says why it could not start.
    pub fn configure(&mut self, on: bool) -> Option<String> {
        if !on {
            self.server = None;
            self.last = Last::default();
            return None;
        }
        if self.server.is_some() {
            return None;
        }
        let dir = match self.dir.clone().or_else(server::default_dir) {
            Some(d) => d,
            None => return Some("no runtime or state directory".to_owned()),
        };
        let shared = Shared {
            control: self.control.clone(),
            ..Shared::default()
        };
        match server::Server::start(&dir, Arc::new(shared)) {
            Ok(s) => {
                tracing::info!(socket = %s.path().display(), "tree watch listening");
                self.server = Some(s);
                None
            }
            Err(e) => Some(e.to_string()),
        }
    }

    fn shared(&self) -> Option<&Shared> {
        self.server.as_ref().map(|s| s.shared())
    }
}
