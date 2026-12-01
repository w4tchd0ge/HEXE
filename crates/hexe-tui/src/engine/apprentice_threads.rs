//! AP6 §16: the pieces of the driver's threads that are not the answer loop:
//! the one shared model slot ([`Gate`]), the off-UI-thread writer of the
//! thread files ([`ThreadWriter`]) and the thread views of the snapshot.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::{mpsc, Arc, Mutex as StdMutex, PoisonError};

use hexe_core::apprentice::driver::thread::{Header, Record, ThreadDir, ThreadId};
use hexe_core::apprentice::driver::ModelGate;
use tokio::sync::oneshot;

// ---------------------------------------------------------------------------
// The model slot (§16.4)
// ---------------------------------------------------------------------------

/// One model slot shared by every thread. A waiting round of the
/// **foreground** thread goes first, then the others, oldest first. A permit
/// is handed straight to the next waiter when dropped; one dropped unread (a
/// waiter that stopped) passes on again, so the slot can never be lost.
#[derive(Default)]
pub(crate) struct Gate {
    inner: StdMutex<GateInner>,
}

#[derive(Default)]
struct GateInner {
    busy: bool,
    waiters: VecDeque<Waiter>,
    foreground: Option<ThreadId>,
}

struct Waiter {
    thread: ThreadId,
    tx: oneshot::Sender<GatePermit>,
}

impl Gate {
    fn lock(&self) -> std::sync::MutexGuard<'_, GateInner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The thread the operator is looking at (its rounds go first).
    pub(crate) fn set_foreground(&self, id: &ThreadId) {
        self.lock().foreground = Some(id.clone());
    }

    /// Whether a round holds the slot.
    pub(crate) fn busy(&self) -> bool {
        self.lock().busy
    }

    /// Hands the slot to the next live waiter, or frees it.
    fn release(self: &Arc<Self>) {
        loop {
            let next = {
                let mut g = self.lock();
                g.waiters.retain(|w| !w.tx.is_closed());
                let fg = g.foreground.clone();
                let pick = g
                    .waiters
                    .iter()
                    .position(|w| Some(&w.thread) == fg.as_ref())
                    .or(if g.waiters.is_empty() { None } else { Some(0) });
                match pick.and_then(|i| g.waiters.remove(i)) {
                    Some(w) => w,
                    None => {
                        g.busy = false;
                        return;
                    }
                }
            };
            match next.tx.send(GatePermit {
                gate: Some(self.clone()),
            }) {
                Ok(()) => return,
                // The waiter went away: defuse this permit and try the next.
                Err(mut p) => p.gate = None,
            }
        }
    }
}

/// Held while one round streams; dropping it passes the slot on.
pub(crate) struct GatePermit {
    gate: Option<Arc<Gate>>,
}

impl Drop for GatePermit {
    fn drop(&mut self) {
        if let Some(g) = self.gate.take() {
            g.release();
        }
    }
}

/// One thread's view of the gate (the [`ModelGate`] the loop is given).
pub(crate) struct ThreadGate {
    pub(crate) gate: Arc<Gate>,
    pub(crate) thread: ThreadId,
}

impl ModelGate for ThreadGate {
    type Permit = GatePermit;

    fn try_acquire(&self) -> Option<GatePermit> {
        let mut g = self.gate.lock();
        g.waiters.retain(|w| !w.tx.is_closed());
        if g.busy || !g.waiters.is_empty() {
            return None;
        }
        g.busy = true;
        Some(GatePermit {
            gate: Some(self.gate.clone()),
        })
    }

    async fn acquire(&self) -> GatePermit {
        loop {
            let rx = {
                let mut g = self.gate.lock();
                if !g.busy {
                    g.busy = true;
                    return GatePermit {
                        gate: Some(self.gate.clone()),
                    };
                }
                let (tx, rx) = oneshot::channel();
                g.waiters.push_back(Waiter {
                    thread: self.thread.clone(),
                    tx,
                });
                rx
            };
            if let Ok(p) = rx.await {
                return p;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The thread files' writer (§16.5)
// ---------------------------------------------------------------------------

enum Job {
    Append {
        header: Header,
        records: Vec<Record>,
        compact: bool,
    },
    Delete(ThreadId),
    Archive(String),
    Flush(oneshot::Sender<()>),
}

/// Writes the thread files on one worker thread, in order, never on the UI
/// thread or a tokio worker. A failure is logged (host and size only, never
/// text) and the session keeps its threads in memory.
#[derive(Clone)]
pub(crate) struct ThreadWriter {
    tx: Arc<StdMutex<Option<mpsc::Sender<Job>>>>,
    dir: ThreadDir,
}

impl ThreadWriter {
    /// A writer for `<apprentice_dir>/threads`.
    pub(crate) fn new(apprentice_dir: &Path) -> Self {
        Self {
            tx: Arc::default(),
            dir: ThreadDir::new(apprentice_dir),
        }
    }

    /// The folder.
    pub(crate) fn dir(&self) -> &ThreadDir {
        &self.dir
    }

    fn send(&self, job: Job) {
        let mut g = self.tx.lock().unwrap_or_else(PoisonError::into_inner);
        if g.is_none() {
            let (tx, rx) = mpsc::channel::<Job>();
            let dir = self.dir.clone();
            let spawned = std::thread::Builder::new()
                .name("hexe-threads".into())
                .spawn(move || work(&dir, &rx));
            if spawned.is_err() {
                tracing::warn!("apprentice threads: no writer thread; kept in memory only");
                return;
            }
            *g = Some(tx);
        }
        if let Some(tx) = g.as_ref() {
            let _ = tx.send(job);
        }
    }

    /// Appends `records` to `header.id`'s file (the header first when new).
    pub(crate) fn append(&self, header: &Header, records: Vec<Record>, compact: bool) {
        self.send(Job::Append {
            header: header.clone(),
            records,
            compact,
        });
    }

    /// Deletes `id`'s file.
    pub(crate) fn delete(&self, id: &ThreadId) {
        self.send(Job::Delete(id.clone()));
    }

    /// Moves `main.jsonl` aside as `main-<stamp>.jsonl`.
    pub(crate) fn archive_main(&self, stamp: String) {
        self.send(Job::Archive(stamp));
    }

    /// Waits until every job sent before has been written.
    pub(crate) async fn flush(&self) {
        let (tx, rx) = oneshot::channel();
        self.send(Job::Flush(tx));
        let _ = rx.await;
    }
}

fn work(dir: &ThreadDir, rx: &mpsc::Receiver<Job>) {
    while let Ok(job) = rx.recv() {
        let res = match job {
            Job::Append {
                header,
                records,
                compact,
            } => dir.append(&header, &records, compact).map(drop),
            Job::Delete(id) => dir.delete(&id),
            Job::Archive(stamp) => dir.archive_main(&stamp).map(drop),
            Job::Flush(done) => {
                let _ = done.send(());
                Ok(())
            }
        };
        if let Err(e) = res {
            tracing::warn!(error = %e, "could not write an apprentice thread file");
        }
    }
}

// ---------------------------------------------------------------------------
// Views
// ---------------------------------------------------------------------------

/// Where a thread is (the tabs' markers: `↻` answering or waiting, `✗` the
/// last answer stopped or failed).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThreadState {
    /// Nothing running; the last answer (if any) ended well.
    Idle,
    /// An answer waits for the model slot.
    Queued,
    /// An answer is running.
    Answering,
    /// The last answer was stopped (by the operator, a halt, a quit).
    Stopped,
    /// The last answer failed (the endpoint, a cap).
    Failed,
}

/// One thread in the snapshot (the switcher, the lens list).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadSummary {
    /// The id (`main`, `task-3`).
    pub id: ThreadId,
    /// The title (escaped, at most 48 characters).
    pub title: Arc<str>,
    /// Where it is.
    pub state: ThreadState,
    /// Something ended there while another thread was shown (`•`).
    pub unread: bool,
    /// A closed task (read-only until deleted).
    pub closed: bool,
    /// The main agent started it.
    pub by_agent: bool,
    /// Exchanges (and task results) kept.
    pub exchanges: usize,
    /// How its last answer ended (`None` while it runs or before any; the
    /// stop line is escaped): Quick Cast's ask reads why no Cast came (QC4).
    pub ending: Option<crate::engine::apprentice::ExchangeEnding>,
}

impl ThreadSummary {
    /// `main`, `#3 cart API`.
    pub fn label(&self) -> String {
        match self.id.task_number() {
            Some(n) => format!("#{n} {}", self.title),
            None => "main".into(),
        }
    }

    /// `↻`, `✗`, `✗•`, `•` or nothing. Precedence (`docs/ux/apprentice.md`
    /// §7.2): running (`↻`) wins, then a failed/stopped state (`✗`), which
    /// keeps the unread dot beside it (`✗•`), so unread output never hides
    /// a failure.
    pub fn marker(&self) -> Option<&'static str> {
        match self.state {
            ThreadState::Answering | ThreadState::Queued => Some("↻"),
            ThreadState::Stopped | ThreadState::Failed if self.unread => Some("✗•"),
            ThreadState::Stopped | ThreadState::Failed => Some("✗"),
            ThreadState::Idle if self.unread => Some("•"),
            ThreadState::Idle => None,
        }
    }
}
