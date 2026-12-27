//! The terminal config `hexe launch` writes: the bundled body
//! (`assets/term/`) with the include lines for the user's own config and
//! for HEXE's override file generated around it at write time, since both
//! paths are per user.
//!
//! A path goes into a config only in a form that format cannot misread:
//! Lua strings escape every byte that is not plain printable ASCII; kitty
//! and Ghostty have no string escapes, so a path they would misread (`$`
//! expands in kitty, `"` ends a Ghostty string) is refused rather than
//! written. A control character (a newline would start a new config line)
//! is refused for every format.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use hexe_core::project::fsutil;

use super::{LaunchError, Terminal};

/// HEXE's kitty settings.
pub const KITTY_BODY: &str = include_str!("../../assets/term/kitty.conf");
/// HEXE's WezTerm settings (a template, see [`render`]).
pub const WEZTERM_BODY: &str = include_str!("../../assets/term/wezterm.lua");
/// HEXE's Ghostty settings.
pub const GHOSTTY_BODY: &str = include_str!("../../assets/term/ghostty.conf");

/// The WezTerm template's placeholder for the user's `wezterm.lua`.
const WEZTERM_USER: &str = "__HEXE_USER_CONFIG__";
/// The WezTerm template's placeholder for `wezterm.local.lua`.
const WEZTERM_LOCAL: &str = "__HEXE_LOCAL_CONFIG__";

/// The first line of every written file.
pub(super) const HEADER: &str = "Written by `hexe launch` on every start: changes here are lost.";

/// The file name HEXE writes for `term`.
pub fn file_name(term: Terminal) -> &'static str {
    match term {
        Terminal::Kitty => "kitty.conf",
        Terminal::Wezterm => "wezterm.lua",
        Terminal::Ghostty => "ghostty.conf",
        Terminal::Konsole => "HEXE.profile",
    }
}

/// The user's override file name (in HEXE's config directory), loaded last.
pub fn local_name(term: Terminal) -> &'static str {
    match term {
        Terminal::Kitty => "kitty.local.conf",
        Terminal::Wezterm => "wezterm.local.lua",
        Terminal::Ghostty => "ghostty.local.conf",
        Terminal::Konsole => "konsole.local.profile",
    }
}

/// `<cache dir>/term` (`~/.cache/hexe/term` on Linux).
pub fn term_dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", "hexe").map(|d| d.cache_dir().join("term"))
}

/// Where the user's own terminal configs and HEXE's override files are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StylePaths {
    /// The user's `kitty.conf` (kitty skips a missing include).
    pub kitty_user: Option<PathBuf>,
    /// The user's `wezterm.lua`, if one exists.
    pub wezterm_user: Option<PathBuf>,
    /// HEXE's config directory, holding the `*.local.*` overrides.
    pub local_dir: PathBuf,
}

impl StylePaths {
    /// Resolves the user's configs the way each terminal does, from the
    /// environment (`env`) and the home directory.
    pub fn from_env(local_dir: &Path, env: impl Fn(&str) -> Option<std::ffi::OsString>) -> Self {
        let home = env("HOME")
            .filter(|h| !h.is_empty())
            .map(PathBuf::from)
            .or_else(|| directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf()));
        let xdg = env("XDG_CONFIG_HOME")
            .filter(|x| !x.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| home.as_ref().map(|h| h.join(".config")));
        Self::resolve(
            local_dir,
            env("KITTY_CONFIG_DIRECTORY").map(PathBuf::from),
            env("WEZTERM_CONFIG_FILE").map(PathBuf::from),
            xdg,
            home,
            |p| p.is_file(),
        )
    }

    /// [`from_env`](Self::from_env) with the lookups injected.
    pub fn resolve(
        local_dir: &Path,
        kitty_dir: Option<PathBuf>,
        wezterm_file: Option<PathBuf>,
        xdg_config: Option<PathBuf>,
        home: Option<PathBuf>,
        exists: impl Fn(&Path) -> bool,
    ) -> Self {
        let absolute = |p: PathBuf| p.is_absolute().then_some(p);
        // kitty: KITTY_CONFIG_DIRECTORY, else $XDG_CONFIG_HOME/kitty, else
        // ~/.config/kitty.
        let kitty_user = kitty_dir
            .and_then(absolute)
            .or_else(|| xdg_config.as_ref().map(|x| x.join("kitty")))
            .map(|d| d.join("kitty.conf"));
        // WezTerm: WEZTERM_CONFIG_FILE, else the first existing of
        // $XDG_CONFIG_HOME/wezterm/wezterm.lua and ~/.wezterm.lua.
        let wezterm_user = wezterm_file.and_then(absolute).or_else(|| {
            [
                xdg_config
                    .as_ref()
                    .map(|x| x.join("wezterm").join("wezterm.lua")),
                home.as_ref().map(|h| h.join(".wezterm.lua")),
            ]
            .into_iter()
            .flatten()
            .find(|p| exists(p))
        });
        Self {
            kitty_user,
            wezterm_user,
            local_dir: local_dir.to_path_buf(),
        }
    }

    /// The override file for `term`.
    pub fn local(&self, term: Terminal) -> PathBuf {
        self.local_dir.join(local_name(term))
    }
}

/// The config text for `term`. `user_style` adds the user's own config
/// first (kitty, WezTerm; Ghostty loads its default files itself unless
/// told not to on the command line).
pub fn render(term: Terminal, user_style: bool, paths: &StylePaths) -> Result<String, LaunchError> {
    let local = paths.local(term);
    match term {
        Terminal::Kitty => {
            let mut out = format!("# {HEADER}\n");
            if let Some(user) = paths.kitty_user.as_ref().filter(|_| user_style) {
                out.push_str(&format!("include {}\n", kitty_path(user)?));
            }
            out.push_str(KITTY_BODY);
            out.push_str(&format!(
                "# Your overrides, last.\ninclude {}\n",
                kitty_path(&local)?
            ));
            Ok(out)
        }
        Terminal::Wezterm => {
            let user = match paths.wezterm_user.as_ref().filter(|_| user_style) {
                Some(p) => lua_string(p)?,
                None => "nil".to_owned(),
            };
            // One pass over the template: a path is printable ASCII in its
            // literal, so a path holding the other placeholder's name
            // (`/x/__HEXE_LOCAL_CONFIG__/`) must not be replaced inside the
            // first string, which would end it and break the file.
            let local = lua_string(&local)?;
            let body = WEZTERM_BODY
                .split(WEZTERM_USER)
                .map(|part| part.replace(WEZTERM_LOCAL, &local))
                .collect::<Vec<_>>()
                .join(&user);
            Ok(format!("-- {HEADER}\n{body}"))
        }
        // More than one file: `konsole::write` writes them.
        Terminal::Konsole => Ok(super::konsole::profile(None, &[])),
        Terminal::Ghostty => Ok(format!(
            "# {HEADER}\n{GHOSTTY_BODY}# Your overrides, last (`?`: optional).\nconfig-file = {}\n",
            ghostty_path(&local)?
        )),
    }
}

/// `p` as UTF-8 without control characters, or why not.
pub(super) fn plain(p: &Path) -> Result<&str, LaunchError> {
    let text = p
        .to_str()
        .ok_or_else(|| LaunchError::UnsafePath(p.to_path_buf(), "not UTF-8"))?;
    if text.chars().any(char::is_control) {
        return Err(LaunchError::UnsafePath(
            p.to_path_buf(),
            "it contains a control character",
        ));
    }
    Ok(text)
}

/// A kitty `include` value: the rest of the line, trimmed, with `~` and
/// `$VAR` expanded by kitty. Refused: a `$`, surrounding whitespace.
pub fn kitty_path(p: &Path) -> Result<String, LaunchError> {
    let text = plain(p)?;
    if text.contains('$') {
        return Err(LaunchError::UnsafePath(
            p.to_path_buf(),
            "kitty would expand its `$`",
        ));
    }
    if text.trim() != text || text.is_empty() {
        return Err(LaunchError::UnsafePath(
            p.to_path_buf(),
            "kitty would trim its leading or trailing space",
        ));
    }
    Ok(text.to_owned())
}

/// A Ghostty optional `config-file` value, quoted: `"?<path>"`. Refused:
/// a `"` (Ghostty strings have no escapes).
pub fn ghostty_path(p: &Path) -> Result<String, LaunchError> {
    let text = plain(p)?;
    if text.contains('"') {
        return Err(LaunchError::UnsafePath(
            p.to_path_buf(),
            "a Ghostty string cannot hold a `\"`",
        ));
    }
    Ok(format!("\"?{text}\""))
}

/// A Lua string literal for `p`: printable ASCII as is (but `"` and `\`),
/// every other byte as a `\ddd` decimal escape, so any path (spaces,
/// quotes, non-UTF-8 bytes) reads back exactly. Control characters are
/// still refused, as for every format.
pub fn lua_string(p: &Path) -> Result<String, LaunchError> {
    use std::fmt::Write as _;
    let bytes = path_bytes(p);
    if bytes.iter().any(|b| b.is_ascii_control()) {
        return Err(LaunchError::UnsafePath(
            p.to_path_buf(),
            "it contains a control character",
        ));
    }
    let mut out = String::from("\"");
    for &b in bytes.iter() {
        if (b' '..=b'~').contains(&b) && b != b'"' && b != b'\\' {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "\\{b:03}");
        }
    }
    out.push('"');
    Ok(out)
}

#[cfg(unix)]
fn path_bytes(p: &Path) -> std::borrow::Cow<'_, [u8]> {
    use std::os::unix::ffi::OsStrExt;
    std::borrow::Cow::Borrowed(p.as_os_str().as_bytes())
}

#[cfg(not(unix))]
fn path_bytes(p: &Path) -> std::borrow::Cow<'_, [u8]> {
    std::borrow::Cow::Owned(p.to_string_lossy().into_owned().into_bytes())
}

/// Writes `text` as `term`'s config in `dir` ([`write_in`]). Returns the
/// file's path.
pub fn write(dir: &Path, term: Terminal, text: &str) -> Result<PathBuf, LaunchError> {
    write_in(dir, file_name(term), text)
}

/// `dir` as an owner-only directory (0700), created if missing. A symlink
/// or anything but a directory is refused.
pub(super) fn private_dir(dir: &Path) -> Result<(), LaunchError> {
    let write_err = |e: io::Error| LaunchError::Write(dir.to_path_buf(), e);
    match fs::symlink_metadata(dir) {
        Ok(m) if m.file_type().is_symlink() || !m.is_dir() => {
            return Err(LaunchError::NotOurs(dir.to_path_buf()));
        }
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            fsutil::create_private_dir_all(dir).map_err(write_err)?;
        }
        Err(e) => return Err(write_err(e)),
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // An existing directory is tightened to owner-only too.
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(write_err)?;
    }
    Ok(())
}

/// Writes `text` as `name` in `dir` ([`private_dir`]), atomically, 0600,
/// overwriting the last launch's file. A symlink (the directory or the
/// file) is refused, never written through or replaced.
pub(super) fn write_in(dir: &Path, name: &str, text: &str) -> Result<PathBuf, LaunchError> {
    let write_err = |p: &Path, e: io::Error| LaunchError::Write(p.to_path_buf(), e);
    private_dir(dir)?;
    let file = dir.join(name);
    match fs::symlink_metadata(&file) {
        Ok(m) if m.file_type().is_symlink() || !m.is_file() => {
            return Err(LaunchError::NotOurs(file));
        }
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(write_err(&file, e)),
    }
    fsutil::write_atomic(&file, text.as_bytes()).map_err(|e| write_err(&file, e))?;
    Ok(file)
}
