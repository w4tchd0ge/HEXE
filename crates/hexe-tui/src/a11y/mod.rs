//! The export adapter (ST4, `docs/arch/semantic-tree.md` §11, §12): the
//! window's semantic tree published to local assistive technology (AT-SPI,
//! through `molerat`, feature `a11y`) and to agents (`ui_snapshot` /
//! `ui_act` on the Apprentice server, every build).
//!
//! - [`map`]: the exported shape, pure ([`ExportTree`]).
//! - [`allow`]: the agent action allowlist (§12.3).
//! - [`snapshot`]: `ui_snapshot`'s nested JSON from an [`ExportTree`].
//! - `molerat_sink` (feature `a11y`): the AT-SPI [`TreeSink`] on its own
//!   thread. It is the only module that names molerat or AccessKit.
//!
//! **Cost.** With the feature off, or `[a11y] enabled = false` (the
//! default), [`Export`] holds no sink: no tree is built for it, no thread
//! runs and nothing contacts D-Bus. With a sink, each drawn frame builds the
//! window's tree and diffs it against the last one; only a change is
//! published (whole, see `molerat_sink`).
//!
//! **Panics.** molerat's wrapper and `accesskit_unix` may panic on an
//! unrecoverable D-Bus error, on a thread of theirs. [`is_export_panic`]
//! lets the terminal-restore panic hook recognise such a panic and only log
//! it (rule 6); the export then turns itself off with a toast.

pub mod allow;
mod app;
pub mod map;
#[cfg(feature = "a11y")]
mod molerat_sink;
pub mod snapshot;

use std::sync::Mutex;

use hexe_core::tree::{ActionName, NodeId};

pub use map::ExportTree;

use crate::dispatch::View;
use crate::tree::{diff, Tree};

/// The export thread's name.
pub const THREAD_NAME: &str = "hexe-a11y";

/// An action request from a local assistive technology, drained on the UI
/// thread between frames and run only through [`allow::resolve`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeRequest {
    /// The node.
    pub node: NodeId,
    /// The action's keymap id.
    pub action: ActionName,
}

/// Where the exported tree goes.
pub trait TreeSink {
    /// Publishes `tree`, which differs from the last one published. Never
    /// blocks the caller.
    fn publish(&mut self, tree: &ExportTree);
    /// The action requests that arrived since the last call.
    fn take_requests(&mut self) -> Vec<NodeRequest>;
    /// Why the sink stopped, once it has.
    fn failure(&self) -> Option<String>;
}

/// A panic in the export's own code or its platform crates, recorded by the
/// panic hook ([`note_export_panic`]).
static EXPORT_PANIC: Mutex<Option<String>> = Mutex::new(None);

/// Crates whose panics belong to the export (path components of a panic's
/// source file, as cargo unpacks them: `<name>-<version>`).
const EXPORT_CRATES: &[&str] = &[
    "molerat-",
    "accesskit_unix-",
    "accesskit_atspi_common-",
    "accesskit_consumer-",
    "atspi-",
    "atspi-common-",
    "atspi-proxies-",
];

/// True when a panic at `file` on the thread named `thread` belongs to the
/// accessibility export: the export thread itself, or a source file of
/// molerat, AccessKit's Unix adapter or the AT-SPI crates (their event-loop
/// thread is unnamed). zbus is not listed: the keychain uses it too.
pub fn is_export_panic(file: &str, thread: Option<&str>) -> bool {
    thread == Some(THREAD_NAME)
        || file.split(['/', '\\']).any(|part| {
            EXPORT_CRATES.iter().any(|c| {
                part.strip_prefix(c)
                    .is_some_and(|v| v.starts_with(|ch: char| ch.is_ascii_digit()))
            })
        })
}

/// Records an export panic (from the panic hook; never panics itself).
pub fn note_export_panic(message: &str) {
    let first: String = message
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(80)
        .collect();
    if let Ok(mut slot) = EXPORT_PANIC.lock() {
        slot.get_or_insert(first);
    }
}

fn take_export_panic() -> Option<String> {
    EXPORT_PANIC.lock().ok().and_then(|mut s| s.take())
}

/// Opens the platform sink, or says why there is none.
fn open_sink() -> Result<Box<dyn TreeSink>, String> {
    #[cfg(feature = "a11y")]
    {
        molerat_sink::MoleratSink::spawn().map(|s| Box::new(s) as Box<dyn TreeSink>)
    }
    #[cfg(not(feature = "a11y"))]
    {
        Err("this build has no `a11y` feature".into())
    }
}

/// The export's state on the UI thread.
#[derive(Default)]
pub struct Export {
    sink: Option<Box<dyn TreeSink>>,
    /// The last tree published (diffed against the next frame's).
    last: Option<Tree>,
    /// Turned off after a failure until hexe restarts (the platform's
    /// event loop may be gone for good).
    broken: bool,
}

impl std::fmt::Debug for Export {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Export")
            .field("active", &self.sink.is_some())
            .field("broken", &self.broken)
            .finish()
    }
}

impl Export {
    /// Applies `[a11y] enabled`. Returns a message for a toast when the
    /// setting cannot take effect.
    pub fn configure(&mut self, enabled: bool) -> Option<String> {
        if !enabled {
            self.sink = None;
            self.last = None;
            return None;
        }
        if self.sink.is_some() {
            return None;
        }
        if self.broken {
            return Some("Accessibility export is off after an error · restart HEXE".into());
        }
        match open_sink() {
            Ok(sink) => {
                self.attach(sink);
                None
            }
            Err(why) => Some(format!("Accessibility export unavailable: {why}")),
        }
    }

    /// Uses `sink` (tests attach a fake one).
    pub fn attach(&mut self, sink: Box<dyn TreeSink>) {
        self.sink = Some(sink);
        self.last = None;
    }

    /// True while a sink is attached: the app then builds the window's tree
    /// after each frame.
    pub fn active(&self) -> bool {
        self.sink.is_some()
    }

    /// After a drawn frame: publishes `view`'s tree when it differs from
    /// the last one published.
    pub fn frame(&mut self, view: Option<&View>) {
        let Some(sink) = self.sink.as_mut() else {
            return;
        };
        let Some(view) = view else {
            return;
        };
        let tree = view.tree();
        let changed = match &self.last {
            Some(old) => !diff(old, tree).is_empty(),
            None => true,
        };
        if changed {
            sink.publish(&ExportTree::of(tree));
            self.last = Some(tree.clone());
        }
    }

    /// The requests that arrived since the last call.
    pub fn take_requests(&mut self) -> Vec<NodeRequest> {
        self.sink
            .as_mut()
            .map(|s| s.take_requests())
            .unwrap_or_default()
    }

    /// When the sink has stopped (an error on its thread or a panic the
    /// hook recorded): turns the export off and returns the reason, once.
    pub fn poll_failure(&mut self) -> Option<String> {
        let recorded = take_export_panic();
        let sink = self.sink.as_ref()?;
        let why = sink.failure().or(recorded)?;
        self.sink = None;
        self.last = None;
        self.broken = true;
        Some(why)
    }
}

#[cfg(test)]
mod tests;
