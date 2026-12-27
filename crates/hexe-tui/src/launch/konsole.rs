//! HEXE's Konsole profile: the profile, its colour scheme, its key table
//! (`.keytab`) and a shortcut scheme, all generated here.
//!
//! Two ways to use them: `hexe launch --term konsole` keeps them in HEXE's
//! cache directory and opens a window on them ([`write`], [`command`]);
//! `hexe konsole install` copies them into the user's Konsole data
//! directory ([`super::konsole_install`]). Neither writes `konsolerc` or
//! changes the default profile.
//!
//! The file formats were worked out from Konsole's behaviour (25.04 under
//! Xvfb); nothing here is copied from KDE's own files, which are GPL.
//!
//! * **Key table.** Konsole before 26.08 has no kitty keyboard protocol, so
//!   `Ctrl+I` and Tab (and `Ctrl+Shift+letter` and `Ctrl+letter`) are the
//!   same bytes. [`keytab`] sends those chords as `CSI … u` instead, which
//!   the input decoder reads whether or not the protocol was negotiated.
//!   Only on the alternate screen (`+AppScreen`): a shell prompt in the same
//!   profile gets the usual bytes. [`KEYS_ENV`] in the profile's environment
//!   tells HEXE that the keys arrive.
//! * **Konsole's own shortcuts** take a key before the key table sees it,
//!   and a profile cannot change them. [`shortcuts`] is a shortcut scheme
//!   that leaves Konsole only a handful; `hexe launch` selects it for its
//!   own window through a system-level `konsolerc` in `XDG_CONFIG_DIRS`.

use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use super::{files, LaunchCommand, LaunchError, Plan, LAUNCHED_ENV, WINDOW_CLASS};
use crate::theme::color::Rgb;
use crate::theme::palette::{self, PaletteId};

/// The name of the profile, colour scheme, key table and shortcut scheme.
pub const NAME: &str = "HEXE";

/// The variable HEXE's profile sets, to [`KEYS_CSI_U`].
pub const KEYS_ENV: &str = "HEXE_KEYS";
/// [`KEYS_ENV`]'s value: the key table sends `CSI … u` for the chords a
/// legacy terminal cannot tell apart.
pub const KEYS_CSI_U: &str = "csi-u";

/// The variables `hexe launch` changes for Konsole itself and gives back to
/// the HEXE inside, with what an unset one means.
const XDG: [(&str, &str); 3] = [
    ("XDG_CONFIG_DIRS", "/etc/xdg"),
    ("XDG_DATA_DIRS", "/usr/local/share:/usr/share"),
    ("XDG_STATE_HOME", ""),
];

/// The largest `konsole.local.profile` read.
const LOCAL_MAX: u64 = 64 * 1024;

/// A cursor or editing key without modifiers, and with any.
fn plain_and_modified(out: &mut String, key: &str, plain: &str, modified: &str) {
    let _ = writeln!(out, "key {key}-AnyMod : \"{plain}\"");
    let _ = writeln!(out, "key {key}+AnyMod : \"{modified}\"");
}

/// The key table. Konsole has no include, so it covers every key that is
/// not plain text; `*` is the modifier number.
pub fn keytab() -> String {
    let mut out = format!(
        "keyboard \"{NAME}\"\n\
         # Full-screen programs (+AppScreen) get CSI u for chords that would\n\
         # otherwise share their bytes with another key.\n"
    );
    for (key, c) in [
        ("Up", 'A'),
        ("Down", 'B'),
        ("Right", 'C'),
        ("Left", 'D'),
        ("Home", 'H'),
        ("End", 'F'),
    ] {
        let _ = writeln!(out, "key {key}-AnyMod-AppCursorKeys : \"\\E[{c}\"");
        let _ = writeln!(out, "key {key}-AnyMod+AppCursorKeys : \"\\EO{c}\"");
        let _ = writeln!(out, "key {key}+AnyMod : \"\\E[1;*{c}\"");
    }
    for (key, c) in [("F1", 'P'), ("F2", 'Q'), ("F3", 'R'), ("F4", 'S')] {
        plain_and_modified(&mut out, key, &format!("\\EO{c}"), &format!("\\E[1;*{c}"));
    }
    for (key, n) in [
        ("Insert", 2),
        ("Delete", 3),
        ("PgUp", 5),
        ("PgDown", 6),
        ("F5", 15),
        ("F6", 17),
        ("F7", 18),
        ("F8", 19),
        ("F9", 20),
        ("F10", 21),
        ("F11", 23),
        ("F12", 24),
    ] {
        plain_and_modified(&mut out, key, &format!("\\E[{n}~"), &format!("\\E[{n};*~"));
    }
    // The conditions on one key never overlap: which of two matching
    // entries Konsole picks is not specified.
    out.push_str("key Escape : \"\\E\"\n");
    out.push_str("key Tab-Ctrl : \"\\t\"\nkey Tab+Ctrl-AppScreen : \"\\t\"\n");
    out.push_str("key Tab+Ctrl-Alt+AppScreen : \"\\E[9;5u\"\n");
    out.push_str("key Backtab-Ctrl : \"\\E[Z\"\nkey Backtab+Ctrl-AppScreen : \"\\E[Z\"\n");
    out.push_str("key Backtab+Ctrl-Alt+AppScreen : \"\\E[9;6u\"\n");
    out.push_str("key Backspace-Ctrl : \"\\x7f\"\nkey Backspace+Ctrl-AppScreen : \"\\x08\"\n");
    out.push_str("key Backspace+Ctrl-Alt+AppScreen : \"\\E[127;5u\"\n");
    for key in ["Return", "Enter"] {
        let _ = writeln!(out, "key {key}-Ctrl-Shift-NewLine : \"\\r\"");
        let _ = writeln!(out, "key {key}-Ctrl-Shift+NewLine : \"\\r\\n\"");
        for (mods, n) in [("-Ctrl+Shift", 2), ("+Ctrl-Shift", 5), ("+Ctrl+Shift", 6)] {
            let _ = writeln!(out, "key {key}{mods}-AppScreen : \"\\r\"");
            let _ = writeln!(out, "key {key}{mods}-Alt+AppScreen : \"\\E[13;{n}u\"");
            let _ = writeln!(out, "key {key}{mods}+Alt+AppScreen : \"\\E[13;{}u\"", n + 2);
        }
    }
    let mut csi_u = |key: char, mods: &str, code: u32, n: u8| {
        let _ = writeln!(out, "key {key}{mods}+AppScreen : \"\\E[{code};{n}u\"");
    };
    for c in 'a'..='z' {
        let key = c.to_ascii_uppercase();
        csi_u(key, "+Ctrl+Shift-Alt", u32::from(c), 6);
        csi_u(key, "+Ctrl+Shift+Alt", u32::from(c), 8);
        // The same bytes as Tab and Enter.
        if matches!(c, 'i' | 'm') {
            csi_u(key, "+Ctrl-Shift-Alt", u32::from(c), 5);
            csi_u(key, "+Ctrl-Shift+Alt", u32::from(c), 7);
        }
    }
    // Digits and punctuation, as the character the layout produced (so
    // `Ctrl+Shift+,` is `<`). `"` and `#` cannot be written in this format.
    for c in ('!'..='~').filter(|c| !c.is_ascii_alphabetic() && !matches!(c, '"' | '#')) {
        csi_u(c, "+Ctrl-Alt", u32::from(c), 5);
        csi_u(c, "+Ctrl+Alt", u32::from(c), 7);
    }
    out.push_str("key Space+Ctrl+Shift-Alt+AppScreen : \"\\E[32;6u\"\n");
    out
}

/// `a` with a third of `b` mixed in.
fn faint(a: Rgb, b: Rgb) -> Rgb {
    let mix = |x: u8, y: u8| u8::try_from((u16::from(x) * 2 + u16::from(y)) / 3).unwrap_or(x);
    Rgb(mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2))
}

/// The colour scheme: HEXE's default palette (`graphite`) as Konsole's
/// foreground, background and 16 ANSI colours.
pub fn color_scheme() -> String {
    // `builtin` knows every name used here (tested).
    let sw =
        |name: &str| palette::builtin(PaletteId::Graphite, name).map_or(Rgb(0, 0, 0), |s| s.hex);
    let bg = sw("background");
    let mut out = format!("[General]\nDescription={NAME}\nOpacity=1\nColorRandomization=false\n");
    for (section, normal, intense) in [
        ("Background", "background", "raised"),
        ("Foreground", "foreground", "foreground"),
        ("Color0", "surface", "muted"),
        ("Color1", "red", "crimson"),
        ("Color2", "green", "mint"),
        ("Color3", "amber", "yellow"),
        ("Color4", "blue", "azure"),
        ("Color5", "magenta", "pink"),
        ("Color6", "cyan", "cyan"),
        ("Color7", "foreground", "foreground"),
    ] {
        for (suffix, c) in [
            ("", sw(normal)),
            ("Intense", sw(intense)),
            ("Faint", faint(sw(normal), bg)),
        ] {
            let _ = write!(
                out,
                "\n[{section}{suffix}]\nColor={},{},{}\n",
                c.0, c.1, c.2
            );
        }
    }
    out
}

/// The shortcut scheme: what Konsole keeps for itself. Applying a scheme
/// clears every action it does not name.
pub fn shortcuts() -> String {
    let mut out = String::from("<gui name=\"konsole\" version=\"1\">\n <ActionProperties>\n");
    for (action, keys) in KEPT_SHORTCUTS {
        let _ = writeln!(out, "  <Action name=\"{action}\" shortcut=\"{keys}\"/>");
    }
    out.push_str(" </ActionProperties>\n</gui>\n");
    out
}

/// Konsole's action names and keys that stay with Konsole in a launched
/// window; none is a default HEXE key (tested).
pub const KEPT_SHORTCUTS: [(&str, &str); 6] = [
    ("edit_copy", "Ctrl+Shift+C"),
    ("edit_paste", "Ctrl+Shift+V; Shift+Ins"),
    ("enlarge-font", "Ctrl++; Ctrl+="),
    ("shrink-font", "Ctrl+-"),
    ("reset-font-size", "Ctrl+Alt+0"),
    ("fullscreen", "F11"),
];

/// One entry of a Konsole list value (`Environment`), escaped twice as
/// KConfig wants it: `\` and `,` for the list, then `\` for the value.
fn list_item(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace(',', "\\,")
        .replace('\\', "\\\\")
}

/// The profile. `command` is its command line (`None`: given on Konsole's
/// own command line); `env` is added to the environment.
pub fn profile(command: Option<&str>, env: &[(String, String)]) -> String {
    let mut vars = vec![
        "TERM=xterm-256color".to_owned(),
        "COLORTERM=truecolor".to_owned(),
    ];
    vars.extend(env.iter().map(|(k, v)| list_item(&format!("{k}={v}"))));
    vars.push(format!("{KEYS_ENV}={KEYS_CSI_U}"));
    let command = command.map_or_else(String::new, |c| {
        format!("Command={}\n", c.replace('\\', "\\\\"))
    });
    format!(
        "[General]
Name={NAME}
Parent=FALLBACK/
{command}Environment={env}
LocalTabTitleFormat=%w
RemoteTabTitleFormat=%w
TerminalColumns=140
TerminalRows=40
TerminalMargin=0

[Appearance]
ColorScheme={NAME}
# The system's monospace font, whichever that is.
Font=Monospace,11

[Keyboard]
KeyBindings={NAME}

[Scrolling]
ScrollBarPosition=2

[Terminal Features]
# Bytes are shown in the order they came.
BidiRenderingEnabled=false
BellMode=3
KittyKeyboardEnabled=true

[Interaction Options]
# Captured traffic is not clickable, and the wheel belongs to HEXE.
UnderlineLinksEnabled=false
UnderlineFilesEnabled=false
AllowEscapedLinks=false
ColorFilterEnabled=false
MouseWheelZoomEnabled=false
AllowMouseTracking=true
",
        env = vars.join(","),
    )
}

/// Konsole's window state with both of its tool bars hidden (their button
/// labels take `Alt+F`, `Alt+N`, `Alt+O`, `Alt+P` and `Alt+S`): Qt's
/// `QMainWindow::saveState` bytes. Konsole keeps it up to date afterwards.
fn window_state() -> String {
    use base64::Engine as _;
    let mut b: Vec<u8> = Vec::new();
    let ints = |b: &mut Vec<u8>, v: &[i32]| v.iter().for_each(|i| b.extend(i.to_be_bytes()));
    // Marker and version, then one tool bar line in the top area, two bars.
    ints(&mut b, &[0xff, 0]);
    b.push(0xfc);
    ints(&mut b, &[1, 2, 2]);
    for name in ["mainToolBar", "sessionToolbar"] {
        let utf16: Vec<u8> = name.encode_utf16().flat_map(u16::to_be_bytes).collect();
        ints(&mut b, &[i32::try_from(utf16.len()).unwrap_or(0)]);
        b.extend(utf16);
        b.push(0); // hidden
        ints(&mut b, &[0, -1, 0, 0]);
    }
    let state = base64::engine::general_purpose::STANDARD.encode(b);
    format!("[MainWindow]\nState={state}\n")
}

/// The `konsolerc` of a launched window, read below the user's own; `[$i]`
/// makes the entry win over it without changing the user's file.
fn konsolerc() -> String {
    format!("[Shortcut Schemes]\nCurrent Scheme[$i]={NAME}\n")
}

/// `<term dir>/konsole`, the root of a launched window's files.
fn root(term_dir: &Path) -> PathBuf {
    term_dir.join("konsole")
}

/// `<root>/config`, first in the launched Konsole's `XDG_CONFIG_DIRS`.
fn config_dir(root: &Path) -> PathBuf {
    root.join("config")
}

/// `<root>/data`, first in its `XDG_DATA_DIRS`.
fn data_dir(root: &Path) -> PathBuf {
    root.join("data")
}

/// `<root>/state`, its `XDG_STATE_HOME` (window size and tool bars).
fn state_dir(root: &Path) -> PathBuf {
    root.join("state")
}

/// The variables of [`XDG`] as they are now, for the HEXE inside: empty
/// means unset to every reader of these variables.
fn restored(env: impl Fn(&str) -> Option<OsString>) -> Result<Vec<(String, String)>, LaunchError> {
    XDG.iter()
        .map(|(name, _)| {
            let v = env(name).unwrap_or_default();
            let v = files::plain(Path::new(&v))?.to_owned();
            Ok(((*name).to_owned(), v))
        })
        .collect()
}

/// `e` as an I/O error with a message.
pub(super) fn read_failed(e: hexe_core::project::fsutil::ReadError) -> std::io::Error {
    use hexe_core::project::fsutil::ReadError;
    use std::io::{Error, ErrorKind};
    match e {
        ReadError::Io(e) => e,
        ReadError::NotFound => Error::from(ErrorKind::NotFound),
        ReadError::TooLarge(n) => Error::other(format!("too large to read ({n} bytes)")),
        ReadError::NotAFile => Error::other("not a regular file"),
    }
}

/// Writes a launched window's files under `term_dir`; the user's
/// `konsole.local.profile` in `local_dir` is appended to the profile (a
/// later key wins). Returns the profile's path.
pub fn write(
    term_dir: &Path,
    local: &Path,
    env: impl Fn(&str) -> Option<OsString>,
) -> Result<PathBuf, LaunchError> {
    use hexe_core::project::fsutil::{read_bounded, ReadError};
    let root = root(term_dir);
    if files::plain(&root)?.contains(':') {
        return Err(LaunchError::UnsafePath(
            root,
            "a `:` separates directories in XDG_DATA_DIRS",
        ));
    }
    let mut text = format!("# {}\n{}", files::HEADER, profile(None, &restored(env)?));
    match read_bounded(local, LOCAL_MAX) {
        Ok(own) => {
            text.push_str("\n# Your overrides, last.\n");
            text.push_str(&String::from_utf8_lossy(&own));
        }
        Err(ReadError::NotFound) => {}
        Err(e) => return Err(LaunchError::Write(local.to_path_buf(), read_failed(e))),
    }
    let (config, data, state) = (config_dir(&root), data_dir(&root), state_dir(&root));
    let konsole = data.join("konsole");
    files::private_dir(term_dir)?;
    files::private_dir(&root)?;
    files::private_dir(&data)?;
    files::write_in(&config, "konsolerc", &konsolerc())?;
    files::write_in(&konsole.join("shortcuts"), NAME, &shortcuts())?;
    files::write_in(&konsole, &format!("{NAME}.keytab"), &keytab())?;
    files::write_in(&konsole, &format!("{NAME}.colorscheme"), &color_scheme())?;
    // Konsole's from then on: it remembers the window's size there.
    if !state.join("konsolestaterc").exists() {
        files::write_in(&state, "konsolestaterc", &window_state())?;
    }
    files::write_in(&konsole, &format!("{NAME}.profile"), &text)
}

/// The command that opens Konsole on [`write`]'s files, running `plan`.
/// `env` is the environment HEXE itself runs in.
pub fn command(
    program: PathBuf,
    plan: &Plan,
    env: impl Fn(&str) -> Option<OsString>,
) -> LaunchCommand {
    let s = |a: &str| OsString::from(a);
    let mut args = vec![
        s("--separate"),
        s("--hide-menubar"),
        s("--hide-tabbar"),
        s("--name"),
        s(WINDOW_CLASS),
        s("--profile"),
        plan.config_file.clone().into_os_string(),
        // `-e` takes the rest of the line as the command.
        s("-e"),
        plan.exe.clone().into_os_string(),
    ];
    args.extend(plan.args.iter().cloned());
    // <root>/data/konsole/HEXE.profile
    let root = plan
        .config_file
        .ancestors()
        .nth(3)
        .unwrap_or(Path::new("/"));
    let first = |dir: PathBuf, (name, default): (&str, &str)| {
        let mut v = dir.into_os_string();
        v.push(":");
        v.push(env(name).filter(|v| !v.is_empty()).unwrap_or(s(default)));
        (s(name), v)
    };
    let mut vars = vec![
        first(config_dir(root), XDG[0]),
        first(data_dir(root), XDG[1]),
        (s(XDG[2].0), state_dir(root).into_os_string()),
    ];
    vars.push((OsStr::new(LAUNCHED_ENV).to_owned(), s("1")));
    LaunchCommand {
        program,
        args,
        env: vars,
    }
}

#[cfg(test)]
mod tests;
