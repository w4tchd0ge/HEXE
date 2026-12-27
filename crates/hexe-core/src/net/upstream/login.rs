//! Whether a proxy takes a login. Each wrong one can lock the user's
//! account at the proxy, so all of HEXE sends one that is not proven yet
//! once at a time, and a refused one not again until the user says so.

use std::sync::Arc;

use tokio::sync::watch;

use super::ProxyFailure;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// Not sent yet, or without an answer.
    Unproven,
    /// One connection is trying it; the others wait for the answer.
    Trying,
    Accepted,
    Refused,
}

/// What is known about one password at one proxy, shared by every
/// connection that would send it. Holds no secret.
#[derive(Debug, Clone)]
pub(crate) struct Login(Arc<watch::Sender<State>>);

impl Default for Login {
    fn default() -> Self {
        Self(Arc::new(watch::channel(State::Unproven).0))
    }
}

impl Login {
    /// Waits until the login may be sent: at once when it was accepted
    /// before, as the only one trying it (`Some`) when not. Fails when it
    /// was refused. The caller bounds the time.
    pub(super) async fn admit(&self) -> Result<Option<Trial>, ProxyFailure> {
        let mut state = self.0.subscribe();
        loop {
            if self.replace(State::Unproven, State::Trying) {
                return Ok(Some(Trial(self.clone())));
            }
            let now = *state.borrow_and_update();
            match now {
                State::Accepted => return Ok(None),
                State::Refused => return Err(ProxyFailure::LoginRefused),
                State::Unproven => {}
                State::Trying => {
                    // `self` holds the sender, so this cannot fail.
                    if state.changed().await.is_err() {
                        return Err(ProxyFailure::Closed);
                    }
                }
            }
        }
    }

    pub(super) fn is_accepted(&self) -> bool {
        *self.0.borrow() == State::Accepted
    }

    pub(super) fn is_refused(&self) -> bool {
        *self.0.borrow() == State::Refused
    }

    /// The proxy did not take it.
    pub(super) fn refuse(&self) {
        self.0.send_replace(State::Refused);
    }

    /// The user wants a refused one tried once more.
    pub(super) fn allow_again(&self) {
        self.replace(State::Refused, State::Unproven);
    }

    /// Moves on from `old` to `new`; false if it is not at `old`.
    fn replace(&self, old: State, new: State) -> bool {
        self.0.send_if_modified(|s| {
            let at_old = *s == old;
            if at_old {
                *s = new;
            }
            at_old
        })
    }
}

/// The one connection that tries a login. Dropped without an answer, the
/// next one tries.
#[derive(Debug)]
pub struct Trial(Login);

impl Trial {
    /// The proxy took the login.
    pub(crate) fn accept(self) {
        self.0 .0.send_replace(State::Accepted);
    }
}

impl Drop for Trial {
    fn drop(&mut self) {
        self.0.replace(State::Trying, State::Unproven);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now<T>(f: impl std::future::Future<Output = T>) -> Option<T> {
        use futures_util::FutureExt as _;
        f.now_or_never()
    }

    #[test]
    fn one_tries_and_the_others_wait_for_its_answer() {
        let login = Login::default();
        let trial = now(login.admit()).unwrap().unwrap().unwrap();
        assert!(now(login.admit()).is_none(), "waits");
        // No answer: the next one tries.
        drop(trial);
        let trial = now(login.admit()).unwrap().unwrap().unwrap();
        trial.accept();
        assert!(login.is_accepted());
        assert!(now(login.admit()).unwrap().unwrap().is_none());
        // Refused later: nobody sends it until the user says so.
        login.refuse();
        for _ in 0..2 {
            let refused = now(login.admit()).unwrap();
            assert_eq!(refused.unwrap_err(), ProxyFailure::LoginRefused);
        }
        login.allow_again();
        let trial = now(login.admit()).unwrap().unwrap().unwrap();
        login.refuse();
        drop(trial);
        assert!(login.is_refused(), "an ended trial forgets nothing");
    }
}
