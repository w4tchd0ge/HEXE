//! The upstream proxy setting in the running engine
//! (`docs/ux/upstream-proxy.md`): `[upstream_proxy]` applied at once, the
//! proxies' passwords read from and written to the OS keychain off the UI
//! thread, and the test that talks to the proxies only.
//!
//! The example project never uses a proxy: its clients get a handle that
//! stays off ([`super::client_config_for`]), and nothing here changes it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex as StdMutex, PoisonError};
use std::time::Duration;

use hexe_core::creds::{CredError, Secret};
use hexe_core::net::upstream::{ProxyAddr, ProxyKind, UpstreamConfig};
use hexe_core::net::Upstream;

use super::{EngineHandle, EngineNotice, Inner, RequestId};

/// How long the test waits for one proxy.
const TEST_TIMEOUT: Duration = Duration::from_secs(5);

/// Why a password could not be read, by keychain account.
pub(super) type Reasons = StdMutex<HashMap<String, String>>;

/// A proxy with a user name, as Settings lists it. Never the password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasswordView {
    /// The proxy.
    pub proxy: Arc<ProxyAddr>,
    /// The password is known; `None`: the keychain is still being asked.
    pub set: Option<bool>,
    /// Why it could not be read, if the keychain failed.
    pub problem: Option<String>,
}

/// What the test found out about one proxy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestLine {
    /// It can be used, as far as the test can tell.
    pub ok: bool,
    /// The proxy and the result in words.
    pub text: String,
}

/// What changed ([`EngineNotice::Upstream`]). Holds no secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpstreamNotice {
    /// The setting, or what is known about a password.
    Changed,
    /// A password was saved (`set`) or removed, or why not.
    PasswordSaved {
        /// The [`EngineHandle::upstream_set_password`] call.
        request: RequestId,
        /// Saved, else removed.
        set: bool,
        /// Done, or why not.
        result: Result<(), String>,
    },
    /// The test is done, one line per proxy.
    Tested(Vec<TestLine>),
}

fn reason(e: &CredError) -> String {
    match e {
        CredError::Unavailable(why) => why.clone(),
        other => other.to_string(),
    }
}

/// A keychain call off the UI thread, bounded.
async fn keychain<T: Send + 'static>(
    limit: Duration,
    call: impl FnOnce() -> Result<T, CredError> + Send + 'static,
) -> Result<T, CredError> {
    match tokio::time::timeout(limit, tokio::task::spawn_blocking(call)).await {
        Ok(Ok(r)) => r,
        Ok(Err(_)) => Err(CredError::Unavailable("the keychain call failed".into())),
        Err(_) => Err(CredError::Unavailable(super::creds::NOT_ANSWERING.into())),
    }
}

/// Reads every password not known yet.
pub(super) fn load_passwords(inner: &Arc<Inner>) {
    let up = &inner.options.upstream;
    for (proxy, _) in up.passwords().into_iter().filter(|(_, s)| s.is_none()) {
        let inner = inner.clone();
        tokio::spawn(async move {
            let backend = inner.options.keychain.backend();
            // Only a proxy with a user name has a password to ask for.
            let Some(account) = proxy.account() else {
                return;
            };
            let asked = account.clone();
            let found = keychain(super::creds::KEYCHAIN_TIMEOUT, move || backend.get(&asked)).await;
            let problem = match &found {
                Ok(_) | Err(CredError::Missing | CredError::NotFound) => None,
                Err(e) => Some(reason(e)),
            };
            set_reason(&inner, account, problem);
            inner.options.upstream.password_loaded(&proxy, found.ok());
            changed(&inner).await;
        });
    }
}

fn set_reason(inner: &Inner, account: String, problem: Option<String>) {
    let mut g = inner
        .upstream_reasons
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    match problem {
        Some(p) => drop(g.insert(account, p)),
        None => drop(g.remove(&account)),
    }
}

async fn changed(inner: &Inner) {
    inner
        .ui
        .deliver(EngineNotice::Upstream(UpstreamNotice::Changed))
        .await;
}

impl EngineHandle {
    /// The setting the engine's clients read (off in the example project).
    pub fn upstream(&self) -> &Upstream {
        &self.inner.options.upstream
    }

    /// Hot-reloads `[upstream_proxy]`: new connections use it at once, kept
    /// ones are not used again.
    pub fn upstream_configure(&self, config: UpstreamConfig) {
        if self.inner.example.is_some() || *self.upstream().config() == config {
            return;
        }
        self.upstream().set_config(config);
        load_passwords(&self.inner);
        let inner = self.inner.clone();
        tokio::spawn(async move { changed(&inner).await });
    }

    /// The proxies that have a user name, and what is known about their
    /// passwords.
    pub fn upstream_passwords(&self) -> Vec<PasswordView> {
        let reasons = self
            .inner
            .upstream_reasons
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        self.upstream()
            .passwords()
            .into_iter()
            .map(|(proxy, set)| PasswordView {
                problem: proxy
                    .account()
                    .and_then(|a| reasons.get(&a))
                    .filter(|_| set == Some(false))
                    .cloned(),
                proxy,
                set,
            })
            .collect()
    }

    /// Saves (`Some`) or removes (`None`) the password of `proxy` in the
    /// keychain and uses it from then on; answered by
    /// [`UpstreamNotice::PasswordSaved`].
    pub fn upstream_set_password(&self, proxy: &ProxyAddr, password: Option<Secret>) -> RequestId {
        let request = self.next_request();
        let (inner, proxy) = (self.inner.clone(), proxy.clone());
        tokio::spawn(async move {
            let backend = inner.options.keychain.backend();
            let Some(account) = proxy.account() else {
                return;
            };
            let set = password.is_some();
            let (a, p) = (account.clone(), password.clone());
            let saved = keychain(super::creds::KEYCHAIN_TIMEOUT, move || match p {
                Some(p) => backend.set(&a, &p),
                None => backend.delete(&a),
            })
            .await;
            let result = match saved {
                Ok(()) => Ok(()),
                Err(CredError::Missing | CredError::NotFound) if !set => Ok(()),
                Err(e) => Err(reason(&e)),
            };
            if result.is_ok() {
                set_reason(&inner, account, None);
                inner.options.upstream.set_password(&proxy, password);
            }
            inner
                .ui
                .deliver(EngineNotice::Upstream(UpstreamNotice::PasswordSaved {
                    request,
                    set,
                    result,
                }))
                .await;
        });
        request
    }

    /// Connects to every configured proxy, and to nothing else; answered by
    /// [`UpstreamNotice::Tested`]. False: there is none to test.
    pub fn upstream_test(&self) -> bool {
        let proxies = self.upstream().config().proxies();
        if proxies.is_empty() {
            return false;
        }
        let inner = self.inner.clone();
        tokio::spawn(async move {
            let up = &inner.options.upstream;
            let mut lines = Vec::with_capacity(proxies.len());
            for p in proxies {
                let line = match up.test(&p, TEST_TIMEOUT).await {
                    Ok(login) => TestLine {
                        ok: true,
                        text: format!("{} · {}", p.label(), good(&p, login)),
                    },
                    Err(e) => TestLine {
                        ok: false,
                        text: e.to_string(),
                    },
                };
                // One address with and without a user name can say the same.
                if !lines.contains(&line) {
                    lines.push(line);
                }
            }
            inner
                .ui
                .deliver(EngineNotice::Upstream(UpstreamNotice::Tested(lines)))
                .await;
        });
        true
    }
}

/// What a passed test says, and does not say.
fn good(p: &ProxyAddr, login: bool) -> &'static str {
    match (p.kind, login) {
        (_, true) => "answers, login accepted",
        (ProxyKind::Socks5, false) => "answers, no login needed",
        (ProxyKind::Http, false) if p.user.is_some() => {
            "accepts connections; its login is checked with the first request"
        }
        (ProxyKind::Http, false) => "accepts connections",
    }
}

#[cfg(test)]
#[path = "upstream_tests.rs"]
mod tests;
