//! Where secrets live: the [`SecretBackend`] trait, the OS keychain
//! ([`KeychainBackend`], through `keyring`), and an in-memory backend for
//! tests ([`MemoryBackend`], never used by the app).
//!
//! Every call blocks (D-Bus round trips, an unlock prompt); callers run
//! them on the blocking pool ([`super::CredStore`] does not, its callers
//! do).

use std::fmt;

use super::model::CredError;
use super::secret::Secret;

/// The keychain service name every hexe entry is filed under.
pub const KEYCHAIN_SERVICE: &str = "hexe";

/// How the "no session bus" reason starts (the UI shortens it to this).
pub const NO_SESSION_BUS: &str = "no D-Bus session bus";

/// The whole "no session bus" reason (Linux), with the remedy.
pub const NO_SESSION_BUS_HELP: &str = "no D-Bus session bus (headless, SSH or a bare tty?), \
     so no Secret Service; run hexe in a desktop session, or start it with \
     `dbus-run-session -- hexe` and a Secret Service (gnome-keyring or KeePassXC)";

/// A place to keep secrets by account name.
pub trait SecretBackend: Send + Sync + fmt::Debug {
    /// What it is, for the status line (`Secret Service`, `macOS Keychain`).
    fn name(&self) -> &'static str;
    /// Whether it can be used now; the error says why not.
    fn probe(&self) -> Result<(), CredError>;
    /// Stores `secret` under `account`, replacing any old one.
    fn set(&self, account: &str, secret: &Secret) -> Result<(), CredError>;
    /// The secret under `account` ([`CredError::Missing`] if none). May
    /// ask the user to unlock the keychain.
    fn get(&self, account: &str) -> Result<Secret, CredError>;
    /// Removes the secret under `account`; no secret is not an error.
    fn delete(&self, account: &str) -> Result<(), CredError>;
}

/// No keychain at all: every call says why.
#[derive(Debug, Clone)]
pub struct UnavailableBackend {
    reason: String,
}

impl UnavailableBackend {
    /// A backend that refuses with `reason`.
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
        }
    }
}

impl SecretBackend for UnavailableBackend {
    fn name(&self) -> &'static str {
        "none"
    }
    fn probe(&self) -> Result<(), CredError> {
        Err(CredError::Unavailable(self.reason.clone()))
    }
    fn set(&self, _: &str, _: &Secret) -> Result<(), CredError> {
        self.probe()
    }
    fn get(&self, _: &str) -> Result<Secret, CredError> {
        Err(CredError::Unavailable(self.reason.clone()))
    }
    fn delete(&self, _: &str) -> Result<(), CredError> {
        self.probe()
    }
}

/// The OS keychain: Secret Service (Linux, over zbus with an encrypted
/// session), Keychain (macOS), Credential Manager (Windows).
#[derive(Debug, Clone, Default)]
pub struct KeychainBackend;

impl KeychainBackend {
    /// The platform's keychain.
    pub fn new() -> Self {
        Self
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
mod os {
    use super::*;

    /// Plain words for a `keyring` error. Its messages never hold a secret
    /// (they describe the platform call).
    fn map(e: keyring::Error) -> CredError {
        match e {
            keyring::Error::NoEntry => CredError::Missing,
            keyring::Error::NoStorageAccess(why) => {
                let text = why.to_string();
                if text.to_ascii_lowercase().contains("lock")
                    || text.to_ascii_lowercase().contains("dismiss")
                {
                    CredError::Locked(text)
                } else {
                    CredError::Unavailable(text)
                }
            }
            keyring::Error::PlatformFailure(why) => {
                let text = why.to_string();
                let lower = text.to_ascii_lowercase();
                if lower.contains("dismiss") || lower.contains("locked") {
                    CredError::Locked(text)
                } else if lower.contains("dbus")
                    || lower.contains("d-bus")
                    || lower.contains("serviceunknown")
                    || lower.contains("connect")
                    || lower.contains("address")
                {
                    CredError::Unavailable(text)
                } else {
                    CredError::Backend(text)
                }
            }
            keyring::Error::BadEncoding(_) => {
                CredError::Backend("the stored secret is not UTF-8".into())
            }
            other => CredError::Backend(other.to_string()),
        }
    }

    fn entry(account: &str) -> Result<keyring::Entry, CredError> {
        keyring::Entry::new(KEYCHAIN_SERVICE, account).map_err(map)
    }

    /// Linux: without a session bus there is no Secret Service to talk
    /// to; say so before zbus tries.
    #[cfg(target_os = "linux")]
    fn precheck() -> Result<(), CredError> {
        let addr = std::env::var_os("DBUS_SESSION_BUS_ADDRESS").filter(|v| !v.is_empty());
        let runtime_bus = std::env::var_os("XDG_RUNTIME_DIR")
            .map(|d| std::path::Path::new(&d).join("bus"))
            .is_some_and(|p| p.exists());
        if addr.is_none() && !runtime_bus {
            return Err(CredError::Unavailable(NO_SESSION_BUS_HELP.into()));
        }
        Ok(())
    }

    #[cfg(not(target_os = "linux"))]
    fn precheck() -> Result<(), CredError> {
        Ok(())
    }

    impl SecretBackend for KeychainBackend {
        fn name(&self) -> &'static str {
            if cfg!(target_os = "macos") {
                "macOS Keychain"
            } else if cfg!(windows) {
                "Windows Credential Manager"
            } else {
                "Secret Service"
            }
        }

        fn probe(&self) -> Result<(), CredError> {
            precheck()?;
            // A lookup of an entry that does not exist: reaches the
            // service without unlocking anything.
            match entry("probe")?.get_password() {
                Ok(_) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(keyring::Error::Ambiguous(_)) => Ok(()),
                Err(e) => match map(e) {
                    CredError::Backend(why) => Err(CredError::Unavailable(why)),
                    other => Err(other),
                },
            }
        }

        fn set(&self, account: &str, secret: &Secret) -> Result<(), CredError> {
            precheck()?;
            entry(account)?.set_password(secret.expose()).map_err(map)
        }

        fn get(&self, account: &str) -> Result<Secret, CredError> {
            precheck()?;
            let value = zeroize::Zeroizing::new(entry(account)?.get_password().map_err(map)?);
            Ok(Secret::new(value.as_str()))
        }

        fn delete(&self, account: &str) -> Result<(), CredError> {
            precheck()?;
            match entry(account)?.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(e) => Err(map(e)),
            }
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
impl SecretBackend for KeychainBackend {
    fn name(&self) -> &'static str {
        "none"
    }
    fn probe(&self) -> Result<(), CredError> {
        Err(CredError::Unavailable(
            "no supported keychain on this platform".into(),
        ))
    }
    fn set(&self, _: &str, _: &Secret) -> Result<(), CredError> {
        self.probe()
    }
    fn get(&self, _: &str) -> Result<Secret, CredError> {
        Err(CredError::Unavailable(
            "no supported keychain on this platform".into(),
        ))
    }
    fn delete(&self, _: &str) -> Result<(), CredError> {
        self.probe()
    }
}

/// An in-memory keychain for tests (never the user's keychain, never
/// chosen by the app: the engine uses [`KeychainBackend`]). It can
/// be switched to fail like a locked or missing keychain.
#[derive(Debug, Default)]
pub struct MemoryBackend {
    entries: std::sync::Mutex<std::collections::BTreeMap<String, Secret>>,
    fail: std::sync::Mutex<Option<CredError>>,
}

impl MemoryBackend {
    /// An empty one.
    pub fn new() -> Self {
        Self::default()
    }

    /// From now on every call fails with `error` (`None`: works again).
    pub fn fail_with(&self, error: Option<CredError>) {
        *self
            .fail
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = error;
    }

    /// The accounts with a secret.
    pub fn accounts(&self) -> Vec<String> {
        self.entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .keys()
            .cloned()
            .collect()
    }

    fn check(&self) -> Result<(), CredError> {
        match self
            .fail
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
        {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

impl SecretBackend for MemoryBackend {
    fn name(&self) -> &'static str {
        "memory (tests)"
    }
    fn probe(&self) -> Result<(), CredError> {
        self.check()
    }
    fn set(&self, account: &str, secret: &Secret) -> Result<(), CredError> {
        self.check()?;
        self.entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(account.to_owned(), secret.clone());
        Ok(())
    }
    fn get(&self, account: &str) -> Result<Secret, CredError> {
        self.check()?;
        self.entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(account)
            .cloned()
            .ok_or(CredError::Missing)
    }
    fn delete(&self, account: &str) -> Result<(), CredError> {
        self.check()?;
        self.entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(account);
        Ok(())
    }
}
