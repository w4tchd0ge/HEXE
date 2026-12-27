//! Tells an observer when a request starts to go out and when its send is
//! over. The history learns of most sends only at their end; who has to know
//! which requests are on their way (the Signals view, `docs/ux/signals.md`
//! §4) watches here. Nothing about the send changes.

use std::any::Any;
use std::fmt;
use std::sync::Arc;

/// Watches the sends of every client that has it in its
/// [`ClientConfig`](super::ClientConfig).
pub trait SendObserver: Send + Sync {
    /// `request` starts to go out now. What is returned is dropped when the
    /// send is over, however it ends (answered, failed, cancelled). Must be
    /// quick: it runs on the task that sends.
    fn sending(&self, request: &[u8]) -> Option<Arc<dyn Any + Send + Sync>>;

    /// The request of `sent`, what [`Self::sending`] returned, was answered
    /// with a 407 on a connection where the upstream proxy and the target
    /// share the answers: most likely the proxy refused it, but the target
    /// may have got it. Comes before the drop, and as quick.
    fn refused(&self, sent: &(dyn Any + Send + Sync)) {
        let _ = sent;
    }
}

/// The observer of a client's sends, if it has one. Compared by identity.
#[derive(Clone, Default)]
pub struct SendWatch(Option<Arc<dyn SendObserver>>);

/// A send under way; dropping it says that the send is over.
#[derive(Clone, Default)]
pub struct Sending(Option<(Arc<dyn SendObserver>, Arc<dyn Any + Send + Sync>)>);

impl SendWatch {
    /// Tells `observer` of every send.
    pub fn new(observer: Arc<dyn SendObserver>) -> Self {
        Self(Some(observer))
    }

    /// Whether anyone listens.
    pub(crate) fn listens(&self) -> bool {
        self.0.is_some()
    }

    /// `request` starts to go out now; keep the result until it is over.
    #[must_use]
    pub(crate) fn begin(&self, request: &[u8]) -> Sending {
        Sending(
            self.0
                .as_ref()
                .and_then(|o| Some((Arc::clone(o), o.sending(request)?))),
        )
    }
}

impl Sending {
    /// The upstream proxy, or the target, answered it with a 407.
    pub(crate) fn refused(&self) {
        if let Some((observer, sent)) = &self.0 {
            observer.refused(&**sent);
        }
    }
}

impl PartialEq for SendWatch {
    fn eq(&self, other: &Self) -> bool {
        let at = |w: &Self| w.0.as_ref().map(|o| Arc::as_ptr(o).cast::<()>());
        at(self) == at(other)
    }
}

impl Eq for SendWatch {}

impl fmt::Debug for SendWatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("SendWatch").field(&self.0.is_some()).finish()
    }
}

impl fmt::Debug for Sending {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Sending").field(&self.0.is_some()).finish()
    }
}
