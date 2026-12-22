//! The managed browser (Q10, `docs/design/managed-browser.md`): HEXE opens a
//! Chromium **already installed on the machine** with a profile of its own,
//! wired to a listener of its own, trusting the project's own CA by key pin,
//! with every self-initiated connection switched off — and the listener
//! refusing whatever is left.
//!
//! Three layers make "nothing leaves" a property, not a hope (note §1, §6):
//!
//! 1. **flags** ([`args`]): the network-silencing command line;
//! 2. **seeded preferences** ([`profile`]): what has no flag (URL-bar
//!    suggestions, prediction, the error-page service, the default search
//!    engine pointing at HEXE's "no search engine here" page);
//! 3. **the listener's rule** ([`policy`], [`listener`]): browser
//!    self-traffic is refused always, out-of-scope hosts once the scope has
//!    an include rule, and nothing is ever tunnelled blind.
//!
//! The pieces:
//!
//! - [`trust`]: the per-project CA and its SPKI pin;
//! - [`locate`]: which binary (open-source builds first), its version,
//!   Snap/Flatpak and display checks, launcher scripts;
//! - [`guard`]: the refused flags (never `--no-sandbox`) and the
//!   `extra_flags` rules;
//! - [`args`]: the command line;
//! - [`profile`]: the profile directory and its seed;
//! - [`extension`]: Hexglass, HEXE's own extension, written into the profile
//!   at every launch (`docs/design/hexglass.md` §4);
//! - [`user_ext`]: the user's own extensions (BX-E): manifest check, hash
//!   pin, copy into the profile;
//! - [`policy`]: the per-request rule table, self-traffic list and pages;
//! - [`listener`]: the managed listener (loopback, ephemeral, no tunnel);
//! - [`process`]: the tracked child (process group, stderr, terminate).
//!
//! Linux first (user decision); the network namespace (note §10), the
//! private NSS database (§4.2) and macOS/Windows are later steps.

pub mod args;
pub mod extension;
pub mod guard;
pub mod launch;
pub mod listener;
pub mod locate;
pub mod policy;
pub mod process;
pub mod profile;
pub mod trust;
pub mod user_ext;

#[cfg(test)]
mod listener_tests;
#[cfg(test)]
mod tests;

/// The managed browser's directory inside a project.
pub const BROWSER_DIR: &str = "browser";
/// The per-project CA directory inside [`BROWSER_DIR`].
pub const CA_DIR: &str = "ca";
/// The kept profile directory inside [`BROWSER_DIR`].
pub const PROFILE_DIR: &str = "profile";

/// The page the browser opens on: HEXE's landing page, through the proxy.
pub const START_URL: &str = "http://hexe/";

/// Checks that `dir` is a real directory owned by this user — not a
/// symlink (QA-1763). A project directory received from someone else could
/// carry `browser/profile -> ~/.config/chromium` (the user's own profile
/// would be seeded and browsed through the proxy) or `browser/ca ->` another
/// project's CA (one pin for two engagements).
pub(crate) fn check_real_dir(dir: &std::path::Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(dir)?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(std::io::Error::other(format!(
            "{} is not a plain directory (a symlink?); HEXE's browser refuses it",
            dir.display()
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.uid() != rustix::process::geteuid().as_raw() {
            return Err(std::io::Error::other(format!(
                "{} belongs to another user; HEXE's browser refuses it",
                dir.display()
            )));
        }
    }
    Ok(())
}

/// Where the profile lives (`[browser] profile`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProfileMode {
    /// `<project>/browser/profile`, kept with the project (default).
    #[default]
    Project,
    /// A fresh 0700 directory per launch, removed when the browser exits.
    Throwaway,
}

impl ProfileMode {
    /// The config spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            ProfileMode::Project => "project",
            ProfileMode::Throwaway => "throwaway",
        }
    }

    /// Parses the config spelling.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "project" => Some(ProfileMode::Project),
            "throwaway" => Some(ProfileMode::Throwaway),
            _ => None,
        }
    }
}

/// `[browser]` (note §14), as the engine uses it. Global config only: none
/// of it is read from `project.toml`, so a shared project cannot change the
/// command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserSettings {
    /// `""`: search ([`locate::BROWSER_NAMES`]); a name on `PATH`; or an
    /// absolute path.
    pub binary: String,
    /// Kept per project, or throwaway.
    pub profile: ProfileMode,
    /// Refuse out-of-scope hosts (effective once the scope has an include
    /// rule; browser self-traffic is refused regardless). Off by default
    /// (user decision 2026-12-12, playtest B2): refusing is an opt-in.
    pub block_out_of_scope: bool,
    /// Appended flags, checked by [`guard::check_extra_flags`].
    pub extra_flags: Vec<String>,
    /// Merged into the single `--disable-features`.
    pub extra_disable_features: Vec<String>,
    /// Load Hexglass and start its bridge with the browser (on by default;
    /// `false` gives Q10's argv with `--disable-extensions`).
    pub extension: bool,
    /// The user's extension catalogue (BX-E, `[browser.extensions]`):
    /// `(name, folder)`, in name order. Which ones load is the project's
    /// list and the user's consent ([`user_ext`]).
    pub user_extensions: Vec<(String, String)>,
}

impl Default for BrowserSettings {
    fn default() -> Self {
        Self {
            binary: String::new(),
            profile: ProfileMode::Project,
            block_out_of_scope: false,
            extra_flags: Vec::new(),
            extra_disable_features: Vec::new(),
            extension: true,
            user_extensions: Vec::new(),
        }
    }
}
