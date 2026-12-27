//! Pipe-to-shell on the engine (P0.4): runs a
//! [`hexe_core::pipe::PipeRequest`] on tokio, off the UI thread, and answers
//! with one [`EngineNotice::Piped`]. A run can be cancelled by its id; the
//! engine's shutdown cancels every run (the command's process group is
//! killed).

use std::collections::HashMap;
use std::sync::{Mutex as StdMutex, PoisonError};

use hexe_core::actions::replay::CancellationToken;
use hexe_core::net::SendObserver as _;
use hexe_core::pipe::PipeRequest;

use super::{EngineHandle, EngineNotice, RequestId};

/// The running pipe-to-shell commands, by id, so one can be cancelled.
#[derive(Default)]
pub(super) struct Pipes {
    tokens: StdMutex<HashMap<RequestId, CancellationToken>>,
}

impl Pipes {
    fn insert(&self, id: RequestId, token: CancellationToken) {
        self.lock().insert(id, token);
    }

    fn remove(&self, id: RequestId) {
        self.lock().remove(&id);
    }

    /// Cancels run `id` if it is still running.
    fn cancel(&self, id: RequestId) {
        if let Some(t) = self.lock().get(&id) {
            t.cancel();
        }
    }

    /// Cancels every running command (engine shutdown).
    pub(super) fn cancel_all(&self) {
        for t in self.lock().values() {
            t.cancel();
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<RequestId, CancellationToken>> {
        self.tokens.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// All the command gets to read, for the search for payloads.
fn given(request: &PipeRequest) -> Vec<u8> {
    // A first line no request has.
    let mut out = b"pipe\n".to_vec();
    out.extend_from_slice(request.command.as_bytes());
    out.push(b'\n');
    out.extend_from_slice(&request.stdin);
    out
}

impl EngineHandle {
    /// Runs `request` (the user's command line fed the given bytes) and
    /// answers with [`EngineNotice::Piped`] tagged with the returned id.
    /// Never blocks the caller.
    pub fn pipe(&self, request: PipeRequest) -> RequestId {
        let id = self.next_request();
        let inner = self.inner.clone();
        let cancel = CancellationToken::new();
        inner.pipes.insert(id, cancel.clone());
        tokio::spawn(async move {
            // The command may send what it was given; HEXE would not see it.
            let _given = inner.planted.sending(&given(&request));
            let result = hexe_core::pipe::run(request, cancel)
                .await
                .map(Box::new)
                .map_err(|e| e.to_string());
            inner.pipes.remove(id);
            inner
                .ui
                .deliver(EngineNotice::Piped {
                    request: id,
                    result,
                })
                .await;
        });
        id
    }

    /// Cancels the running pipe-to-shell command `id` (it is killed and
    /// still answers, as cancelled).
    pub fn pipe_cancel(&self, id: RequestId) {
        self.inner.pipes.cancel(id);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::time::Duration;

    use hexe_core::pipe::{PipeExit, PipeOutput, PipeRequest};

    use crate::engine::{EngineNotice, RequestId};
    use crate::testkit::engine::RealEngine;

    async fn piped(rig: &mut RealEngine, id: RequestId) -> Result<Box<PipeOutput>, String> {
        let notice = rig
            .wait_for(
                "the piped reply",
                |n| matches!(n, EngineNotice::Piped { request, .. } if *request == id),
            )
            .await;
        match notice {
            EngineNotice::Piped { result, .. } => result,
            other => panic!("no reply: {other:?}"),
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_piped_command_answers_with_its_output() {
        let mut rig = RealEngine::start().await;
        let id = rig
            .engine
            .handle()
            .pipe(PipeRequest::new("tr a-z A-Z", b"abc".to_vec()));
        let out = piped(&mut rig, id).await.expect("ran");
        assert_eq!(out.stdout.bytes, b"ABC");
        assert!(out.exit.success());
        rig.shutdown(Duration::from_secs(3)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_cancelled_command_still_answers() {
        let mut rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        let id = handle.pipe(PipeRequest::new("sleep 30", Vec::new()));
        tokio::time::sleep(Duration::from_millis(200)).await;
        handle.pipe_cancel(id);
        let out = piped(&mut rig, id).await.expect("ran");
        assert_eq!(out.exit, PipeExit::Cancelled);
        rig.shutdown(Duration::from_secs(3)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_blank_command_answers_with_the_reason() {
        let mut rig = RealEngine::start().await;
        let id = rig.engine.handle().pipe(PipeRequest::new(" ", Vec::new()));
        assert_eq!(
            piped(&mut rig, id).await.err().as_deref(),
            Some("no command")
        );
        rig.shutdown(Duration::from_secs(3)).await;
    }
}
