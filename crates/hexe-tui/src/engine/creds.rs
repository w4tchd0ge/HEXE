//! Credentials (S6): the engine side of [`EngineHandle::creds`].
//!
//! The open project's [`CredStore`] (`<project>/credentials.toml`, secrets
//! in the OS keychain) is opened on first use, off the UI thread; every
//! call returns a [`RequestId`] at once and answers with one
//! [`EngineNotice::Creds`] carrying the list as it is now, the keychain's
//! status and what the call did. Keychain calls may block (D-Bus, an
//! unlock prompt): they run on the blocking pool under
//! [`KEYCHAIN_TIMEOUT`], so a stuck keychain answers `did not answer`
//! instead of hanging anything.
//!
//! Secrets cross into the engine once, in [`CredsApi::add`] /
//! [`CredsApi::update`] (moved, never cloned into a notice), and leave it
//! only into a job ([`CredsSlot::secret`], called by the actions submit).
//! Nothing here logs or returns one.

use std::sync::{Arc, RwLock};
use std::time::Duration;

use hexe_core::creds::{
    CredError, CredStore, CredentialDraft, CredentialId, CredentialRef, KeychainBackend, Secret,
    SecretBackend, UnavailableBackend,
};
use hexe_core::project::ProjectDir;

use super::notice::{EngineNotice, RequestId};
use super::EngineHandle;

/// Longest a keychain call may take (an unlock prompt waits for the user).
pub const KEYCHAIN_TIMEOUT: Duration = Duration::from_secs(60);
/// Longest the availability probe may take.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// Which keychain the engine uses.
#[derive(Clone, Default)]
pub enum KeychainChoice {
    /// The OS keychain (the app).
    Os,
    /// None: credentials are unavailable (tests, and the default).
    #[default]
    None,
    /// A given backend (tests and `HEXE_KEYCHAIN=memory`: `MemoryBackend`).
    Custom(Arc<dyn SecretBackend>),
}

impl std::fmt::Debug for KeychainChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Os => f.write_str("Os"),
            Self::None => f.write_str("None"),
            Self::Custom(b) => f.debug_tuple("Custom").field(b).finish(),
        }
    }
}

impl PartialEq for KeychainChoice {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Os, Self::Os) | (Self::None, Self::None) => true,
            (Self::Custom(a), Self::Custom(b)) => std::ptr::addr_eq(Arc::as_ptr(a), Arc::as_ptr(b)),
            _ => false,
        }
    }
}

impl Eq for KeychainChoice {}

/// `HEXE_KEYCHAIN=memory`: a session-only in-memory keychain, for trying
/// the Credentials view on a box without one (QA). Explicit, never a
/// fallback; secrets vanish at quit and the references then point at
/// nothing.
pub const KEYCHAIN_ENV: &str = "HEXE_KEYCHAIN";

impl KeychainChoice {
    /// The app's choice: the OS keychain, or the session-only memory one
    /// when [`KEYCHAIN_ENV`] says `memory`. Unit tests never get the OS
    /// keychain.
    pub fn for_app() -> Self {
        if cfg!(test) {
            return Self::None;
        }
        Self::from_env(
            std::env::var(KEYCHAIN_ENV).ok().as_deref(),
            cfg!(debug_assertions),
        )
    }

    /// [`Self::for_app`] for the value of [`KEYCHAIN_ENV`]. `memory` is a
    /// testing switch: honoured only in debug builds (`debug`); a release
    /// build refuses it (no keychain, with the reason) rather than keep
    /// secrets the user believes are stored. Any other value but `none`
    /// is the OS keychain.
    pub fn from_env(value: Option<&str>, debug: bool) -> Self {
        match value {
            Some("memory") if debug => {
                tracing::warn!(
                    "HEXE_KEYCHAIN=memory: credentials live in memory for this session only"
                );
                Self::Custom(Arc::new(hexe_core::creds::MemoryBackend::new()))
            }
            Some("memory") => {
                tracing::warn!("HEXE_KEYCHAIN=memory is a testing switch, ignored in release builds; credentials are off");
                Self::Custom(Arc::new(UnavailableBackend::new(
                    "HEXE_KEYCHAIN=memory is for testing only (debug builds); unset it to use the OS keychain",
                )))
            }
            Some("none") => Self::None,
            _ => Self::Os,
        }
    }

    pub(crate) fn backend(&self) -> Arc<dyn SecretBackend> {
        match self {
            Self::Os => Arc::new(KeychainBackend::new()),
            Self::None => Arc::new(UnavailableBackend::new(
                "no keychain is configured for this session",
            )),
            Self::Custom(b) => Arc::clone(b),
        }
    }
}

/// The keychain as the UI shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CredStatus {
    /// Usable; its name (`Secret Service`).
    Ready(&'static str),
    /// Not usable, and why (plain words).
    Unavailable(String),
}

impl CredStatus {
    /// The reason, when unavailable.
    pub fn unavailable(&self) -> Option<&str> {
        match self {
            Self::Unavailable(why) => Some(why),
            Self::Ready(_) => None,
        }
    }

    /// What kind of unavailable, for the view's copy (UX §16.1 fix-now 2).
    pub fn unavailability(&self) -> Option<Unavailability> {
        let why = self.unavailable()?;
        Some(if why.contains(hexe_core::creds::NO_SESSION_BUS) {
            Unavailability::NoSessionBus
        } else if why.contains("did not answer") || why.contains("locked") {
            Unavailability::Locked
        } else if why.contains("org.freedesktop.secrets") || why.contains("ServiceUnknown") {
            // QA-2362: a session bus without a Secret Service provider.
            Unavailability::NoSecretService
        } else {
            Unavailability::Other
        })
    }
}

/// Why the keychain cannot be used, as the Credentials view words it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unavailability {
    /// No D-Bus session bus (headless, SSH, a bare tty).
    NoSessionBus,
    /// Locked (unlock dismissed) or not answering in time.
    Locked,
    /// A session bus, but nothing provides the Secret Service on it (no
    /// gnome-keyring, KeePassXC or KWallet running, QA-2362).
    NoSecretService,
    /// Anything else; the reason says what.
    Other,
}

/// The status reason of a keychain that did not answer in time.
pub const NOT_ANSWERING: &str = "the keychain did not answer (locked?)";
/// The status reason of a locked keychain whose unlock was dismissed.
pub const LOCKED: &str = "the keychain is locked (unlock was dismissed)";

/// What a credentials call did (besides the list it carries).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CredsDone {
    /// [`CredsApi::list`].
    Listed,
    /// [`CredsApi::add`].
    Added(CredentialRef),
    /// [`CredsApi::update`].
    Updated(CredentialRef),
    /// [`CredsApi::delete`]: its label; `keychain` says why its keychain
    /// entry stayed behind, if it did.
    Deleted {
        /// The label.
        label: String,
        /// Why the keychain entry could not be removed.
        keychain: Option<String>,
    },
    /// [`CredsApi::test_unlock`]: the secret was read (and dropped).
    Unlocked {
        /// The label.
        label: String,
    },
}

/// A credentials reply: the list now, the keychain's status, what was done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredsReply {
    /// Every credential reference of the project.
    pub refs: Vec<CredentialRef>,
    /// Whether the keychain can be used.
    pub status: CredStatus,
    /// What the call did.
    pub done: CredsDone,
}

/// The engine's credential state.
#[derive(Debug)]
pub(super) struct CredsSlot {
    project: Option<ProjectDir>,
    keychain: KeychainChoice,
    /// The store, opened on first use (`None` inside: no project).
    store: tokio::sync::Mutex<Option<Option<CredStore>>>,
    /// The last list and status, for [`PrepareEnv`] (S3 prepares are
    /// synchronous).
    snapshot: RwLock<Option<(Arc<Vec<CredentialRef>>, CredStatus)>>,
    /// Signalled whenever the snapshot is recorded (EG2: the entity-graph
    /// world mirrors the credential list).
    changed: Arc<tokio::sync::Notify>,
}

impl CredsSlot {
    /// The slot for the project in `project` with `keychain`.
    pub(super) fn new(project: Option<ProjectDir>, keychain: KeychainChoice) -> Self {
        Self {
            project,
            keychain,
            store: tokio::sync::Mutex::new(None),
            snapshot: RwLock::new(None),
            changed: Arc::default(),
        }
    }

    /// Resolves (for one waiter) after the snapshot was recorded.
    pub(super) fn changed(&self) -> Arc<tokio::sync::Notify> {
        Arc::clone(&self.changed)
    }

    /// Opens the store the first time (blocking pool); `ui` hears about
    /// a credential list that had to be moved aside.
    async fn store(&self) -> tokio::sync::MutexGuard<'_, Option<Option<CredStore>>> {
        let mut guard = self.store.lock().await;
        if guard.is_none() {
            let opened = match self.project.clone() {
                None => None,
                Some(dir) => {
                    let backend = self.keychain.backend();
                    let made = tokio::task::spawn_blocking(move || {
                        let key = hexe_core::project::read_id(&dir)
                            .map(|id| id.to_string())
                            .unwrap_or_else(|e| {
                                tracing::warn!(error = %e, "no project id for the keychain; using the directory name");
                                dir.path()
                                    .file_name()
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or_else(|| "default".to_owned())
                            });
                        CredStore::open_or_quarantine(dir.credentials_file(), key, backend)
                    })
                    .await;
                    match made {
                        Ok((store, note)) => {
                            if let Some(n) = note {
                                tracing::warn!(note = %n, "credential list unreadable");
                            }
                            Some(store)
                        }
                        Err(e) => {
                            tracing::warn!(error = %e, "cannot open the credential list");
                            None
                        }
                    }
                }
            };
            *guard = Some(opened);
        }
        guard
    }

    /// The list and status as last seen (empty and "not checked yet"
    /// before the first call).
    pub(super) fn snapshot(&self) -> (Arc<Vec<CredentialRef>>, CredStatus) {
        self.snapshot
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
            .unwrap_or_else(|| {
                (
                    Arc::new(Vec::new()),
                    CredStatus::Unavailable("not checked yet · open Target › Credentials".into()),
                )
            })
    }

    /// Makes sure a snapshot exists (opens and probes once).
    pub(super) async fn ensure_snapshot(&self) {
        if self
            .snapshot
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some()
        {
            return;
        }
        let _ = self
            .run_within(PROBE_TIMEOUT, |_| Ok(CredsDone::Listed))
            .await;
    }

    /// Runs `f` on the store on the blocking pool (bounded), then probes
    /// the keychain and records the snapshot. The probe result is the
    /// status; `f`'s error is the call's error.
    async fn run<F>(&self, f: F) -> Result<CredsReply, String>
    where
        F: FnOnce(&mut CredStore) -> Result<CredsDone, CredError> + Send + 'static,
    {
        harden();
        self.run_within(KEYCHAIN_TIMEOUT, f).await
    }

    /// [`Self::run`] bounded by `bound`.
    async fn run_within<F>(&self, bound: Duration, f: F) -> Result<CredsReply, String>
    where
        F: FnOnce(&mut CredStore) -> Result<CredsDone, CredError> + Send + 'static,
    {
        let mut guard = self.store().await;
        let Some(Some(store)) = guard.as_mut() else {
            let status = CredStatus::Unavailable("no project is open".into());
            self.record(Vec::new(), status.clone());
            return Err("Credentials need an open project".into());
        };
        let mut work = store.clone();
        let task = tokio::task::spawn_blocking(move || {
            let done = f(&mut work);
            let status = match work.probe() {
                Ok(()) => CredStatus::Ready(work.backend_name()),
                // The reason alone: the UI says "keychain unavailable" itself.
                Err(CredError::Unavailable(why)) => CredStatus::Unavailable(why),
                Err(e) => CredStatus::Unavailable(plain(&e)),
            };
            (work, done, status)
        });
        let (work, done, status) = match tokio::time::timeout(bound, task).await {
            Ok(Ok(v)) => v,
            Ok(Err(e)) => return Err(format!("Credential store failed: {e}")),
            Err(_) => {
                let status = CredStatus::Unavailable(NOT_ANSWERING.into());
                self.record(store.list().to_vec(), status);
                return Err("The keychain did not answer · unlock it and try again".into());
            }
        };
        *store = work;
        self.record(store.list().to_vec(), status.clone());
        let done = done.map_err(|e| plain(&e))?;
        Ok(CredsReply {
            refs: store.list().to_vec(),
            status,
            done,
        })
    }

    fn record(&self, refs: Vec<CredentialRef>, status: CredStatus) {
        *self
            .snapshot
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((Arc::new(refs), status));
        self.changed.notify_one();
    }

    /// Credential `id`'s secret for a job (blocking pool, bounded).
    pub(super) async fn secret(&self, id: CredentialId) -> Result<Secret, String> {
        harden();
        let guard = self.store().await;
        let Some(Some(store)) = guard.as_ref() else {
            return Err("Credentials need an open project".into());
        };
        let store = store.clone();
        drop(guard);
        let task = tokio::task::spawn_blocking(move || store.secret(id));
        match tokio::time::timeout(KEYCHAIN_TIMEOUT, task).await {
            Ok(Ok(Ok(s))) => Ok(s),
            Ok(Ok(Err(e))) => Err(format!("Cannot read the credential · {}", plain(&e))),
            Ok(Err(e)) => Err(format!("Cannot read the credential · {e}")),
            Err(_) => Err("The keychain did not answer · unlock it and try again".into()),
        }
    }
}

/// Before the first secret can enter the process: no core dumps, no
/// same-user ptrace ([`hexe_core::creds::forbid_core_dumps`]). Once per
/// process; not in unit tests (the test binary stays debuggable).
fn harden() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    if cfg!(test) {
        return;
    }
    ONCE.call_once(|| {
        if hexe_core::creds::forbid_core_dumps() {
            tracing::info!("credentials in use: core dumps are off for this session");
        }
    });
}

/// A store error in plain words for a toast or the status line.
pub fn plain(e: &CredError) -> String {
    match e {
        CredError::Unavailable(why) => format!("keychain unavailable: {why}"),
        CredError::Locked(_) => LOCKED.into(),
        CredError::Missing => "the keychain has no secret for it · edit it to store one".into(),
        other => other.to_string(),
    }
}

/// Request-id access to the project's credentials ([`EngineHandle::creds`]).
#[derive(Debug, Clone, Copy)]
pub struct CredsApi<'a> {
    handle: &'a EngineHandle,
}

impl<'a> CredsApi<'a> {
    pub(super) fn new(handle: &'a EngineHandle) -> Self {
        Self { handle }
    }

    fn spawn<F>(&self, f: F) -> RequestId
    where
        F: FnOnce(&mut CredStore) -> Result<CredsDone, CredError> + Send + 'static,
    {
        let request = self.handle.next_request();
        let handle = self.handle.clone();
        tokio::spawn(async move {
            let result = handle.inner.creds.run(f).await;
            if result.is_ok() {
                // Run rows list the credentials: ask again.
                tracing::debug!("credential list changed");
            }
            handle
                .inner
                .ui
                .deliver(EngineNotice::Creds { request, result })
                .await;
        });
        request
    }

    /// The list and the keychain's status.
    pub fn list(&self) -> RequestId {
        self.spawn(|_| Ok(CredsDone::Listed))
    }

    /// Adds a credential; `secret` goes to the keychain.
    pub fn add(&self, draft: CredentialDraft, secret: Secret) -> RequestId {
        self.spawn(move |s| s.add(&draft, &secret).map(CredsDone::Added))
    }

    /// Edits credential `id`; `secret` (if any) replaces the stored one.
    pub fn update(
        &self,
        id: CredentialId,
        draft: CredentialDraft,
        secret: Option<Secret>,
    ) -> RequestId {
        self.spawn(move |s| {
            s.update(id, &draft, secret.as_ref())
                .map(CredsDone::Updated)
        })
    }

    /// Deletes credential `id` and its keychain entry.
    pub fn delete(&self, id: CredentialId) -> RequestId {
        self.spawn(move |s| {
            s.delete(id).map(|d| CredsDone::Deleted {
                label: d.credential.label,
                keychain: d.keychain.err().map(|e| plain(&e)),
            })
        })
    }

    /// Reads credential `id`'s secret from the keychain and drops it
    /// (the keychain may ask to be unlocked).
    pub fn test_unlock(&self, id: CredentialId) -> RequestId {
        self.spawn(move |s| {
            let label = s.get(id).map(|r| r.label.clone()).unwrap_or_default();
            s.test_unlock(id).map(|()| CredsDone::Unlocked { label })
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn errors_are_plain_and_choices_compare() {
        assert!(plain(&CredError::Locked("x".into())).contains("locked"));
        assert!(plain(&CredError::Unavailable("no bus".into())).contains("no bus"));
        assert_eq!(KeychainChoice::default(), KeychainChoice::None);
        let m: Arc<dyn SecretBackend> = Arc::new(hexe_core::creds::MemoryBackend::new());
        assert_eq!(KeychainChoice::Custom(m.clone()), KeychainChoice::Custom(m));
        assert_ne!(KeychainChoice::Os, KeychainChoice::None);
    }

    /// QA S6: `HEXE_KEYCHAIN=memory` is a debug-build testing switch; a
    /// release build never keeps secrets in a session-only memory store.
    #[test]
    fn memory_keychain_is_debug_only() {
        let name = |c: KeychainChoice| c.backend().name();
        assert_eq!(
            name(KeychainChoice::from_env(Some("memory"), true)),
            "memory (tests)"
        );
        let release = KeychainChoice::from_env(Some("memory"), false).backend();
        assert_eq!(release.name(), "none");
        assert!(release
            .probe()
            .unwrap_err()
            .to_string()
            .contains("testing only"));
        assert_eq!(
            KeychainChoice::from_env(Some("none"), true),
            KeychainChoice::None
        );
        assert_eq!(KeychainChoice::from_env(None, false), KeychainChoice::Os);
        assert_eq!(
            KeychainChoice::from_env(Some("Memory"), true),
            KeychainChoice::Os
        );
        // Unit tests never reach the OS keychain.
        assert_eq!(KeychainChoice::for_app(), KeychainChoice::None);
    }
}
