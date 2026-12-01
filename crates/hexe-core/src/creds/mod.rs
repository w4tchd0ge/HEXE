//! Credential store (S6): secrets in the OS keychain, references in the
//! project.
//!
//! # What lives where
//!
//! - **Secrets** (passwords, NTLM hashes, tokens, key passphrases) live
//!   only in the OS keychain ([`KeychainBackend`] through `keyring`:
//!   Secret Service over zbus with an encrypted session on Linux,
//!   Keychain on macOS, Credential Manager on Windows), filed under
//!   service [`KEYCHAIN_SERVICE`], account `<project id>/<credential id>`.
//!   In memory a secret is a [`Secret`]: wiped on drop, `Debug` shows
//!   nothing, no `Display`/`Serialize`.
//! - **References** ([`CredentialRef`]: id, label, kind, user name,
//!   domain, key file path, host hints) live in
//!   `<project>/credentials.toml` (0600, atomic writes, [`CredStore`]).
//!   Never in SQLite, `config.toml`, logs or `Debug` output.
//!
//! # No keychain
//!
//! On a headless box (no D-Bus session bus, no Secret Service) the store
//! is **unavailable** with the reason ([`SecretBackend::probe`]): actions
//! that need a credential are disabled and the Credentials view says why.
//! There is no plaintext fallback and no encrypted-file fallback (cut in
//! S6: a sound one needs a passphrase prompt, a KDF and a file format of
//! its own; see `docs/design/target-overhaul.md` §6).
//!
//! # Handing secrets to tools
//!
//! An action's template uses `{creds.user}`, `{creds.domain}` (plain
//! argv values), `{creds.file}` (the path of a 0600 file in the job's
//! private 0700 directory holding the secret, deleted when the process
//! exits and wiped by [`wipe_live_files`] from the panic hook and at
//! quit; a stale job directory left by a killed hexe is swept at the next
//! start) or the action's `secret_env` (one per-child environment
//! variable). `{creds.password}` puts the secret itself in argv, which
//! other local users can read in `/proc/<pid>/cmdline`: only for actions
//! that set `secret_in_argv = true`, with a warning in every run dialog
//! (never "don't ask again"). Stored argv and display commands show
//! `«cred:<label>»`; output lines, raw output, results and errors are
//! scrubbed of the secret and its common encodings ([`scrub_list`]).
//!
//! # Coven
//!
//! Credentials are never part of a Coven sync. CO3/CO5 must take them
//! only through [`CredStore::coven_references`]`(include)`, which returns
//! nothing unless the user explicitly included credentials, and then
//! only [`CovenCredentialRef`]s (no secret, no local key file path).

mod backend;
mod deliver;
mod model;
mod secret;
mod store;

pub use backend::MemoryBackend;
pub use backend::{
    KeychainBackend, SecretBackend, UnavailableBackend, KEYCHAIN_SERVICE, NO_SESSION_BUS,
    NO_SESSION_BUS_HELP,
};
pub use deliver::{
    is_live_file, live_files, remove_file, scrub_list, wipe_live_files, write_bytes_file,
    write_file, FILE_MARKER, FILE_PREFIX, SECRET_MARKER,
};
pub use model::{
    CovenCredentialRef, CredError, CredKind, CredentialDraft, CredentialId, CredentialRef,
    MAX_LABEL,
};
pub use secret::{Secret, MAX_SECRET};
pub use store::{CredStore, Deleted, CREDS_FILE, FORMAT, MAX_CREDENTIALS};

/// Makes this process non-dumpable (Linux `PR_SET_DUMPABLE` 0, through
/// rustix, no `unsafe` here): no core dump can carry a secret held in
/// memory, and other processes of the same user can no longer ptrace it
/// or read its `/proc/<pid>/{mem,environ}`. Children are unaffected
/// (`execve` resets the flag). Called by the engine before the first
/// secret enters the process; idempotent. Returns whether it took
/// effect (always `false` off Linux).
pub fn forbid_core_dumps() -> bool {
    #[cfg(target_os = "linux")]
    {
        use rustix::process::{set_dumpable_behavior, DumpableBehavior};
        match set_dumpable_behavior(DumpableBehavior::NotDumpable) {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!(error = %e, "could not turn core dumps off");
                false
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}
