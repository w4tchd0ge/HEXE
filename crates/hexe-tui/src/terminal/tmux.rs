//! What tmux itself says about the pane hexe runs in (renderer audit D4,
//! run 3 S1).
//!
//! Read-only: hexe asks, it never changes a tmux option. Two questions:
//! `allow-passthrough`, without which kitty and iTerm2 pictures cannot
//! reach the terminal around tmux, and **which terminal that is**
//! ([`client`]): tmux answers the probe's queries itself, so only tmux
//! knows; the same answer says whether tmux hands Sixel on to it (run 3
//! S5). Both are asked once, by the probe's reader thread at startup
//! ([`super::probe::spawn_reader`]), never on the UI thread, and with a
//! hard cap each.

use std::io::Read as _;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Longest wait for one answer of tmux; after it the client is killed and
/// the answer counts as unknown.
pub const ASK_CAP: Duration = Duration::from_millis(250);

/// `tmux show-options -v allow-passthrough` output as "passes through":
/// `on` and `all` do, `off` does not; anything else is unknown.
pub fn parse_allow_passthrough(out: &str) -> Option<bool> {
    match out.trim() {
        "on" | "all" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}

/// The terminal around tmux, as far as hexe tells them apart: the ones
/// whose pictures need a decision inside tmux (run 3 S1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outer {
    /// kitty 0.28 or later (or a kitty whose version tmux does not know).
    Kitty,
    /// Ghostty.
    Ghostty,
    /// WezTerm.
    WezTerm,
    /// iTerm2.
    Iterm2,
    /// Any other terminal, named or not.
    Other,
}

impl Outer {
    /// Known to draw kitty **Unicode placeholders**, the only way a kitty
    /// picture is placed correctly through tmux: kitty ≥ 0.28 and Ghostty.
    /// WezTerm answers the kitty graphics query but (as of 20240203) draws
    /// a virtual placement at the cursor, over the UI.
    pub fn kitty_placeholders(self) -> bool {
        matches!(self, Self::Kitty | Self::Ghostty)
    }

    /// Draws iTerm2 inline images (OSC 1337), which tmux passthrough
    /// places at the pane's cursor: WezTerm and iTerm2.
    pub fn iterm2(self) -> bool {
        matches!(self, Self::WezTerm | Self::Iterm2)
    }
}

/// What tmux knows about its client, the terminal around it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Client {
    /// Which terminal it is.
    pub terminal: Outer,
    /// tmux's terminal features for it list `sixel`: the terminal's own
    /// DA1 said so to tmux (xterm as a VT340, foot, WezTerm, mlterm,
    /// contour, Konsole, …) or the user's `terminal-features` does. Only
    /// then does tmux (3.4 or later, built with Sixel) hand a Sixel
    /// picture on; otherwise it prints a text stand-in.
    pub sixel: bool,
}

/// The format [`client`] asks for: the client's `TERM` and the name it
/// gave tmux itself (its XTVERSION answer, e.g. `kitty(0.41.1)`,
/// `WezTerm 20240203-110809-5046fc22`, `foot(1.21.0)`, `XTerm(398)`),
/// then tmux's terminal features for it (`bpaste,focus,sixel,title`).
const CLIENT_FORMAT: &str = "#{client_termname}|#{client_termtype}|#{client_termfeatures}";

/// The first kitty with Unicode placeholders, `(major, minor)`.
const KITTY_PLACEHOLDERS_SINCE: (u32, u32) = (0, 28);

/// `kitty(0.41.1)` → `(0, 41)`; `None` when it is no such string.
fn kitty_version(termtype: &str) -> Option<(u32, u32)> {
    let v = termtype.strip_prefix("kitty(")?;
    let mut nums = v
        .split(|c: char| !c.is_ascii_digit())
        .map(|n| n.parse::<u32>().ok());
    Some((nums.next()??, nums.next()??))
}

/// The terminal from the client's own name (`termtype`, preferred: `TERM`
/// is often a generic `xterm-256color`) or its `TERM` (`termname`).
fn outer(termname: &str, termtype: &str) -> Outer {
    let lower = termtype.to_ascii_lowercase();
    if lower.starts_with("kitty") {
        return match kitty_version(termtype) {
            Some(v) if v < KITTY_PLACEHOLDERS_SINCE => Outer::Other,
            _ => Outer::Kitty,
        };
    }
    if lower.starts_with("ghostty") {
        return Outer::Ghostty;
    }
    if lower.starts_with("wezterm") {
        return Outer::WezTerm;
    }
    if lower.starts_with("iterm2") {
        return Outer::Iterm2;
    }
    if !termtype.is_empty() {
        // It said who it is, and it is none of the above (whatever `TERM`
        // it borrowed).
        return Outer::Other;
    }
    match termname {
        "xterm-kitty" => Outer::Kitty,
        "xterm-ghostty" | "ghostty" => Outer::Ghostty,
        "wezterm" => Outer::WezTerm,
        _ => Outer::Other,
    }
}

/// tmux's answer to [`CLIENT_FORMAT`] as a [`Client`]; `None` when it is
/// not such a line or names no client (a detached session answers `|`).
pub fn parse_client(out: &str) -> Option<Client> {
    let mut parts = out.lines().next()?.splitn(3, '|').map(str::trim);
    let (termname, termtype) = (parts.next()?, parts.next()?);
    // Before tmux 3.2 there is no such format: empty.
    let features = parts.next().unwrap_or_default();
    if termname.is_empty() && termtype.is_empty() {
        return None;
    }
    Some(Client {
        terminal: outer(termname, termtype),
        sixel: features.split(',').any(|f| f.trim() == "sixel"),
    })
}

/// How a tmux command went ([`run`]).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Answer {
    /// It succeeded and printed this.
    Out(String),
    /// tmux could not be run or failed (no server on the socket).
    Failed,
    /// No answer within the cap.
    Slow,
}

/// Runs the tmux command `cmd` and returns at most `limit` bytes of what
/// it printed, or why not (it is killed after `cap`). Blocks for at most
/// `cap`: never call it on the UI thread.
fn run(cmd: &mut Command, cap: Duration, limit: u64) -> Answer {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let Ok(mut child) = cmd.spawn() else {
        return Answer::Failed;
    };
    let deadline = Instant::now() + cap;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            // Failed, or too slow: stop it and reap it.
            done => {
                let _ = child.kill();
                let _ = child.wait();
                return match done {
                    Ok(None) => Answer::Slow,
                    _ => Answer::Failed,
                };
            }
        }
    }
    let mut out = String::new();
    let read = child
        .stdout
        .take()
        .map(|o| o.take(limit).read_to_string(&mut out));
    match read {
        Some(Ok(_)) => Answer::Out(out),
        _ => Answer::Failed,
    }
}

/// [`run`]'s output; `None` when it failed or was too slow.
fn ask(cmd: &mut Command, cap: Duration, limit: u64) -> Option<String> {
    match run(cmd, cap, limit) {
        Answer::Out(out) => Some(out),
        Answer::Failed | Answer::Slow => None,
    }
}

/// The server socket in a `$TMUX` value (`socket,pid,session`: the part
/// before the first comma, as tmux reads it); `None` when there is none.
pub fn socket_of(tmux_var: &str) -> Option<&str> {
    tmux_var.split(',').next().filter(|s| !s.is_empty())
}

/// A `tmux` command for the server `$TMUX` names, and only that one
/// (`-S`, renderer audit run 4, R4-5: never the user's default server);
/// `None` when `$TMUX` names none.
fn tmux() -> Option<Command> {
    let var = std::env::var("TMUX").ok()?;
    let mut cmd = Command::new("tmux");
    cmd.arg("-S").arg(socket_of(&var)?);
    Some(cmd)
}

/// The pane to ask about (`$TMUX_PANE`), when set.
fn pane() -> Option<std::ffi::OsString> {
    std::env::var_os("TMUX_PANE").filter(|p| !p.is_empty())
}

/// Whether tmux's list of pane ttys (`#{pane_tty}`, one a line) holds the
/// terminal hexe runs on, by device number: `ours` are the devices of
/// hexe's own standard streams, `device` reads a path's.
pub fn pane_is_ours(listing: &str, ours: &[u64], device: impl Fn(&str) -> Option<u64>) -> bool {
    listing
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with('/'))
        .filter_map(device)
        .any(|d| ours.contains(&d))
}

/// The device numbers of the terminals on hexe's standard streams.
#[cfg(unix)]
fn our_ttys() -> Vec<u64> {
    use std::os::unix::fs::{FileTypeExt as _, MetadataExt as _};
    ["/dev/fd/0", "/dev/fd/1", "/dev/fd/2"]
        .into_iter()
        .filter_map(|p| std::fs::metadata(p).ok())
        .filter(|m| m.file_type().is_char_device())
        .map(|m| m.rdev())
        .collect()
}

/// Whether hexe really runs in a pane of the tmux server `$TMUX` names
/// (renderer audit run 4, R4-5): a terminal started from a tmux pane
/// inherits `$TMUX` and `$TMUX_PANE` without being inside tmux. Asks that
/// server (read-only, `list-panes`) for its panes' ttys and looks for
/// hexe's own among them. `Some(false)`: no server answers on that socket,
/// or none of its panes is hexe's terminal; `Some(true)`: one is; `None`:
/// `$TMUX` names no socket, tmux was too slow, or hexe's terminal is not
/// known. Blocks for at most `cap`: never call it on the UI thread.
#[cfg(unix)]
pub fn in_pane(cap: Duration) -> Option<bool> {
    use std::os::unix::fs::MetadataExt as _;
    let ours = our_ttys();
    if ours.is_empty() {
        return None;
    }
    let mut cmd = tmux()?;
    cmd.args(["list-panes", "-a", "-F", "#{pane_tty}"]);
    match run(&mut cmd, cap, 64 * 1024) {
        Answer::Out(listing) => Some(pane_is_ours(&listing, &ours, |p| {
            std::fs::metadata(p).ok().map(|m| m.rdev())
        })),
        Answer::Failed => Some(false),
        Answer::Slow => None,
    }
}

/// Asks the tmux server of this pane (`$TMUX`; `$TMUX_PANE` when set)
/// whether `allow-passthrough` is on, the pane's own value or the one it
/// inherits. `None` when tmux cannot be run, does not know the option
/// (before 3.3, where passthrough is always on) or does not answer within
/// `cap`. Blocks for at most `cap`: never call it on the UI thread.
pub fn allow_passthrough(cap: Duration) -> Option<bool> {
    let mut cmd = tmux()?;
    cmd.args(["show-options", "-Apv"]);
    if let Some(pane) = pane() {
        cmd.arg("-t").arg(pane);
    }
    cmd.arg("allow-passthrough");
    // One short word; never more than this is read.
    parse_allow_passthrough(&ask(&mut cmd, cap, 64)?)
}

/// Asks the tmux server of this pane which terminal is attached to it
/// (`tmux display-message -p`; with several clients, the one tmux picks
/// for the pane's session). `None` when tmux cannot be run, no client is
/// attached or it does not answer within `cap`. Read once: a client that
/// attaches later from another terminal is not noticed. Blocks for at
/// most `cap`: never call it on the UI thread.
pub fn client(cap: Duration) -> Option<Client> {
    let mut cmd = tmux()?;
    cmd.args(["display-message", "-p"]);
    if let Some(pane) = pane() {
        cmd.arg("-t").arg(pane);
    }
    cmd.arg(CLIENT_FORMAT);
    parse_client(&ask(&mut cmd, cap, 1024)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run 4, R4-5: the socket comes from `$TMUX` as tmux reads it.
    #[test]
    fn the_socket_is_the_first_field_of_tmux() {
        assert_eq!(
            socket_of("/tmp/tmux-1000/default,4242,0"),
            Some("/tmp/tmux-1000/default")
        );
        assert_eq!(socket_of("/tmp/s"), Some("/tmp/s"));
        assert_eq!(socket_of(""), None);
        assert_eq!(socket_of(",1,0"), None);
    }

    /// Run 4, R4-5: hexe is in a tmux pane only when that server lists
    /// hexe's own terminal among its panes' ttys (by device number: the
    /// same pty under another path still counts).
    #[test]
    fn hexe_is_in_a_pane_only_when_its_tty_is_listed() {
        let device = |p: &str| match p {
            "/dev/pts/3" => Some(0x8803),
            "/dev/pts/7" => Some(0x8807),
            "/dev/pts/9" => Some(0x8809),
            _ => None,
        };
        let ours = [0x8807];
        assert!(pane_is_ours("/dev/pts/3\n/dev/pts/7\n", &ours, device));
        assert!(pane_is_ours(" /dev/pts/7 ", &ours, device));
        // Started from a pane: the server's panes are other terminals.
        assert!(!pane_is_ours("/dev/pts/3\n/dev/pts/9\n", &ours, device));
        // Nothing, junk, a path that does not exist.
        for listing in ["", "\n", "no server running", "pts/7", "/dev/pts/77"] {
            assert!(!pane_is_ours(listing, &ours, device), "{listing:?}");
        }
        assert!(!pane_is_ours("/dev/pts/7", &[], device));
    }

    /// Run 4, R4-5: a socket nobody listens on is "not in tmux", and only
    /// the socket named is asked (a private one here, never the user's).
    #[cfg(unix)]
    #[test]
    fn a_dead_socket_is_no_tmux_and_a_slow_one_is_unknown() {
        let dir = tempfile::tempdir().expect("temp dir");
        let sock = dir.path().join("none");
        let mut cmd = Command::new("tmux");
        cmd.arg("-S").arg(&sock).args(["list-panes", "-a"]);
        // tmux may be missing here: that fails too.
        assert_eq!(run(&mut cmd, Duration::from_secs(5), 64), Answer::Failed);
        let mut slow = Command::new("sleep");
        slow.arg("5");
        assert_eq!(run(&mut slow, Duration::from_millis(50), 64), Answer::Slow);
        let mut ok = Command::new("echo");
        ok.arg("/dev/pts/7");
        assert_eq!(
            run(&mut ok, Duration::from_secs(5), 64),
            Answer::Out("/dev/pts/7\n".into())
        );
    }

    /// Run 3 S5: tmux hands Sixel on only to a client whose features list
    /// it (the lines were measured with tmux 3.5a: foot, WezTerm, xterm
    /// `-ti vt340`, plain xterm, kitty).
    #[test]
    fn the_clients_sixel_feature_is_read_from_tmux() {
        let s = |s: &str| parse_client(s).map(|c| c.sixel);
        assert_eq!(
            s("foot|foot(1.21.0)|bpaste,focus,rectfill,sixel,title\n"),
            Some(true)
        );
        assert_eq!(
            s("xterm-256color|WezTerm 20240203-110809-5046fc22|bpaste,ccolour,clipboard,cstyle,focus,sixel,title\n"),
            Some(true)
        );
        assert_eq!(
            s("xterm|XTerm(398)|256,bpaste,ccolour,clipboard,cstyle,extkeys,focus,mouse,rectfill,RGB,sixel,strikethrough,title\n"),
            Some(true)
        );
        assert_eq!(
            s("xterm|XTerm(398)|256,bpaste,ccolour,clipboard,cstyle,extkeys,focus,margins,mouse,rectfill,RGB,strikethrough,title\n"),
            Some(false)
        );
        assert_eq!(
            s("xterm-kitty|kitty(0.41.1)|bpaste,ccolour,clipboard,cstyle,focus,title\n"),
            Some(false)
        );
        // Alone, first, last; not a part of another word; no features
        // (tmux before 3.2).
        assert_eq!(s("xterm||sixel"), Some(true));
        assert_eq!(s("xterm||sixel,title"), Some(true));
        assert_eq!(s("xterm||title, sixel"), Some(true));
        assert_eq!(s("xterm||nosixel,sixelish"), Some(false));
        assert_eq!(s("xterm|XTerm(398)"), Some(false));
        assert_eq!(s("xterm|XTerm(398)|"), Some(false));
    }

    #[test]
    fn allow_passthrough_values_are_read() {
        assert_eq!(parse_allow_passthrough("on\n"), Some(true));
        assert_eq!(parse_allow_passthrough("all\n"), Some(true));
        assert_eq!(parse_allow_passthrough("off\n"), Some(false));
        assert_eq!(parse_allow_passthrough(" off "), Some(false));
        for junk in [
            "",
            "\n",
            "yes",
            "invalid option: allow-passthrough",
            "on off",
        ] {
            assert_eq!(parse_allow_passthrough(junk), None, "{junk:?}");
        }
    }

    /// Run 3 S1: the terminal around tmux from what tmux knows of its
    /// client (the first four lines were measured with tmux 3.5a).
    #[test]
    fn the_outer_terminal_is_read_from_tmux() {
        let t = |s: &str| parse_client(s).map(|c| c.terminal);
        assert_eq!(t("xterm-kitty|kitty(0.41.1)\n"), Some(Outer::Kitty));
        assert_eq!(
            t("xterm-256color|WezTerm 20240203-110809-5046fc22\n"),
            Some(Outer::WezTerm)
        );
        assert_eq!(t("foot|foot(1.21.0)\n"), Some(Outer::Other));
        assert_eq!(t("xterm|XTerm(398)\n"), Some(Outer::Other));
        assert_eq!(t("xterm-256color|iTerm2 3.5.10"), Some(Outer::Iterm2));
        assert_eq!(t("xterm-ghostty|ghostty 1.1.3"), Some(Outer::Ghostty));
        // No name of its own: `TERM` decides, when it is a telling one.
        assert_eq!(t("xterm-kitty|"), Some(Outer::Kitty));
        assert_eq!(t("xterm-ghostty|"), Some(Outer::Ghostty));
        assert_eq!(t("wezterm|"), Some(Outer::WezTerm));
        assert_eq!(t("xterm-256color|"), Some(Outer::Other));
        // A name of its own beats a borrowed `TERM`.
        assert_eq!(t("xterm-kitty|WezTerm 20240203"), Some(Outer::WezTerm));
        assert_eq!(t("xterm-kitty|foot(1.21.0)"), Some(Outer::Other));
        // kitty before 0.28 has no placeholders.
        assert_eq!(t("xterm-kitty|kitty(0.27.1)"), Some(Outer::Other));
        assert_eq!(t("xterm-kitty|kitty(0.28.0)"), Some(Outer::Kitty));
        assert_eq!(t("xterm-kitty|kitty(1.0.0)"), Some(Outer::Kitty));
        assert_eq!(t("xterm-kitty|kitty(junk)"), Some(Outer::Kitty));
        // No client (detached), no answer, junk.
        for none in ["|\n", "", "\n", "no server running", " | ", "||", "||sixel"] {
            assert_eq!(parse_client(none), None, "{none:?}");
        }
        // The features do not change which terminal it is.
        assert_eq!(
            t("xterm-kitty|kitty(0.41.1)|bpaste,title\n"),
            Some(Outer::Kitty)
        );
        assert!(Outer::Kitty.kitty_placeholders() && Outer::Ghostty.kitty_placeholders());
        assert!(!Outer::WezTerm.kitty_placeholders() && !Outer::Other.kitty_placeholders());
        assert!(Outer::WezTerm.iterm2() && Outer::Iterm2.iterm2());
        assert!(!Outer::Kitty.iterm2() && !Outer::Other.iterm2());
    }
}
