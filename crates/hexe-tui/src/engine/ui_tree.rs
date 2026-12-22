//! The Apprentice's way to the window's tree (ST4, `docs/arch/semantic-tree.md`
//! §11 "Agents"): `ui_snapshot` and `ui_act` are answered by the UI thread,
//! which owns the tree, so the facade queues a request here, wakes the UI
//! with an [`ApprenticeNotice::UiTree`] and waits a bounded time for the
//! reply. The UI drains the queue between frames
//! (`AppState::serve_ui_requests`); nothing is built while nobody asks.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hexe_core::apprentice::tools::ToolError;
use hexe_core::apprentice::ui_tools::{
    UiActArgs, UiActOutcome, UiSnapshot, UiSnapshotArgs, UI_DETACHED,
};
use tokio::sync::oneshot;

use super::apprentice::ApprenticeNotice;
use super::notice::{EngineNotice, NoticeTx};

/// Requests waiting for the UI at most (a client's burst past it is
/// refused, never queued without bound).
pub const MAX_PENDING: usize = 16;

/// How long a facade waits for the UI's answer.
pub const REPLY_TIMEOUT: Duration = Duration::from_secs(3);

/// One request for the UI thread, with where its answer goes.
#[derive(Debug)]
pub enum UiRequest {
    /// `ui_snapshot`.
    Snapshot(
        UiSnapshotArgs,
        oneshot::Sender<Result<UiSnapshot, ToolError>>,
    ),
    /// `ui_act`.
    Act(UiActArgs, oneshot::Sender<Result<UiActOutcome, ToolError>>),
}

#[derive(Debug, Default)]
struct Shared {
    queue: Mutex<VecDeque<UiRequest>>,
    /// The UI's wake-up; `None` for a facade with no window.
    wake: Option<NoticeTx>,
}

/// The queue between the Apprentice's facades and the UI thread.
#[derive(Debug, Clone, Default)]
pub struct UiBridge(Arc<Shared>);

impl UiBridge {
    /// A bridge to the UI behind `wake`.
    pub fn new(wake: NoticeTx) -> Self {
        Self(Arc::new(Shared {
            queue: Mutex::default(),
            wake: Some(wake),
        }))
    }

    /// A bridge with no window: every request is refused at once.
    pub fn detached() -> Self {
        Self::default()
    }

    /// Takes every waiting request (the UI thread, between frames).
    pub fn take(&self) -> Vec<UiRequest> {
        self.0
            .queue
            .lock()
            .map(|mut q| q.drain(..).collect())
            .unwrap_or_default()
    }

    /// Asks the UI for a snapshot.
    pub async fn snapshot(&self, args: UiSnapshotArgs) -> Result<UiSnapshot, ToolError> {
        let (tx, rx) = oneshot::channel();
        self.ask(UiRequest::Snapshot(args, tx), rx).await
    }

    /// Asks the UI to run a node action.
    pub async fn act(&self, args: UiActArgs) -> Result<UiActOutcome, ToolError> {
        let (tx, rx) = oneshot::channel();
        self.ask(UiRequest::Act(args, tx), rx).await
    }

    async fn ask<R>(
        &self,
        request: UiRequest,
        rx: oneshot::Receiver<Result<R, ToolError>>,
    ) -> Result<R, ToolError> {
        let Some(wake) = &self.0.wake else {
            return Err(ToolError::Unavailable(UI_DETACHED.into()));
        };
        {
            let Ok(mut q) = self.0.queue.lock() else {
                return Err(ToolError::Internal("the window queue is broken".into()));
            };
            if q.len() >= MAX_PENDING {
                return Err(ToolError::Unavailable(
                    "the window is busy; try again".into(),
                ));
            }
            q.push_back(request);
        }
        // Delivered (not offered): a dropped wake-up would leave the call
        // waiting; both the wake-up and the answer share one deadline.
        let answer = async {
            wake.deliver(EngineNotice::Apprentice(ApprenticeNotice::UiTree))
                .await;
            rx.await
        };
        match tokio::time::timeout(REPLY_TIMEOUT, answer).await {
            Ok(Ok(r)) => r,
            Ok(Err(_)) | Err(_) => Err(ToolError::Unavailable("the window did not answer".into())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_detached_bridge_refuses_at_once() {
        let b = UiBridge::detached();
        let r = b.snapshot(UiSnapshotArgs::default()).await;
        assert!(matches!(r, Err(ToolError::Unavailable(m)) if m == UI_DETACHED));
        assert!(b.take().is_empty());
    }
}
