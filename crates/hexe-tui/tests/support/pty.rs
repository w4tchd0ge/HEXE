//! Pty harness for end-to-end tests of the `hexe` binary (A8, QA A2 #6).
//!
//! The binary runs in a real pseudo-terminal from `portable-pty` (session
//! leader with the pty as its controlling terminal, so `/dev/tty`, window
//! size and SIGWINCH behave as in a terminal emulator). Everything it
//! writes (stdout *and* stderr share the pty, so their relative order is
//! observable) is collected by a reader thread; [`PtyRun::screen`] replays
//! it through `vt100` to get the screen and the terminal's mode flags
//! (alternate screen, mouse reporting, bracketed paste, cursor).
//!
//! Why `portable-pty` rather than the `script(1)` wrapper of
//! `pty_logging.rs`: input can be written at any time and the window
//! resized, the exit status comes straight from the child, it needs no
//! util-linux, and it works on macOS; `vt100` (MSRV 1.85) does the VT
//! parsing so tests assert on terminal state, not on regexes.
//!
//! Isolation: every run gets a scratch `HOME` and XDG bases, its own
//! config dir (proxy on `127.0.0.1:0`), data dir and log dir, so nothing
//! touches the developer's config, CA or port 8080. `TERM=dumb` skips the
//! kitty capability query (nothing here answers it). Every wait is bounded
//! and failures carry the screen, the raw tail and the log.

#![allow(dead_code)] // each test binary uses a different subset

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};

/// Default bound for one wait.
pub const WAIT: Duration = Duration::from_secs(60);

/// Mode sequences that must be gone after a restore, as `(set, reset)`.
pub const MODES: &[(&str, &str)] = &[
    ("\x1b[?1049h", "\x1b[?1049l"), // alternate screen
    ("\x1b[?1000h", "\x1b[?1000l"), // mouse: normal tracking
    ("\x1b[?1002h", "\x1b[?1002l"), // mouse: button-event tracking
    ("\x1b[?1003h", "\x1b[?1003l"), // mouse: any-motion tracking (E5)
    ("\x1b[?2004h", "\x1b[?2004l"), // bracketed paste
    ("\x1b[?1004h", "\x1b[?1004l"), // focus reporting
];

/// What to run.
#[derive(Debug)]
pub struct Spawn {
    args: Vec<String>,
    envs: Vec<(String, String)>,
    removed: Vec<String>,
    rows: u16,
    cols: u16,
    isolated: bool,
    config: String,
    startup: &'static str,
    walkthrough_seen: bool,
    shell: Option<&'static str>,
}

impl Spawn {
    /// The `hexe` binary built for this test run, isolated, 30x100.
    pub fn hexe() -> Self {
        Self {
            args: Vec::new(),
            envs: Vec::new(),
            removed: Vec::new(),
            rows: 30,
            cols: 100,
            isolated: true,
            config: "[proxy]\nlisten = \"127.0.0.1:0\"\n".to_owned(),
            startup: "last",
            walkthrough_seen: true,
            // Lens, written out (`default_shell` leaves the key out).
            shell: Some("lens"),
        }
    }

    /// Leaves `[ui] shell` out of `config.toml`, so hexe draws its default
    /// shell (lens).
    #[allow(dead_code)] // only the default-shell tests want it
    pub fn default_shell(mut self) -> Self {
        self.shell = None;
        self
    }

    /// Writes `[ui] shell = "<value>"` (ST0: an old config naming the
    /// removed `classic` shell).
    #[allow(dead_code)] // only the default-shell tests want it
    pub fn shell_value(mut self, value: &'static str) -> Self {
        self.shell = Some(value);
        self
    }

    /// Leaves `[startup] walkthrough_seen` false, so the first-run
    /// walkthrough (J3) shows (default here: seen, straight into the app).
    #[allow(dead_code)] // only the walkthrough tests want it
    pub fn first_run(mut self) -> Self {
        self.walkthrough_seen = false;
        self
    }

    /// `[startup] mode` (default here: `last`, straight into the app; the
    /// startup prompt tests ask for `prompt`).
    #[allow(dead_code)] // only the startup tests change it
    pub fn startup(mut self, mode: &'static str) -> Self {
        self.startup = mode;
        self
    }

    /// Appends `toml` to the isolated `config.toml`.
    #[allow(dead_code)] // not every pty test configures more
    pub fn config(mut self, toml: &str) -> Self {
        self.config.push_str(toml);
        self
    }

    /// Adds an argument.
    pub fn arg(mut self, a: &str) -> Self {
        self.args.push(a.to_owned());
        self
    }

    /// Sets an environment variable.
    pub fn env(mut self, k: &str, v: &str) -> Self {
        self.envs.push((k.to_owned(), v.to_owned()));
        self
    }

    /// Unsets an environment variable the test runner may have set.
    #[allow(dead_code)] // not every pty test needs it
    pub fn env_remove(mut self, k: &str) -> Self {
        self.removed.push(k.to_owned());
        self
    }

    /// Window size.
    pub fn size(mut self, rows: u16, cols: u16) -> Self {
        self.rows = rows;
        self.cols = cols;
        self
    }

    /// Starts it.
    pub fn spawn(self) -> PtyRun {
        let tmp = tempfile::tempdir().expect("temp dir");
        let root = tmp.path().to_path_buf();
        let logs = root.join("logs");
        let mut cmd = CommandBuilder::new(env!("CARGO_BIN_EXE_hexe"));
        cmd.cwd(&root);
        cmd.env("TERM", "dumb");
        // The start sign and the effects stay still, so a test sees the
        // same frames every run; a test of them removes the variable.
        cmd.env("NO_MOTION", "1");
        cmd.env_remove("HEXE_LOG");
        cmd.env_remove("RUST_BACKTRACE");
        // S6: a PTY test never touches the user's real keychain (a test
        // that needs credentials sets `HEXE_KEYCHAIN=memory` itself).
        cmd.env("HEXE_KEYCHAIN", "none");
        cmd.env("HOME", &root);
        cmd.env("XDG_CONFIG_HOME", root.join(".config"));
        cmd.env("XDG_DATA_HOME", root.join(".local/share"));
        cmd.env("XDG_STATE_HOME", root.join(".local/state"));
        cmd.env("XDG_CACHE_HOME", root.join(".cache"));
        if self.isolated {
            let cfg = root.join("cfg");
            fs::create_dir_all(&cfg).expect("config dir");
            let mut body = self.config.clone();
            if let Some(shell) = self.shell {
                let line = format!("shell = \"{shell}\"\n");
                match body.find("[ui]\n") {
                    Some(at) => body.insert_str(at + "[ui]\n".len(), &line),
                    None => body.push_str(&format!("\n[ui]\n{line}")),
                }
            }
            let config = format!(
                "{}\n[startup]\nmode = \"{}\"\nwalkthrough_seen = {}\n",
                body, self.startup, self.walkthrough_seen
            );
            fs::write(cfg.join("config.toml"), config).expect("config.toml");
            cmd.arg("--config-dir");
            cmd.arg(&cfg);
            cmd.arg("--data-dir");
            cmd.arg(root.join("data"));
            cmd.arg("--log-dir");
            cmd.arg(&logs);
        }
        for a in &self.args {
            cmd.arg(a);
        }
        for k in &self.removed {
            cmd.env_remove(k);
        }
        for (k, v) in &self.envs {
            cmd.env(k, v);
        }
        let size = PtySize {
            rows: self.rows,
            cols: self.cols,
            pixel_width: 0,
            pixel_height: 0,
        };
        let pair = native_pty_system().openpty(size).expect("openpty");
        let child = pair.slave.spawn_command(cmd).expect("spawn hexe");
        // Only the child holds the slave now: its exit ends the reader.
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().expect("pty reader");
        let writer = pair.master.take_writer().expect("pty writer");
        let output = Arc::new(Mutex::new(Vec::new()));
        let sink = output.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let reader = std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => sink
                        .lock()
                        .expect("output lock")
                        .extend_from_slice(&buf[..n]),
                }
                // `hang_up`: this thread holds a master fd too.
                if stopped.load(Ordering::SeqCst) {
                    break;
                }
            }
        });
        PtyRun {
            child,
            master: Some(pair.master),
            writer: Some(writer),
            stop,
            output,
            reader: Some(reader),
            rows: self.rows,
            cols: self.cols,
            logs,
            started: Instant::now(),
            _tmp: tmp,
        }
    }
}

/// A running (or finished) `hexe` in a pty.
pub struct PtyRun {
    child: Box<dyn Child + Send + Sync>,
    /// `None` after [`PtyRun::hang_up`].
    master: Option<Box<dyn MasterPty + Send>>,
    /// `None` after [`PtyRun::hang_up`].
    writer: Option<Box<dyn Write + Send>>,
    /// Asks the output reader to close its master fd ([`PtyRun::hang_up`]).
    stop: Arc<AtomicBool>,
    output: Arc<Mutex<Vec<u8>>>,
    reader: Option<JoinHandle<()>>,
    rows: u16,
    cols: u16,
    /// The run's `--log-dir`.
    pub logs: PathBuf,
    started: Instant,
    _tmp: tempfile::TempDir,
}

impl std::fmt::Debug for PtyRun {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PtyRun")
            .field("child", &self.child)
            .field("size", &(self.rows, self.cols))
            .field("logs", &self.logs)
            .finish_non_exhaustive()
    }
}

/// How the child ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exit {
    /// Exit code (0 when killed by a signal).
    pub code: u32,
    /// Terminating signal name, if any.
    pub signal: Option<String>,
}

impl PtyRun {
    /// Everything written to the terminal so far.
    pub fn raw(&self) -> Vec<u8> {
        self.output.lock().expect("output lock").clone()
    }

    /// The raw output as (lossy) text.
    pub fn raw_text(&self) -> String {
        String::from_utf8_lossy(&self.raw()).into_owned()
    }

    /// The terminal as a VT100 emulator sees it after all output so far.
    pub fn screen(&self) -> vt100::Parser {
        let mut p = parser(self.rows, self.cols);
        p.process(&self.raw());
        p
    }

    /// The visible screen text.
    pub fn screen_text(&self) -> String {
        self.screen().screen().contents()
    }

    /// Writes bytes as typed input.
    pub fn write(&mut self, bytes: &[u8]) {
        let w = self.writer.as_mut().expect("terminal not hung up");
        w.write_all(bytes).expect("pty write");
        w.flush().expect("pty flush");
    }

    /// Resizes the window (the child gets SIGWINCH).
    pub fn resize(&mut self, rows: u16, cols: u16) {
        self.rows = rows;
        self.cols = cols;
        self.master
            .as_ref()
            .expect("terminal not hung up")
            .resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .expect("pty resize");
    }

    /// Closes the terminal like a terminal emulator whose window is
    /// closed: every master fd goes, so the kernel hangs the pty up and
    /// sends the child SIGHUP. Output written so far is kept. Dropping the
    /// writer types `\n` + EOF first (portable-pty), harmless here.
    pub fn hang_up(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // The reader is blocked in `read`: resizes make hexe redraw, which
        // wakes it to see the stop flag and close its fd.
        let end = Instant::now() + WAIT;
        let (rows, cols) = (self.rows, self.cols);
        let mut grow = true;
        while self.reader.as_ref().is_some_and(|r| !r.is_finished()) {
            assert!(Instant::now() < end, "pty reader never stopped");
            let r = if grow { rows + 1 } else { rows };
            grow = !grow;
            if let Some(m) = &self.master {
                let _ = m.resize(PtySize {
                    rows: r,
                    cols,
                    pixel_width: 0,
                    pixel_height: 0,
                });
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if let Some(r) = self.reader.take() {
            let _ = r.join();
        }
        drop(self.writer.take());
        drop(self.master.take());
    }

    /// The child's pid.
    pub fn pid(&self) -> u32 {
        self.child.process_id().expect("child pid")
    }

    /// Sends signal `name` (`TERM`, `INT`, `HUP`, …) with `kill(1)`.
    pub fn signal(&self, name: &str) {
        let ok = Command::new("kill")
            .args(["-s", name, &self.pid().to_string()])
            .status()
            .is_ok_and(|s| s.success());
        assert!(ok, "kill -s {name} failed");
    }

    /// Waits until `pred` holds for the raw output; panics with
    /// diagnostics after `limit`.
    pub fn wait_until(&mut self, what: &str, limit: Duration, pred: impl Fn(&[u8]) -> bool) {
        let end = Instant::now() + limit;
        while !pred(&self.raw()) {
            if Instant::now() > end {
                panic!("timed out waiting for {what}\n{}", self.diagnose());
            }
            if let Ok(Some(st)) = self.child.try_wait() {
                // One last look: output may have raced the exit.
                std::thread::sleep(Duration::from_millis(100));
                if pred(&self.raw()) {
                    return;
                }
                panic!("hexe exited ({st:?}) before {what}\n{}", self.diagnose());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Waits until the screen shows `text`.
    pub fn wait_for_text(&mut self, text: &str) {
        let rows = self.rows;
        let cols = self.cols;
        self.wait_until(&format!("{text:?} on screen"), WAIT, |raw| {
            let mut p = parser(rows, cols);
            p.process(raw);
            p.screen().contents().contains(text)
        });
    }

    /// Waits until the log file contains `needle`.
    pub fn wait_for_log(&mut self, needle: &str) {
        let end = Instant::now() + WAIT;
        while !self.log().contains(needle) {
            assert!(
                Instant::now() < end,
                "log never said {needle:?}\n{}",
                self.diagnose()
            );
            assert!(
                !matches!(self.child.try_wait(), Ok(Some(_))),
                "hexe exited before logging {needle:?}\n{}",
                self.diagnose()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Waits for the child to exit (killing it after `limit`), then for the
    /// reader to drain the pty.
    pub fn wait_exit(&mut self, limit: Duration) -> Exit {
        let end = Instant::now() + limit;
        let status = loop {
            match self.child.try_wait() {
                Ok(Some(st)) => break st,
                Ok(None) if Instant::now() > end => {
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                    panic!("hexe did not exit within {limit:?}\n{}", self.diagnose());
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(20)),
                Err(e) => panic!("wait: {e}"),
            }
        };
        // The slave closes with the child, so the reader sees EOF/EIO.
        if let Some(r) = self.reader.take() {
            let _ = r.join();
        }
        Exit {
            code: status.exit_code(),
            signal: status.signal().map(str::to_owned),
        }
    }

    /// The run's scratch root (`HOME`; `data/`, `cfg/` and `logs/` below).
    pub fn root(&self) -> &Path {
        self._tmp.path()
    }

    /// Time since spawn.
    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }

    /// All log files of the run, concatenated.
    pub fn log(&self) -> String {
        log_text(&self.logs)
    }

    /// The pty's line discipline flags (`stty -a`), Linux only; `None`
    /// where `stty -F` is unavailable.
    pub fn stty(&self) -> Option<String> {
        let tty = self.master.as_ref()?.tty_name()?;
        let out = Command::new("stty")
            .args(["-a", "-F"])
            .arg(&tty)
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// Screen, tail of the raw stream and the log, for failure messages.
    pub fn diagnose(&self) -> String {
        let raw = self.raw_text();
        let tail: String = {
            let chars: Vec<char> = raw.chars().collect();
            let from = chars.len().saturating_sub(2000);
            chars[from..].iter().collect()
        };
        format!(
            "after {:?}\n--- screen ---\n{}\n--- raw tail ---\n{:?}\n--- log ---\n{}",
            self.elapsed(),
            self.screen_text(),
            tail,
            self.log()
        )
    }
}

/// A VT100 emulator of `rows`x`cols` (at least 1x1), no scrollback.
pub fn parser(rows: u16, cols: u16) -> vt100::Parser {
    let nz = |n: u16| std::num::NonZeroU16::new(n.max(1)).expect("non-zero");
    vt100::Parser::new(nz(rows), nz(cols), 0)
}

impl Drop for PtyRun {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// The log files under `dir`, sorted and concatenated (empty if none).
pub fn log_text(dir: &Path) -> String {
    let Ok(rd) = fs::read_dir(dir) else {
        return String::new();
    };
    let mut files: Vec<PathBuf> = rd
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "log"))
        .collect();
    files.sort();
    files
        .iter()
        .filter_map(|f| fs::read_to_string(f).ok())
        .collect()
}

/// Byte offset of the last occurrence of `needle` in `hay`.
pub fn rfind(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).rposition(|w| w == needle)
}

/// Byte offset of the first occurrence of `needle` in `hay`.
pub fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Asserts the terminal is back to normal: every mode hexe set was reset
/// *after* it was last set, the emulator agrees (main screen, no mouse
/// reporting, no bracketed paste, cursor shown), and — where `stty` works —
/// the line discipline is cooked with echo again.
pub fn assert_restored(run: &PtyRun) {
    let raw = run.raw();
    for (set, reset) in MODES {
        if let Some(s) = rfind(&raw, set.as_bytes()) {
            let r = rfind(&raw, reset.as_bytes());
            assert!(
                r.is_some_and(|r| r > s),
                "{set:?} not reset after it was set\n{}",
                run.diagnose()
            );
        }
    }
    let p = run.screen();
    let s = p.screen();
    assert!(
        !s.alternate_screen(),
        "still on the alternate screen\n{}",
        run.diagnose()
    );
    assert_eq!(
        s.mouse_protocol_mode(),
        vt100::MouseProtocolMode::None,
        "mouse reporting left on\n{}",
        run.diagnose()
    );
    assert!(!s.bracketed_paste(), "bracketed paste left on");
    assert!(!s.hide_cursor(), "cursor left hidden");
    if let Some(stty) = run.stty() {
        let flags: Vec<&str> = stty.split_whitespace().collect();
        for want in ["icanon", "echo", "isig"] {
            assert!(
                flags.contains(&want),
                "line discipline not restored ({want} off): {stty}"
            );
        }
    }
}
