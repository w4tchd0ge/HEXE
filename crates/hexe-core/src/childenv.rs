//! What every child HEXE spawns must not inherit (QA-1746): one helper for
//! every spawn path — tools and jobs, the external editor, the render
//! workers and Chromium hosts, the managed browser and its version probe,
//! tool version probes, a project-switch re-exec.
//!
//! - [`scrub_secrets`] removes HEXE's **secret** variables
//!   ([`SECRET_VARS`]: `HEXE_APPRENTICE_API_KEY`). HEXE reads the key once
//!   at start and removes it from its own environment before any thread
//!   exists (AP6 §7); this is the second layer, so a path that runs before
//!   that, or a variable a future change forgets, still cannot leak to a
//!   child. Used where HEXE runs **itself** again (the PDF render worker, a
//!   project-switch re-exec), which may need its other `HEXE_*` settings.
//! - [`scrub_own`] removes [`SECRET_VARS`] and **every** `HEXE_*` variable
//!   of the current environment: for third-party programs (tools, editors,
//!   browsers), which have no business with HEXE's settings.
//!
//! Removal is recorded on the `Command` itself (`env_remove`), so a test can
//! read it back with [`std::process::Command::get_envs`] without touching
//! the process environment.

use std::ffi::{OsStr, OsString};

/// HEXE's secret environment variables: never passed to any child.
pub const SECRET_VARS: [&str; 1] = ["HEXE_APPRENTICE_API_KEY"];

/// Prefix of HEXE's own environment variables.
pub const OWN_PREFIX: &str = "HEXE_";

/// A command whose environment can be edited (std and tokio).
pub trait EnvRemove {
    /// Removes `key` from the child's environment.
    fn remove_env(&mut self, key: &OsStr);
}

impl EnvRemove for std::process::Command {
    fn remove_env(&mut self, key: &OsStr) {
        self.env_remove(key);
    }
}

impl EnvRemove for tokio::process::Command {
    fn remove_env(&mut self, key: &OsStr) {
        self.env_remove(key);
    }
}

/// Removes [`SECRET_VARS`] from `cmd`'s environment.
pub fn scrub_secrets<C: EnvRemove + ?Sized>(cmd: &mut C) {
    for k in SECRET_VARS {
        cmd.remove_env(OsStr::new(k));
    }
}

/// Removes [`SECRET_VARS`] and every `HEXE_*` variable of the current
/// environment from `cmd`'s.
pub fn scrub_own<C: EnvRemove + ?Sized>(cmd: &mut C) {
    scrub_secrets(cmd);
    for k in own_vars(std::env::vars_os().map(|(k, _)| k)) {
        cmd.remove_env(&k);
    }
}

/// The names among `keys` that are HEXE's own ([`OWN_PREFIX`]).
pub fn own_vars(keys: impl Iterator<Item = OsString>) -> Vec<OsString> {
    keys.filter(|k| k.to_string_lossy().starts_with(OWN_PREFIX))
        .collect()
}

/// True if `cmd` removes every [`SECRET_VARS`] entry (tests of each spawn
/// path).
pub fn removes_secrets(cmd: &std::process::Command) -> bool {
    SECRET_VARS.iter().all(|k| {
        cmd.get_envs()
            .any(|(name, value)| name == OsStr::new(k) && value.is_none())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_removed_on_both_command_kinds() {
        let mut std_cmd = std::process::Command::new("true");
        assert!(!removes_secrets(&std_cmd));
        scrub_secrets(&mut std_cmd);
        assert!(removes_secrets(&std_cmd));
        let mut tokio_cmd = tokio::process::Command::new("true");
        scrub_own(&mut tokio_cmd);
        assert!(removes_secrets(tokio_cmd.as_std()));
    }

    #[test]
    fn own_variables_are_picked_by_prefix() {
        let keys = ["PATH", "HEXE_APPRENTICE_API_KEY", "HEXE_LOG", "XHEXE_"].map(OsString::from);
        assert_eq!(
            own_vars(keys.into_iter()),
            ["HEXE_APPRENTICE_API_KEY", "HEXE_LOG"].map(OsString::from)
        );
    }

    /// The removal holds in the child: a variable set on the command and
    /// then scrubbed is not seen by it.
    #[cfg(unix)]
    #[test]
    fn a_child_does_not_see_a_scrubbed_secret() {
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.arg("-c")
            .arg("printf %s \"${HEXE_APPRENTICE_API_KEY:-unset}\"")
            .env("HEXE_APPRENTICE_API_KEY", "sk-QA1746-CANARY");
        scrub_secrets(&mut cmd);
        let Ok(out) = cmd.output() else { return };
        assert_eq!(String::from_utf8_lossy(&out.stdout), "unset");
    }
}
