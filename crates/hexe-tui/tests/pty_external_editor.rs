//! External editor round trip in a real terminal (C4): the binary runs
//! under a pseudo-terminal from util-linux `script(1)`, keys are typed into
//! it, and `EDITOR` is a script that reports the terminal state it got and
//! inserts a header. Linux only; skips (passes with a note) without
//! `script`.
//!
//! Checks that the terminal is handed over cleanly (alt screen, mouse
//! capture and bracketed paste off, cooked mode with echo for the editor),
//! taken back (alt screen re-entered, full redraw) and that the edit lands
//! in the Recast request.

#![cfg(target_os = "linux")]
#![allow(clippy::expect_used, clippy::unwrap_used)] // test code

use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Upper bound for any one wait; a hang fails with the output so far.
const WAIT: Duration = Duration::from_secs(60);

fn have_script() -> bool {
    Command::new("script")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// hexe under `script(1)`, with its output collected by a reader thread.
struct Session {
    child: Child,
    stdin: Option<ChildStdin>,
    out: Arc<Mutex<Vec<u8>>>,
}

impl Session {
    fn start(shell: &str, home: &Path, envs: &[(&str, &str)]) -> Self {
        let mut cmd = Command::new("script");
        // TERM=dumb skips the kitty capability query (nothing answers it).
        cmd.args(["-q", "-e", "-c", shell, "/dev/null"])
            .env("TERM", "dumb")
            .env_remove("HEXE_LOG")
            .env("HOME", home)
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("XDG_DATA_HOME", home.join(".local/share"))
            .env("XDG_STATE_HOME", home.join(".local/state"))
            .env("XDG_CACHE_HOME", home.join(".cache"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in envs {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn().expect("spawn script(1)");
        let mut stdout = child.stdout.take().unwrap();
        let out = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&out);
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            while let Ok(n) = stdout.read(&mut buf) {
                if n == 0 {
                    break;
                }
                sink.lock().unwrap().extend_from_slice(&buf[..n]);
            }
        });
        let stdin = child.stdin.take();
        Self { child, stdin, out }
    }

    fn output(&self) -> Vec<u8> {
        self.out.lock().unwrap().clone()
    }

    fn send(&mut self, bytes: &[u8]) {
        let stdin = self.stdin.as_mut().unwrap();
        stdin.write_all(bytes).unwrap();
        stdin.flush().unwrap();
    }

    /// Waits until the output after byte `from` satisfies `pred`.
    fn wait_for(&mut self, what: &str, from: usize, pred: impl Fn(&[u8]) -> bool) {
        let end = Instant::now() + WAIT;
        loop {
            let out = self.output();
            if pred(out.get(from..).unwrap_or_default()) {
                return;
            }
            let exited = self.child.try_wait().unwrap();
            if Instant::now() > end || exited.is_some() {
                let _ = self.child.kill();
                let mut stderr = String::new();
                if let Some(mut e) = self.child.stderr.take() {
                    let _ = e.read_to_string(&mut stderr);
                }
                let text = plain(&out);
                let tail: String = text
                    .chars()
                    .skip(text.chars().count().saturating_sub(3000))
                    .collect();
                panic!(
                    "gave up waiting for {what} (exit: {exited:?}); stderr: {stderr}\n\
                     screen text tail: {tail:?}\nraw output: {:?}",
                    String::from_utf8_lossy(&out)
                );
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Waits for the session to end; its exit status.
    fn finish(mut self) -> std::process::ExitStatus {
        let end = Instant::now() + WAIT;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                drop(self.stdin.take());
                return status;
            }
            if Instant::now() > end {
                let _ = self.child.kill();
                panic!(
                    "hexe did not exit; output: {:?}",
                    String::from_utf8_lossy(&self.output())
                );
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// The text of terminal output with escape sequences removed.
fn plain(bytes: &[u8]) -> String {
    let s = String::from_utf8_lossy(bytes);
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            out.push(c);
            continue;
        }
        match chars.next() {
            // CSI: parameters, then one final byte in @..~.
            Some('[') => {
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            // OSC: up to BEL or ST.
            Some(']') => {
                while let Some(c) = chars.next() {
                    if c == '\x07' || (c == '\x1b' && chars.next_if_eq(&'\\').is_some()) {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn rfind(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).rposition(|w| w == needle)
}

#[test]
fn ctrl_e_hands_the_terminal_to_editor_and_applies_its_edit() {
    if !have_script() {
        eprintln!("skipping: script(1) not available");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let cfg = tmp.path().join("cfg");
    fs::create_dir_all(&cfg).unwrap();
    fs::write(
        cfg.join("config.toml"),
        "[proxy]\nlisten = \"127.0.0.1:0\"\n\n[ui]\nshell = \"lens\"\n\n[startup]\nmode = \"last\"\nwalkthrough_seen = true\n\n[editors]\nrecast = \"$EDITOR\"\n",
    )
    .unwrap();
    // The fake editor reports the terminal mode it was given, then inserts
    // a header after the request line (CRLF kept).
    let editor = tmp.path().join("editor.sh");
    fs::write(
        &editor,
        r#"#!/bin/sh
f="$1"
if stty -a | grep -q -- '-icanon'; then mode=raw; else mode=cooked; fi
if stty -a | grep -qw -- '-echo'; then echo=off; else echo=on; fi
printf 'C4-EDITOR-RAN mode=%s echo=%s args=%s key=%s\n' "$mode" "$echo" "$#" "${HEXE_APPRENTICE_API_KEY:-unset}"
{ head -n 1 "$f"; printf 'X-C4: from-editor\r\n'; tail -n +2 "$f"; } > "$f.new" && mv "$f.new" "$f"
"#,
    )
    .unwrap();
    fs::set_permissions(&editor, fs::Permissions::from_mode(0o755)).unwrap();
    let shell = format!(
        // script(1) on a pipe makes a 0x0 pty; give it a size to draw in.
        "stty rows 30 cols 100; '{}' --log-dir '{}' --config-dir '{}' --data-dir '{}'",
        env!("CARGO_BIN_EXE_hexe"),
        tmp.path().join("logs").display(),
        cfg.display(),
        tmp.path().join("data").display()
    );
    let editor_env = editor.display().to_string();
    let tmpdir = tmp.path().join("t");
    fs::create_dir_all(&tmpdir).unwrap();
    let tmpdir_env = tmpdir.display().to_string();
    let mut s = Session::start(
        &shell,
        tmp.path(),
        &[
            ("EDITOR", &editor_env),
            ("TMPDIR", &tmpdir_env),
            // AP6 §7 / QA-1743: read once in `main` and removed from the
            // environment, so a spawned editor never inherits it.
            ("HEXE_APPRENTICE_API_KEY", "sk-QA1743-CANARY"),
        ],
    );

    s.wait_for("the first frame", 0, |o| plain(o).contains("Traffic"));
    // Alt+Shift+R: Recast; then paste a request into the blank tab.
    s.send(b"\x1bR");
    std::thread::sleep(Duration::from_millis(300));
    s.send(b"\x1b[200~GET /c4 HTTP/1.1\r\nHost: ext.test\r\n\r\n\x1b[201~");
    // The paste's target on the context line: the first-visit tour's box
    // (under Cast since the recast-redesign action row) covers the request
    // line and the tab list's row, so `/c4` itself may not be on screen.
    s.wait_for("the pasted request", 0, |o| plain(o).contains("ext.test"));
    std::thread::sleep(Duration::from_millis(200));

    let mark = s.output().len();
    s.send(b"\x05"); // Ctrl+E
    s.wait_for("the editor", mark, |o| find(o, b"C4-EDITOR-RAN").is_some());
    s.wait_for("the edited request", mark, |o| {
        find(o, b"C4-EDITOR-RAN").is_some_and(|at| plain(&o[at..]).contains("from-editor"))
    });

    let out = s.output();
    let after = &out[mark..];
    let ran = find(after, b"C4-EDITOR-RAN").unwrap();
    let report = String::from_utf8_lossy(&after[ran..]);
    let report = report.lines().next().unwrap_or_default().to_owned();
    assert_eq!(
        report.trim_end(),
        "C4-EDITOR-RAN mode=cooked echo=on args=1 key=unset",
        "the editor got a cooked terminal and no Apprentice API key"
    );
    assert!(
        find(&s.output(), b"QA1743-CANARY").is_none(),
        "the key never reaches the screen"
    );
    let before = &after[..ran];
    for (what, seq) in [
        ("alt screen left", &b"\x1b[?1049l"[..]),
        ("mouse capture off", b"\x1b[?1000l"),
        ("bracketed paste off", b"\x1b[?2004l"),
    ] {
        assert!(
            find(before, seq).is_some(),
            "{what} before the editor ran: {:?}",
            String::from_utf8_lossy(before)
        );
    }
    let back = &after[ran..];
    for (what, seq) in [
        ("alt screen re-entered", &b"\x1b[?1049h"[..]),
        ("mouse capture on", b"\x1b[?1000h"),
        ("bracketed paste on", b"\x1b[?2004h"),
    ] {
        assert!(
            find(back, seq).is_some(),
            "{what} after the editor: {:?}",
            String::from_utf8_lossy(back)
        );
    }
    assert!(
        plain(back).contains("editor.sh"),
        "toast: {:?}",
        plain(back)
    );

    // Still responsive: Ctrl+Q asks, Enter quits.
    let mark = s.output().len();
    s.send(b"\x11");
    s.wait_for("the quit dialog", mark, |o| plain(o).contains("quits"));
    s.send(b"\r");
    let out_handle = Arc::clone(&s.out);
    let status = s.finish();
    let out = out_handle.lock().unwrap().clone();
    assert!(status.success(), "exit: {status:?}");
    let last_enter = rfind(&out, b"\x1b[?1049h").unwrap();
    let last_leave = rfind(&out, b"\x1b[?1049l").unwrap();
    assert!(last_leave > last_enter, "terminal restored at exit");
    // The temp file and its private directory are gone.
    let leftovers: Vec<_> = fs::read_dir(&tmpdir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}
