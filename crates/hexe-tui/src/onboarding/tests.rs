use super::*;
use crate::action::MouseAt;
use crate::keymap::{KeyChord, Mods};

fn facts() -> Facts {
    Facts {
        ca_file: Some("/home/me/.local/state/hexe/ca/hexe-ca-cert.pem".to_owned()),
        listener: "127.0.0.1:8080".to_owned(),
        run: Listener::Running,
        seen: ProxySeen::default(),
        browser: BrowserOffer::Unknown,
    }
}

fn key(k: Key) -> Action {
    Action::Key(KeyChord {
        key: k,
        mods: Mods::NONE,
    })
}

fn walk(cmd: WalkCmd) -> Action {
    Action::Walkthrough(cmd)
}

#[test]
fn nothing_past_step_one_before_the_acknowledgement() {
    let f = facts();
    let mut w = Walkthrough::new(false);
    for a in [
        walk(WalkCmd::Go(Step::Check)),
        key(Key::Right),
        key(Key::Char('3')),
        walk(WalkCmd::Back),
    ] {
        assert_eq!(w.handle(&a, &f, 3), Outcome::Open, "{a:?}");
        assert_eq!(w.step, Step::Authorized, "{a:?}");
    }
    // Enter (or the button) acknowledges and moves on.
    assert_eq!(w.handle(&Action::Confirm, &f, 3), Outcome::Acknowledged);
    assert!(w.acknowledged);
    assert_eq!(w.step, Step::TrustCa);
    // Only once: a second visit to step 1 just moves on.
    w.handle(&key(Key::Char('1')), &f, 3);
    assert_eq!(w.step, Step::Authorized);
    assert_eq!(w.handle(&walk(WalkCmd::Next), &f, 3), Outcome::Open);
    assert_eq!(w.step, Step::TrustCa);
}

#[test]
fn a_reopen_walks_freely_and_enter_on_the_last_step_closes() {
    let f = facts();
    let mut w = Walkthrough::new(true);
    assert_eq!(w.handle(&Action::Confirm, &f, 3), Outcome::Open);
    assert_eq!(w.step, Step::TrustCa);
    w.handle(&walk(WalkCmd::Go(Step::Check)), &f, 3);
    assert_eq!(w.step, Step::Check);
    // → never closes; Enter and Done do.
    assert_eq!(w.handle(&key(Key::Right), &f, 3), Outcome::Open);
    assert_eq!(w.step, Step::Check);
    w.handle(&key(Key::Left), &f, 3);
    assert_eq!(w.step, Step::Proxy);
    w.handle(&key(Key::Char('4')), &f, 3);
    assert_eq!(w.handle(&Action::Confirm, &f, 3), Outcome::Close);
    assert_eq!(w.handle(&walk(WalkCmd::Close), &f, 3), Outcome::Close);
    assert_eq!(w.handle(&Action::Cancel, &f, 3), Outcome::Close);
}

#[test]
fn palette_and_quit_pass_through_and_a_backdrop_click_does_nothing() {
    let f = facts();
    let mut w = Walkthrough::new(false);
    assert_eq!(
        w.handle(&Action::CommandPalette, &f, 3),
        Outcome::Run(Action::CommandPalette)
    );
    assert_eq!(w.handle(&Action::Quit, &f, 3), Outcome::Run(Action::Quit));
    let at = MouseAt {
        column: 0,
        row: 0,
        target: Some(HitTarget::Backdrop),
        mods: Mods::NONE,
    };
    assert_eq!(w.handle(&Action::Click(at), &f, 3), Outcome::Open);
}

#[test]
fn tab_cycles_platforms_on_the_ca_step_only() {
    let f = facts();
    let mut w = Walkthrough::new(true);
    w.platform = Platform::Firefox;
    w.handle(&Action::FocusNext, &f, 3);
    assert_eq!(w.platform, Platform::Firefox, "step 1 has no platforms");
    w.handle(&walk(WalkCmd::Go(Step::TrustCa)), &f, 3);
    w.handle(&Action::FocusNext, &f, 3);
    assert_eq!(w.platform, Platform::ChromeLinux);
    w.handle(&Action::FocusPrev, &f, 3);
    w.handle(&Action::FocusPrev, &f, 3);
    assert_eq!(w.platform, Platform::Windows, "wraps");
    w.handle(&walk(WalkCmd::Platform(Platform::MacOs)), &f, 3);
    assert_eq!(w.platform, Platform::MacOs);
}

#[test]
fn copy_gives_the_platform_commands_and_the_proxy_address() {
    let f = facts();
    let mut w = Walkthrough::new(true);
    assert_eq!(w.handle(&Action::Copy, &f, 3), Outcome::Open, "step 1");
    w.handle(&walk(WalkCmd::Go(Step::TrustCa)), &f, 3);
    w.platform = Platform::Debian;
    let Outcome::Copy(text, what) = w.handle(&key(Key::Char('c')), &f, 3) else {
        panic!("no copy");
    };
    assert_eq!(what, "commands");
    if cfg!(target_os = "linux") {
        assert_eq!(
            text,
            "sudo cp /home/me/.local/state/hexe/ca/hexe-ca-cert.pem \
             /usr/local/share/ca-certificates/hexe-ca.crt\nsudo update-ca-certificates"
        );
    }
    w.handle(&walk(WalkCmd::Go(Step::Proxy)), &f, 3);
    assert_eq!(
        w.handle(&walk(WalkCmd::Copy), &f, 3),
        Outcome::Copy("127.0.0.1:8080".to_owned(), "proxy address")
    );
}

#[test]
fn paths_are_quoted_for_the_shell() {
    assert_eq!(sh_quote("/a/b.pem"), "/a/b.pem");
    assert_eq!(sh_quote("/a b/c.pem"), "'/a b/c.pem'");
    assert_eq!(sh_quote("/it's/x"), r"'/it'\''s/x'");
    assert_eq!(sh_quote("$(rm -rf ~)"), "'$(rm -rf ~)'");
    assert_eq!(sh_quote("~x"), "'~x'");
    assert_eq!(sh_quote(""), "''");
    let mut f = facts();
    f.ca_file = Some("/home/a b/$x/hexe-ca-cert.pem".to_owned());
    let cmds = commands(Platform::ChromeLinux, &f);
    assert!(
        cmds.iter()
            .all(|c| c.contains("-i '/home/a b/$x/hexe-ca-cert.pem'")),
        "{cmds:?}"
    );
}

/// What `sh -c 'printf %s <quoted>'` prints: the quoting round-trips
/// through a real POSIX shell with nothing expanded.
#[cfg(unix)]
fn sh_round_trip(shell: &str, s: &str) -> Option<String> {
    let out = std::process::Command::new(shell)
        .arg("-c")
        .arg(format!("printf %s {}", sh_quote(s)))
        .env_clear()
        .env("HOME", "/nonexistent-home")
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// J3 QA: hostile CA paths. Quotes, `$`, backticks, `$(…)`, backslashes
/// (fish reads `\'` inside single quotes), newlines, unicode quotes and
/// a trailing quote all come out of `sh` (and `bash`/`zsh` when present)
/// byte for byte, and the quoted form never holds `\` or `'` inside a
/// quoted run nor an empty `''` (zsh `RC_QUOTES`).
#[test]
fn hostile_paths_round_trip_through_real_shells() {
    let hostile = [
        "/a b/c.pem",
        "/it's/x",
        "'",
        "x'",
        "''",
        "$(touch /tmp/hexe-pwned)",
        "`id`",
        "$HOME/${IFS}x",
        "/a\\'/b",
        "/end\\",
        "/a\\\\b",
        "/new\nline",
        "/ünï ’ “x” \u{202e}",
        "~root/x",
        "/a;b|c&d>e<f*?[g]{h}!i#j",
        "-rf",
    ];
    for s in hostile {
        let q = sh_quote(s);
        // Inside quoted runs: never a backslash or quote; no `''`.
        let mut inside = false;
        let mut chars = q.chars().peekable();
        while let Some(c) = chars.next() {
            if inside {
                if c == '\'' {
                    inside = false;
                } else {
                    assert_ne!(c, '\\', "{s:?} → {q}");
                }
            } else if c == '\\' {
                chars.next();
            } else if c == '\'' {
                inside = true;
                assert!(
                    chars.peek() != Some(&'\'') || q == "''",
                    "empty run: {s:?} → {q}"
                );
            }
        }
        assert!(!inside, "{s:?} → {q}");
        #[cfg(unix)]
        for shell in ["sh", "bash", "zsh"] {
            match sh_round_trip(shell, s) {
                Some(out) => assert_eq!(out, s, "{shell}: {q}"),
                None if shell == "sh" => panic!("sh failed on {q}"),
                None => {}
            }
        }
    }
}

/// J3 QA: PowerShell reads `$(…)`, `$var` and backticks inside double
/// quotes, and treats `‘ ’ ‚ ‛` as single quotes; the old `win_quote` used
/// double quotes, so a CA path with `$(calc)` ran `calc` on paste.
#[test]
fn windows_paths_are_single_quoted_for_powershell() {
    assert_eq!(
        ps_quote(r"C:\Users\me\hexe-ca-cert.pem"),
        r"C:\Users\me\hexe-ca-cert.pem"
    );
    assert_eq!(
        ps_quote(r"C:\Users\a b\$(calc)`x\c.pem"),
        r"'C:\Users\a b\$(calc)`x\c.pem'"
    );
    assert_eq!(ps_quote("C:\\it's\\x"), "'C:\\it''s\\x'");
    assert_eq!(ps_quote("C:\\a’b‘c‚d‛e"), "'C:\\a’’b‘‘c‚‚d‛‛e'");
    assert_eq!(ps_quote(""), "''");
    // Every quote-like character is doubled: the literal never ends early.
    for s in ["'", "’", "x’; calc; ’", "a''b"] {
        let q = ps_quote(s);
        let inner = &q[1..q.len() - 1];
        let quotes = ['\'', '\u{2018}', '\u{2019}', '\u{201a}', '\u{201b}'];
        let mut it = inner.chars().peekable();
        while let Some(c) = it.next() {
            if quotes.contains(&c) {
                assert_eq!(it.next(), Some(c), "{s:?} → {q}");
            }
        }
    }
    // cmd.exe expands `%` and `!` even inside quotes: no cmd line then.
    assert_eq!(cmd_quote(r"C:\x\a.pem"), Some(r"C:\x\a.pem".to_owned()));
    assert_eq!(
        cmd_quote(r"C:\a b&c\a.pem"),
        Some(r#""C:\a b&c\a.pem""#.to_owned())
    );
    assert_eq!(cmd_quote(r"C:\100%PATH%\a.pem"), None);
    assert_eq!(cmd_quote(r"C:\a!b\a.pem"), None);
    assert_eq!(cmd_quote("C:\\a\"b"), None);
}

/// J3 QA: a CA path with control characters (an ESC can end a bracketed
/// paste and drive the shell's line editor before quoting counts) is
/// never put on a command line; the downloaded file is named instead.
/// A relative path starting with `-` is never read as an option.
#[test]
fn unfit_ca_paths_are_not_put_on_a_command_line() {
    let mut f = facts();
    f.ca_file = Some("/x/\u{1b}[201~\u{1b}[H/hexe-ca-cert.pem".to_owned());
    for p in Platform::ALL {
        for c in commands(p, &f) {
            assert!(!c.chars().any(char::is_control), "{p:?}: {c:?}");
        }
        let blocks = platform_blocks(p, &f);
        assert!(
            blocks.iter().all(|b| !format!("{b:?}").contains('\u{1b}')),
            "{p:?}"
        );
    }
    let Some((text, _)) = copy_text(Step::TrustCa, Platform::ChromeLinux, &f) else {
        panic!("no copy");
    };
    assert!(text.contains(DOWNLOADED), "{text}");
    f.ca_file = Some("-rf".to_owned());
    if cfg!(target_os = "linux") {
        let cmds = commands(Platform::Debian, &f);
        assert!(cmds[0].starts_with("sudo cp ./-rf "), "{cmds:?}");
    }
}

/// J3 QA: zsh errors on an unmatched glob, so an IPv6 listener's
/// `[::1]:port` must be quoted in the Chromium command; the profile lives
/// under `$HOME`, not in a shared, predictable `/tmp` directory another
/// user could create first.
#[test]
fn the_chromium_command_quotes_the_address_and_keeps_the_profile_private() {
    let mut f = facts();
    f.listener = "[::]:9090".to_owned();
    let cmd = content(Step::Proxy, Platform::Firefox, &f, true)
        .into_iter()
        .find_map(|b| match b {
            Block::Command(c) => Some(c),
            _ => None,
        })
        .unwrap_or_default();
    assert!(cmd.contains("--proxy-server='[::1]:9090'"), "{cmd}");
    assert!(!cmd.contains("/tmp"), "{cmd}");
    assert!(cmd.contains("\"$HOME/"), "{cmd}");
}

#[test]
fn every_platform_has_commands_naming_the_file() {
    let f = facts();
    for p in Platform::ALL {
        let cmds = commands(p, &f);
        if p == Platform::Firefox && cfg!(windows) {
            continue;
        }
        assert!(!cmds.is_empty(), "{p:?}");
        let named = cmds
            .iter()
            .any(|c| c.contains("hexe-ca-cert.pem") || c.contains(DOWNLOADED));
        assert!(named, "{p:?} {cmds:?}");
    }
}

#[test]
fn a_wildcard_listener_is_reached_on_loopback() {
    assert_eq!(browser_address("0.0.0.0:8080"), "127.0.0.1:8080");
    assert_eq!(browser_address("[::]:9090"), "[::1]:9090");
    assert_eq!(browser_address("127.0.0.1:8080"), "127.0.0.1:8080");
    assert_eq!(browser_address("not an addr"), "not an addr");
    let mut f = facts();
    f.listener = "0.0.0.0:8080".to_owned();
    let body = content(Step::Proxy, Platform::Firefox, &f, true);
    assert!(body.contains(&Block::Field(
        "HTTP proxy",
        "127.0.0.1 · port 8080".to_owned()
    )));
    assert!(body
        .iter()
        .any(|b| matches!(b, Block::Note(n) if n.contains("0.0.0.0:8080"))));
}

/// CQ-3 review: the Proxy step gave (and copied) the address while the
/// proxy was stopped.
#[test]
fn a_stopped_proxy_gives_the_walkthrough_no_address_to_use() {
    let mut f = facts();
    f.run = Listener::Stopped("port in use".to_owned());
    let body = content(Step::Proxy, Platform::Firefox, &f, true);
    assert!(body.contains(&Block::Status(
        Mark::Bad,
        "Proxy",
        "stopped (port in use)".to_owned()
    )));
    assert!(!body
        .iter()
        .any(|b| matches!(b, Block::Field(..) | Block::Command(_))));
    assert!(body
        .iter()
        .any(|b| matches!(b, Block::Text(t) if t.contains("port 0 picks a free port"))));
    assert_eq!(copy_text(Step::Proxy, Platform::Firefox, &f), None);
    f.run = Listener::Running;
    assert!(copy_text(Step::Proxy, Platform::Firefox, &f).is_some());
}

fn statuses(f: &Facts) -> Vec<(Mark, &'static str, String)> {
    content(Step::Check, Platform::Firefox, f, true)
        .into_iter()
        .filter_map(|b| match b {
            Block::Status(m, l, t) => Some((m, l, t)),
            _ => None,
        })
        .collect()
}

#[test]
fn the_check_step_follows_what_the_proxy_saw() {
    let mut f = facts();
    f.run = Listener::Starting;
    let s = statuses(&f);
    assert_eq!(s.first().map(|s| s.0), Some(Mark::Wait));
    assert_eq!(
        s.get(1).cloned(),
        Some((
            Mark::Wait,
            "Browser",
            "Waiting for your browser…".to_owned()
        ))
    );
    assert_eq!(s.get(2).map(|s| s.0), Some(Mark::Wait));

    f.run = Listener::Running;
    f.seen.request("example.test", false);
    let s = statuses(&f);
    assert_eq!(s.first().map(|s| s.0), Some(Mark::Ok));
    assert_eq!(
        s.get(1).cloned(),
        Some((
            Mark::Ok,
            "Browser",
            "first request seen · example.test".to_owned()
        ))
    );
    assert_eq!(s.get(2).map(|s| s.0), Some(Mark::Wait));

    // A refused handshake: the CA is not trusted yet.
    f.seen.refused();
    f.seen.refused();
    let s = statuses(&f);
    assert_eq!(s.get(2).map(|s| s.0), Some(Mark::Bad));
    assert!(s.get(2).is_some_and(|s| s.2.contains("2 times")), "{s:?}");

    // Then HTTPS works.
    f.seen.request("secure.test", true);
    let s = statuses(&f);
    assert_eq!(s.get(2).map(|s| s.0), Some(Mark::Ok));
    assert!(
        s.get(2).is_some_and(|s| s.2.contains("secure.test")),
        "{s:?}"
    );
    // The first request stays the first.
    assert!(s.get(1).is_some_and(|s| s.2.contains("example.test")));

    f.run = Listener::Stopped("port in use".to_owned());
    let s = statuses(&f);
    assert_eq!(s.first().map(|s| s.0), Some(Mark::Bad));
}

#[test]
fn hosts_from_traffic_are_cleaned() {
    let mut seen = ProxySeen::default();
    seen.request("evil\u{202e}host\x1b[2J", false);
    let host = seen.first.unwrap_or_default();
    assert!(
        !host.contains('\u{202e}') && !host.contains('\x1b'),
        "{host:?}"
    );
    let mut seen = ProxySeen::default();
    seen.request(&"a".repeat(500), true);
    assert_eq!(seen.https.map(|h| h.chars().count()), Some(60));
}

#[test]
fn only_open_is_bindable() {
    assert_eq!(WalkCmd::all(), vec![WalkCmd::Open]);
    assert!(Action::Walkthrough(WalkCmd::Open).is_bindable());
    assert!(!Action::Walkthrough(WalkCmd::Next).is_bindable());
    assert_eq!(
        Action::from_id("app.walkthrough"),
        Some(Action::Walkthrough(WalkCmd::Open))
    );
}

#[test]
fn the_body_scrolls_within_its_lines() {
    let f = facts();
    let mut w = Walkthrough::new(true);
    w.laid_out(30, 10);
    w.handle(&Action::PageDown, &f, 3);
    assert_eq!(w.scroll, 9);
    w.handle(&key(Key::End), &f, 3);
    assert_eq!(w.scroll, 20);
    w.handle(&key(Key::Down), &f, 3);
    assert_eq!(w.scroll, 20);
    w.handle(&key(Key::Home), &f, 3);
    assert_eq!(w.scroll, 0);
    // A new step starts at the top.
    w.handle(&key(Key::End), &f, 3);
    w.handle(&key(Key::Right), &f, 3);
    assert_eq!(w.scroll, 0);
}

#[test]
fn the_setup_steps_offer_hexes_browser_first_and_b_opens_it() {
    let f = facts();
    for step in [Step::TrustCa, Step::Proxy] {
        let mut w = Walkthrough::new(true);
        w.step = step;
        assert!(w.offers_browser(&f), "{step:?}");
        // The offer leads the step's body.
        let blocks = content(step, w.platform, &f, true);
        assert!(
            matches!(blocks.first(), Some(Block::Text(t)) if t.contains("HEXE's own browser")
                && t.contains("b opens it")),
            "{step:?}: {:?}",
            blocks.first()
        );
        let launch = Action::Browser(crate::tools::jobs::browser::BrowserCmd::Launch);
        assert_eq!(
            w.handle(&key(Key::Char('b')), &f, 3),
            Outcome::Run(launch.clone()),
            "{step:?}"
        );
        assert_eq!(
            w.handle(&walk(WalkCmd::Browser), &f, 3),
            Outcome::Run(launch)
        );
    }
    // Not on the statement or the check, and never before the statement
    // is acknowledged.
    for step in [Step::Authorized, Step::Check] {
        let mut w = Walkthrough::new(true);
        w.step = step;
        assert!(!w.offers_browser(&f), "{step:?}");
        assert_eq!(w.handle(&walk(WalkCmd::Browser), &f, 3), Outcome::Open);
    }
    let mut w = Walkthrough::new(false);
    assert_eq!(w.handle(&walk(WalkCmd::Browser), &f, 3), Outcome::Open);
    assert_eq!(w.step, Step::Authorized);
}

#[test]
fn with_no_browser_to_start_the_steps_say_so_and_lead_with_the_setup() {
    let f = Facts {
        browser: BrowserOffer::Unavailable("no Chromium found on this machine".to_owned()),
        ..facts()
    };
    for step in [Step::TrustCa, Step::Proxy] {
        let mut w = Walkthrough::new(true);
        w.step = step;
        assert!(!w.offers_browser(&f));
        let blocks = content(step, w.platform, &f, true);
        assert!(
            matches!(blocks.first(), Some(Block::Note(t))
                if t.contains("not available here (no Chromium found on this machine)")),
            "{:?}",
            blocks.first()
        );
        assert_eq!(w.handle(&key(Key::Char('b')), &f, 3), Outcome::Open);
        assert_eq!(w.step, step);
    }
    assert!(BrowserOffer::Unknown.offered() && BrowserOffer::Available.offered());
}
