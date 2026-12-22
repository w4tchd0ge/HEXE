//! The AT-SPI sink through `molerat` 0.1.0 (feature `a11y`, `atspi` only;
//! user decision 2026-12-17). The only module that names molerat or
//! AccessKit.
//!
//! - **`publish`, not `update`.** molerat's `update(TreeUpdate)` clears its
//!   action registry, so AT-SPI action requests for nodes sent that way are
//!   dropped. Each changed frame is therefore published whole through
//!   `Molerat::publish(..)`, which registers the handlers again; HEXE's own
//!   diff ([`super::Export::frame`]) only decides *whether* to publish.
//!   molerat keeps the latest full tree for a screen reader that connects
//!   late.
//! - **Its own thread.** `Molerat<M>` is `!Send` (its handlers are
//!   `Box<dyn Fn>`), so it is created and lives on the `hexe-a11y` thread.
//!   The UI thread hands over whole trees through a one-slot mailbox
//!   (newest wins, never waits) and reads requests from a bounded channel.
//! - **Contained.** The thread runs under `hexe_core::contain::contained`;
//!   a panic there (or one the hook attributes to molerat/AccessKit, see
//!   [`super::is_export_panic`]) only stops the export.

use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use hexe_core::tree::NodeState;
use molerat::accesskit::{self, Invalid};
use molerat::{Molerat, Ui};

use super::map::{ExportRole, ExportTree};
use super::{NodeRequest, TreeSink, THREAD_NAME};

/// Requests waiting for the UI at most; more are dropped.
const MAX_REQUESTS: usize = 64;

/// How often the thread looks for action requests while no tree arrives.
const POLL: Duration = Duration::from_millis(50);

#[derive(Default)]
struct Mailbox {
    tree: Option<ExportTree>,
    stop: bool,
}

type Shared = Arc<(Mutex<Mailbox>, Condvar)>;

/// The AT-SPI sink.
pub struct MoleratSink {
    mailbox: Shared,
    requests: Receiver<NodeRequest>,
    failed: Arc<Mutex<Option<String>>>,
}

impl MoleratSink {
    /// Starts the export thread (which connects to the session bus on its
    /// own, through AccessKit's adapter thread).
    pub fn spawn() -> Result<Self, String> {
        Self::spawn_with(|| Molerat::<NodeRequest>::new_atspi("HEXE"))
    }

    /// Starts the thread over the handle `make` builds there (tests use a
    /// bus-less `Molerat::new`).
    pub(super) fn spawn_with(
        make: impl FnOnce() -> Molerat<NodeRequest> + Send + 'static,
    ) -> Result<Self, String> {
        let mailbox: Shared = Arc::default();
        let failed = Arc::new(Mutex::new(None));
        let (tx, requests) = mpsc::sync_channel(MAX_REQUESTS);
        let (m, f) = (Arc::clone(&mailbox), Arc::clone(&failed));
        std::thread::Builder::new()
            .name(THREAD_NAME.into())
            .spawn(move || {
                let run = hexe_core::contain::contained(|| run(make, &m, &tx));
                let why = match run {
                    Ok(()) => return,
                    Err(panic) => format!("the accessibility thread stopped: {panic}"),
                };
                if let Ok(mut slot) = f.lock() {
                    *slot = Some(why);
                }
            })
            .map_err(|e| format!("cannot start the accessibility thread: {e}"))?;
        Ok(Self {
            mailbox,
            requests,
            failed,
        })
    }
}

impl Drop for MoleratSink {
    fn drop(&mut self) {
        // Never joined: the UI thread must not wait on D-Bus.
        let (lock, cv) = &*self.mailbox;
        if let Ok(mut m) = lock.lock() {
            m.stop = true;
        }
        cv.notify_all();
    }
}

impl TreeSink for MoleratSink {
    fn publish(&mut self, tree: &ExportTree) {
        let (lock, cv) = &*self.mailbox;
        if let Ok(mut m) = lock.lock() {
            // Newest wins: a tree the thread has not taken yet is replaced.
            m.tree = Some(tree.clone());
        }
        cv.notify_one();
    }

    fn take_requests(&mut self) -> Vec<NodeRequest> {
        self.requests.try_iter().collect()
    }

    fn failure(&self) -> Option<String> {
        self.failed.lock().ok().and_then(|f| f.clone())
    }
}

/// The export thread's loop.
fn run(
    make: impl FnOnce() -> Molerat<NodeRequest>,
    mailbox: &Shared,
    requests: &SyncSender<NodeRequest>,
) {
    let mut molerat = make();
    let (lock, cv) = &**mailbox;
    loop {
        let tree = {
            let Ok(mut m) = lock.lock() else { return };
            if m.tree.is_none() && !m.stop {
                m = match cv.wait_timeout(m, POLL) {
                    Ok((m, _)) => m,
                    Err(_) => return,
                };
            }
            if m.stop {
                return;
            }
            m.tree.take()
        };
        if let Some(tree) = tree {
            publish(&mut molerat, &tree);
        }
        for request in molerat.messages() {
            // Full: the UI is behind; a dropped request is a lost click.
            let _ = requests.try_send(request);
        }
    }
}

/// Publishes `tree` whole (see the module docs for why not `update`).
pub(super) fn publish(molerat: &mut Molerat<NodeRequest>, tree: &ExportTree) {
    molerat.publish(|ui| {
        // molerat's own root is the window; HEXE's root's children hang
        // under it.
        if let Some(root) = tree.get(0) {
            for c in &root.children {
                add(ui, tree, *c);
            }
        }
    });
}

/// Adds the node at `i` and its subtree. Recursion is bounded by the tree's
/// depth cap (`MAX_DEPTH`).
fn add(ui: &mut Ui<'_, NodeRequest>, tree: &ExportTree, i: u32) {
    let Some(n) = tree.get(i) else { return };
    let mut node = ui
        .container(n.key.clone(), role(n.role), |ui| {
            for c in &n.children {
                add(ui, tree, *c);
            }
        })
        .label(n.label.clone());
    if let Some(v) = &n.value {
        node = node.value(v.clone());
    }
    if let Some(d) = &n.description {
        node = node.description(d.clone());
    }
    let s = n.state;
    node = node
        .focused(Some(n.id) == tree.focus)
        .selected(s.contains(NodeState::SELECTED))
        .disabled(s.contains(NodeState::DISABLED));
    if s.contains(NodeState::EXPANDED) {
        node = node.expanded(true);
    } else if s.contains(NodeState::COLLAPSED) {
        node = node.expanded(false);
    }
    let (set_size, position, untrusted) = (n.set_size, n.position, n.untrusted);
    node = node.with_accesskit(|a| {
        if s.contains(NodeState::READ_ONLY) {
            a.set_read_only();
        }
        if s.contains(NodeState::BUSY) {
            a.set_busy();
        }
        if s.contains(NodeState::MODAL) {
            a.set_modal();
        }
        if s.contains(NodeState::VISITED) {
            a.set_visited();
        }
        if s.contains(NodeState::INVALID) {
            a.set_invalid(Invalid::True);
        }
        if let Some(total) = set_size {
            a.set_size_of_set(usize::try_from(total).unwrap_or(usize::MAX));
        }
        // AccessKit's position is zero-based; ours is one-based.
        if let Some(p) = position.and_then(|p| p.checked_sub(1)) {
            a.set_position_in_set(usize::try_from(p).unwrap_or(usize::MAX));
        }
        if untrusted {
            // §12.1: marked for assistive technology that reads it.
            a.set_class_name("hexe-untrusted");
        }
    });
    let mut seen = std::collections::HashSet::new();
    for act in &n.actions {
        // molerat asserts on a custom action registered twice on a node.
        if !seen.insert(act.name.as_str()) {
            continue;
        }
        let request = NodeRequest {
            node: n.id,
            action: act.name.clone(),
        };
        node = if act.primary {
            node.on_click(move || request.clone())
        } else {
            node.custom_action(act.name.as_str(), act.label.clone(), move || {
                request.clone()
            })
        };
    }
}

/// The AccessKit role of an exported role.
fn role(r: ExportRole) -> accesskit::Role {
    use accesskit::Role as A;
    match r {
        ExportRole::Window => A::Window,
        ExportRole::Region => A::Region,
        ExportRole::Group => A::Group,
        ExportRole::Toolbar => A::Toolbar,
        ExportRole::TabList => A::TabList,
        ExportRole::Tab => A::Tab,
        ExportRole::TabPanel => A::TabPanel,
        ExportRole::List => A::List,
        ExportRole::ListItem => A::ListItem,
        ExportRole::ListBox => A::ListBox,
        ExportRole::ListBoxOption => A::ListBoxOption,
        ExportRole::Table => A::Table,
        ExportRole::Row => A::Row,
        ExportRole::Cell => A::Cell,
        ExportRole::ColumnHeader => A::ColumnHeader,
        ExportRole::Tree => A::Tree,
        ExportRole::TreeItem => A::TreeItem,
        ExportRole::DescriptionList => A::DescriptionList,
        ExportRole::Term => A::Term,
        ExportRole::Definition => A::Definition,
        ExportRole::Heading => A::Heading,
        ExportRole::Paragraph => A::Paragraph,
        ExportRole::Label => A::Label,
        ExportRole::Document => A::Document,
        ExportRole::Code => A::Code,
        ExportRole::Button => A::Button,
        ExportRole::CheckBox => A::CheckBox,
        ExportRole::ComboBox => A::ComboBox,
        ExportRole::TextInput => A::TextInput,
        ExportRole::MultilineTextInput => A::MultilineTextInput,
        ExportRole::Menu => A::Menu,
        ExportRole::MenuItem => A::MenuItem,
        ExportRole::Dialog => A::Dialog,
        ExportRole::AlertDialog => A::AlertDialog,
        ExportRole::Status => A::Status,
        ExportRole::Alert => A::Alert,
        ExportRole::Log => A::Log,
        ExportRole::Splitter => A::Splitter,
        ExportRole::Mark => A::Mark,
        ExportRole::Link => A::Link,
        ExportRole::Article => A::Article,
    }
}

#[cfg(test)]
mod tests;
