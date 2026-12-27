//! What Oracle links answer (K10): the UI's access to the project's
//! [`ResponseBook`](hexe_core::oast::responses::ResponseBook), and the task
//! that tells it of every change.

use hexe_core::oast::responses::{LinkResponse, Opened, ResponsesView};
use hexe_core::oast::{OastStore, PayloadId};

use super::{EngineHandle, EngineNotice, NoticeTx};

/// Why a response was not set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResponseRefused {
    /// It was changed since the user opened it.
    Changed,
    /// Oracle does not run.
    NotRunning,
}

impl EngineHandle {
    /// The response of payload `id`'s link as the form opens it. From
    /// memory: no I/O.
    pub fn oast_response(&self, id: &PayloadId) -> Opened {
        self.inner
            .oast
            .store()
            .map(|store| store.responses().open(id))
            .unwrap_or_default()
    }

    /// Has payload `id`'s link answer `response` (`None`: the default one).
    /// It is kept in the project and sent in the background; how that goes
    /// arrives as [`EngineNotice::OastResponses`]. `seen` is the state the
    /// user looked at. Returns the new one.
    pub fn oast_set_response(
        &self,
        id: &PayloadId,
        response: Option<LinkResponse>,
        seen: u64,
    ) -> Result<u64, ResponseRefused> {
        self.inner
            .oast
            .handle()
            .ok_or(ResponseRefused::NotRunning)?
            .set_response(id, response, seen)
            .map_err(|_| ResponseRefused::Changed)
    }

    /// Ends the conflict over payload `id`'s link with the server's
    /// response.
    pub fn oast_take_servers_response(&self, id: &PayloadId) {
        if let Some(handle) = self.inner.oast.handle() {
            handle.take_servers_response(id);
        }
    }

    /// Has the links' responses compared with the server's now.
    pub fn oast_check_responses(&self) {
        if let Some(handle) = self.inner.oast.handle() {
            handle.check_responses();
        }
    }
}

/// Tells the UI what `store`'s links answer, now and after every change,
/// for as long as the store is open. A UI that is behind gets the newest
/// state only.
pub(super) fn follow(store: &OastStore, ui: NoticeTx) {
    let mut views = store.responses().watch();
    tokio::spawn(async move {
        if *views.borrow_and_update().as_ref() != ResponsesView::default() {
            views.mark_changed();
        }
        while views.changed().await.is_ok() {
            let view = views.borrow_and_update().clone();
            if !ui.deliver(EngineNotice::OastResponses(view)).await {
                break;
            }
        }
    });
}
