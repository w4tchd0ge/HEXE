//! The system clipboard (E2): where Copy, Cut, Copy URL, Copy as curl and
//! Copy as HTTP request put text, and where Paste (`Ctrl+V`) reads from.
//!
//! # Write chain
//!
//! `[clipboard] backend` picks the sinks ([`plan`]):
//!
//! - **OSC 52** (`auto`, `osc52`): the terminal sets the clipboard from an
//!   escape sequence, so it also works over SSH and inside tmux (with
//!   `set-clipboard on`). The sequence is queued here and written by the
//!   event loop on the UI thread *between* frames ([`Clipboard::take_osc52`]),
//!   never in the middle of a frame's output. Sequences larger than
//!   `osc52_max_bytes` are not sent (many terminals drop them silently);
//!   the copy then stays in hexe and the toast says so.
//! - **Native** (`auto` on a local desktop, `native`): X11 (XWayland on
//!   Wayland), macOS or Windows through `arboard`, behind the
//!   `native-clipboard` cargo feature. Every call runs on one worker thread
//!   ([`NativeClipboard`]): an X11 round trip can stall, and the UI thread
//!   never waits on it. A failure comes back as a [`ClipboardEvent`] and
//!   turns the native clipboard off for the session.
//! - **Internal**: hexe always keeps its own copy, the fallback for paste.
//!
//! # Paste
//!
//! Paste reads the native clipboard when it is in use (asynchronously: the
//! text arrives as [`ClipboardEvent::Pasted`] and is applied as a bracketed
//! paste would be), else hexe's own copy. hexe never asks the terminal for
//! its clipboard with an OSC 52 read: a terminal that answers would hand
//! any program in the tty the user's clipboard, so text from other programs
//! is pasted with the terminal's own paste (bracketed paste).

use std::fmt;

use hexe_core::transmuter::{Base64Variant, Transform};
use tokio::sync::mpsc;

use crate::config::{ClipboardBackend, ClipboardConfig};
use crate::toast::ToastLevel;

/// Toast when there is nothing to paste (44 cells).
pub const NOTHING_TO_PASTE: &str = "Nothing to paste · use your terminal's paste";
/// Widest clipboard toast, in cells (shell spec section 5): it fits the
/// status bar at 80 columns beside the tool name and the intercept state.
pub const TOAST_MAX: u16 = 44;

/// What the environment offers, for [`plan`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Env {
    /// Running over SSH: a native clipboard would be the remote machine's.
    pub ssh: bool,
    /// A desktop session is reachable (X11 `DISPLAY`; always on macOS and
    /// Windows).
    pub display: bool,
    /// Built with the `native-clipboard` feature.
    pub native_built: bool,
}

impl Env {
    /// The environment of this process.
    pub fn detect() -> Self {
        let set = |k: &str| std::env::var_os(k).is_some_and(|v| !v.is_empty());
        Self {
            ssh: set("SSH_CONNECTION") || set("SSH_TTY") || set("SSH_CLIENT"),
            // Only X11 is built in (no Wayland data-control): a Wayland
            // session reaches it through XWayland's DISPLAY.
            display: cfg!(any(target_os = "macos", windows)) || set("DISPLAY"),
            native_built: cfg!(feature = "native-clipboard"),
        }
    }
}

/// Which sinks a copy goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    /// Send an OSC 52 sequence.
    pub osc52: bool,
    /// Write the native clipboard (and read it for paste).
    pub native: bool,
}

/// The sinks for `backend` in `env`.
pub fn plan(backend: ClipboardBackend, env: Env) -> Plan {
    match backend {
        ClipboardBackend::Auto => Plan {
            osc52: true,
            native: env.native_built && env.display && !env.ssh,
        },
        ClipboardBackend::Osc52 => Plan {
            osc52: true,
            native: false,
        },
        ClipboardBackend::Native => Plan {
            osc52: false,
            native: env.native_built,
        },
        ClipboardBackend::Internal => Plan {
            osc52: false,
            native: false,
        },
    }
}

/// The OSC 52 sequence setting the clipboard to `text`:
/// `ESC ] 52 ; c ; <base64> BEL`.
pub fn osc52(text: &str) -> Vec<u8> {
    let b64 = Transform::Base64Encode {
        variant: Base64Variant::Standard,
    }
    .apply(text.as_bytes())
    // Encoding never fails; an empty payload clears nothing harmful.
    .unwrap_or_default();
    let mut seq = Vec::with_capacity(b64.len() + 8);
    seq.extend_from_slice(b"\x1b]52;c;");
    seq.extend_from_slice(&b64);
    seq.push(0x07);
    seq
}

/// Length of [`osc52`]`(text)` for a text of `len` bytes, without encoding
/// it: 7 bytes of `ESC ] 52 ; c ;`, padded base64, one BEL.
pub fn osc52_len(len: usize) -> usize {
    len.div_ceil(3).saturating_mul(4).saturating_add(8)
}

/// How far a copy got, for its toast.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Copied {
    /// Handed to the system clipboard (OSC 52 and/or native).
    System,
    /// The session's first copy whose only system sink is OSC 52: said
    /// once, since hexe cannot know whether the terminal took it.
    ViaOsc52,
    /// The backend is `internal`: hexe's clipboard only, by choice.
    HexeOnly,
    /// Over `osc52_max_bytes` with no native clipboard: hexe only.
    TooLarge,
    /// `backend = "native"` but there is none (not built, or failed).
    NoNative,
}

impl Copied {
    /// Toast text and level for `verb` (`Copied`, `Cut`) `what` (`URL`,
    /// `curl command`), per the shell spec section 5 table; at most
    /// [`TOAST_MAX`] cells (a `what` too long for the suffix is left out).
    pub fn toast(self, verb: &str, what: &str) -> (String, ToastLevel) {
        // `<verb> <what> · <how>`, or `<verb> <short>` when that is too wide.
        let fit = |how: &str, short: &str| {
            let full = format!("{verb} {what} · {how}");
            if crate::ui::width(&full) <= TOAST_MAX {
                full
            } else {
                format!("{verb} {short}")
            }
        };
        match self {
            Copied::System => (format!("{verb} {what}"), ToastLevel::Success),
            // Info, no ✓: OSC 52 has no acknowledgement.
            Copied::ViaOsc52 => (
                fit("via terminal (OSC 52)", "via terminal (OSC 52)"),
                ToastLevel::Info,
            ),
            // QA-2940: a `what` that says something about the copy
            // (`selection (decoded view)`) keeps its words before the
            // fallback's: the shorter suffix first, then the short form.
            Copied::HexeOnly => {
                let full = format!("{verb} {what} · hexe clipboard only");
                let mid = format!("{verb} {what} · hexe only");
                let text = if crate::ui::width(&full) <= TOAST_MAX {
                    full
                } else if crate::ui::width(&mid) <= TOAST_MAX {
                    mid
                } else {
                    format!("{verb} to hexe clipboard only")
                };
                (text, ToastLevel::Success)
            }
            Copied::TooLarge => (
                format!("{verb} to hexe only · too big for OSC 52"),
                ToastLevel::Warn,
            ),
            Copied::NoNative => (
                "No native clipboard · copied to hexe only".to_owned(),
                ToastLevel::Warn,
            ),
        }
    }
}

/// What a paste request does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Paste {
    /// Paste this text now.
    Now(String),
    /// The native clipboard is being read; a [`ClipboardEvent`] follows.
    Pending,
    /// Nothing to paste.
    Empty,
}

/// What the native clipboard worker reports back to the event loop.
#[derive(Debug, Clone, PartialEq, Eq)]
// Only the worker (`native-clipboard`) and tests construct these.
#[cfg_attr(not(feature = "native-clipboard"), allow(dead_code))]
pub enum ClipboardEvent {
    /// A read finished with this text.
    Pasted(String),
    /// A read failed.
    ReadFailed(String),
    /// A write failed.
    WriteFailed(String),
}

/// A native clipboard whose calls run off the UI thread; results and
/// failures arrive as [`ClipboardEvent`]s.
pub trait NativeClipboard: fmt::Debug + Send {
    /// Queues a write of `text`; false if the worker is gone.
    fn write(&mut self, text: String) -> bool;
    /// Queues a read; false if the worker is gone.
    fn read(&mut self) -> bool;
}

/// Makes the native clipboard on first use (`None`: unavailable).
pub type NativeFactory =
    fn(Option<mpsc::UnboundedSender<ClipboardEvent>>) -> Option<Box<dyn NativeClipboard>>;

/// The native clipboard's state.
#[derive(Debug)]
enum NativeSlot {
    /// Not needed yet.
    Untried,
    /// Running.
    Ready(Box<dyn NativeClipboard>),
    /// Unavailable or failed; not tried again this session.
    Off,
}

/// The clipboard: config, hexe's own copy, the queued OSC 52 sequence and
/// the native worker. See the [module docs](self).
#[derive(Debug)]
pub struct Clipboard {
    config: ClipboardConfig,
    env: Env,
    internal: Option<String>,
    pending_osc52: Vec<u8>,
    native: NativeSlot,
    factory: NativeFactory,
    events: Option<mpsc::UnboundedSender<ClipboardEvent>>,
    /// The first OSC 52-only copy has been announced ([`Copied::ViaOsc52`]).
    told_osc52: bool,
}

impl Default for Clipboard {
    /// Internal only, no environment: what tests and a state without a
    /// config get.
    fn default() -> Self {
        Self::new(
            ClipboardConfig {
                backend: ClipboardBackend::Internal,
                ..ClipboardConfig::default()
            },
            Env::default(),
        )
    }
}

impl Clipboard {
    /// A clipboard for `config` in `env`, with the built-in native backend.
    pub fn new(config: ClipboardConfig, env: Env) -> Self {
        Self {
            config,
            env,
            internal: None,
            pending_osc52: Vec::new(),
            native: NativeSlot::Untried,
            factory: native::spawn,
            events: None,
            told_osc52: false,
        }
    }

    /// Uses `factory` for the native clipboard (tests inject fakes).
    #[allow(dead_code)] // tests
    pub fn with_native(mut self, factory: NativeFactory) -> Self {
        self.factory = factory;
        self.native = NativeSlot::Untried;
        self
    }

    /// Where native results go (the event loop's channel).
    pub fn set_events(&mut self, events: mpsc::UnboundedSender<ClipboardEvent>) {
        self.events = Some(events);
    }

    /// Applies a reloaded `[clipboard]` section. A native clipboard turned
    /// off by a failure stays off.
    pub fn set_config(&mut self, config: ClipboardConfig) {
        self.config = config;
    }

    /// The active sinks.
    pub fn plan(&self) -> Plan {
        plan(self.config.backend, self.env)
    }

    /// hexe's own copy.
    #[allow(dead_code)] // tests; Settings (J2) shows it
    pub fn internal(&self) -> Option<&str> {
        self.internal.as_deref()
    }

    /// The native clipboard, started on first use; `None` if unavailable.
    fn native(&mut self) -> Option<&mut Box<dyn NativeClipboard>> {
        if matches!(self.native, NativeSlot::Untried) {
            self.native = match (self.factory)(self.events.clone()) {
                Some(n) => NativeSlot::Ready(n),
                None => NativeSlot::Off,
            };
        }
        match &mut self.native {
            NativeSlot::Ready(n) => Some(n),
            _ => None,
        }
    }

    /// Copies `text` along the write chain.
    pub fn copy(&mut self, text: String) -> Copied {
        crate::editor::vim::forget_deleted();
        let plan = self.plan();
        let mut system = false;
        let mut osc52_only = false;
        if plan.native {
            let written = self.native().is_some_and(|n| n.write(text.clone()));
            if !written {
                self.native = NativeSlot::Off;
            }
            system |= written;
        }
        let mut too_large = false;
        if plan.osc52 {
            // Checked before encoding: a "Select all, Copy" of a large
            // response must not base64 megabytes on the UI thread only to
            // throw them away.
            if osc52_len(text.len()) <= self.config.osc52_max_bytes {
                // Only the newest copy matters if several land in one batch.
                self.pending_osc52 = osc52(&text);
                osc52_only = !system;
                system = true;
            } else {
                // A big copy also drops an older one still queued.
                self.pending_osc52.clear();
                too_large = true;
            }
        }
        self.internal = Some(text);
        match self.config.backend {
            _ if osc52_only && !self.told_osc52 => {
                self.told_osc52 = true;
                Copied::ViaOsc52
            }
            _ if system => Copied::System,
            ClipboardBackend::Internal => Copied::HexeOnly,
            _ if too_large => Copied::TooLarge,
            ClipboardBackend::Native => Copied::NoNative,
            // Auto and OSC 52 always send something unless too large.
            ClipboardBackend::Auto | ClipboardBackend::Osc52 => Copied::HexeOnly,
        }
    }

    /// Forgets that the first OSC 52-only copy was announced, so the next
    /// one is: for a caller that showed a more important toast instead.
    pub fn unannounce_osc52(&mut self) {
        self.told_osc52 = false;
    }

    /// The OSC 52 bytes to write before the next frame, if any.
    pub fn take_osc52(&mut self) -> Option<Vec<u8>> {
        (!self.pending_osc52.is_empty()).then(|| std::mem::take(&mut self.pending_osc52))
    }

    /// Starts a paste: from the native clipboard when it is in use, else
    /// from hexe's copy.
    pub fn paste(&mut self) -> Paste {
        if self.plan().native {
            if self.native().is_some_and(|n| n.read()) {
                return Paste::Pending;
            }
            self.native = NativeSlot::Off;
        }
        self.internal_paste()
    }

    /// hexe's own copy as a paste.
    pub fn internal_paste(&self) -> Paste {
        match &self.internal {
            Some(t) if !t.is_empty() => Paste::Now(t.clone()),
            _ => Paste::Empty,
        }
    }

    /// Records a native failure: the native clipboard is off for the rest
    /// of the session. True the first time (worth one toast).
    pub fn native_failed(&mut self) -> bool {
        let first = !matches!(self.native, NativeSlot::Off);
        self.native = NativeSlot::Off;
        first
    }
}

/// The `arboard` worker thread.
#[cfg(feature = "native-clipboard")]
mod native {
    use std::sync::mpsc as std_mpsc;

    use tokio::sync::mpsc;

    use super::{ClipboardEvent, NativeClipboard};

    enum Req {
        Write(String),
        Read,
    }

    /// Handle on the worker; requests queue in order.
    #[derive(Debug)]
    struct Worker {
        tx: std_mpsc::Sender<Req>,
    }

    impl std::fmt::Debug for Req {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self {
                Req::Write(t) => write!(f, "Write({} bytes)", t.len()),
                Req::Read => f.write_str("Read"),
            }
        }
    }

    impl NativeClipboard for Worker {
        fn write(&mut self, text: String) -> bool {
            self.tx.send(Req::Write(text)).is_ok()
        }
        fn read(&mut self) -> bool {
            self.tx.send(Req::Read).is_ok()
        }
    }

    /// Starts the worker thread (the clipboard itself opens on its first
    /// request, there).
    pub(super) fn spawn(
        events: Option<mpsc::UnboundedSender<ClipboardEvent>>,
    ) -> Option<Box<dyn NativeClipboard>> {
        let (tx, rx) = std_mpsc::channel::<Req>();
        let spawned = std::thread::Builder::new()
            .name("hexe-clipboard".into())
            .spawn(move || run(&rx, events.as_ref()));
        match spawned {
            Ok(_) => Some(Box::new(Worker { tx })),
            Err(e) => {
                tracing::warn!(error = %e, "native clipboard thread not started");
                None
            }
        }
    }

    fn run(rx: &std_mpsc::Receiver<Req>, events: Option<&mpsc::UnboundedSender<ClipboardEvent>>) {
        let send = |ev: ClipboardEvent| {
            if let Some(tx) = events {
                let _ = tx.send(ev);
            }
        };
        let mut clipboard: Option<arboard::Clipboard> = None;
        while let Ok(req) = rx.recv() {
            if clipboard.is_none() {
                match arboard::Clipboard::new() {
                    Ok(c) => clipboard = Some(c),
                    Err(e) => {
                        tracing::warn!(error = %e, "native clipboard unavailable");
                        let e = e.to_string();
                        send(match req {
                            Req::Write(_) => ClipboardEvent::WriteFailed(e),
                            Req::Read => ClipboardEvent::ReadFailed(e),
                        });
                        continue;
                    }
                }
            }
            let Some(c) = clipboard.as_mut() else {
                continue;
            };
            match req {
                Req::Write(text) => {
                    if let Err(e) = c.set_text(text) {
                        tracing::warn!(error = %e, "native clipboard write failed");
                        send(ClipboardEvent::WriteFailed(e.to_string()));
                    }
                }
                Req::Read => match c.get_text() {
                    Ok(text) => send(ClipboardEvent::Pasted(text)),
                    // Non-text content reads as "nothing to paste".
                    Err(arboard::Error::ContentNotAvailable) => {
                        send(ClipboardEvent::Pasted(String::new()));
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "native clipboard read failed");
                        send(ClipboardEvent::ReadFailed(e.to_string()));
                    }
                },
            }
        }
    }
}

/// Without the `native-clipboard` feature there is no native clipboard.
#[cfg(not(feature = "native-clipboard"))]
mod native {
    use tokio::sync::mpsc;

    use super::{ClipboardEvent, NativeClipboard};

    /// Always unavailable.
    pub(super) fn spawn(
        _events: Option<mpsc::UnboundedSender<ClipboardEvent>>,
    ) -> Option<Box<dyn NativeClipboard>> {
        None
    }
}

#[cfg(test)]
mod app_tests;

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    const DESKTOP: Env = Env {
        ssh: false,
        display: true,
        native_built: true,
    };

    fn config(backend: ClipboardBackend) -> ClipboardConfig {
        ClipboardConfig {
            backend,
            ..ClipboardConfig::default()
        }
    }

    /// What fake native clipboards saw, shared across instances (factories
    /// are plain `fn`s); each test uses its own log via a thread-local.
    #[derive(Debug, Default)]
    struct Log {
        writes: Vec<String>,
        reads: usize,
    }

    thread_local! {
        static LOG: Arc<Mutex<Log>> = Arc::new(Mutex::new(Log::default()));
    }

    fn log() -> Arc<Mutex<Log>> {
        LOG.with(Arc::clone)
    }

    #[derive(Debug)]
    struct Fake {
        log: Arc<Mutex<Log>>,
        alive: bool,
    }

    impl NativeClipboard for Fake {
        fn write(&mut self, text: String) -> bool {
            if let Ok(mut l) = self.log.lock() {
                l.writes.push(text);
            }
            self.alive
        }
        fn read(&mut self) -> bool {
            if let Ok(mut l) = self.log.lock() {
                l.reads += 1;
            }
            self.alive
        }
    }

    fn fake(_: Option<mpsc::UnboundedSender<ClipboardEvent>>) -> Option<Box<dyn NativeClipboard>> {
        Some(Box::new(Fake {
            log: log(),
            alive: true,
        }))
    }

    fn dead(_: Option<mpsc::UnboundedSender<ClipboardEvent>>) -> Option<Box<dyn NativeClipboard>> {
        Some(Box::new(Fake {
            log: log(),
            alive: false,
        }))
    }

    fn missing(
        _: Option<mpsc::UnboundedSender<ClipboardEvent>>,
    ) -> Option<Box<dyn NativeClipboard>> {
        None
    }

    /// Decodes an OSC 52 sequence back to its text.
    fn decode(seq: &[u8]) -> String {
        let body = seq
            .strip_prefix(b"\x1b]52;c;")
            .and_then(|s| s.strip_suffix(b"\x07"))
            .unwrap_or_else(|| panic!("not an OSC 52 sequence: {seq:?}"));
        let raw = Transform::Base64Decode
            .apply(body)
            .unwrap_or_else(|e| panic!("{e}"));
        String::from_utf8(raw).unwrap_or_else(|e| panic!("{e}"))
    }

    #[test]
    fn osc52_encodes_text_as_base64_with_bel() {
        assert_eq!(osc52("hi"), b"\x1b]52;c;aGk=\x07");
        assert_eq!(osc52(""), b"\x1b]52;c;\x07");
        for text in [
            "curl 'https://a.test/?q=1' -H 'X: é'",
            "line\r\nnext\0",
            "日本",
        ] {
            assert_eq!(decode(&osc52(text)), text);
        }
        // Nothing in the sequence can end it early or start another one.
        let seq = osc52("\x1b]52;c;evil\x07\x1b\\");
        let inner = &seq[7..seq.len() - 1];
        assert!(inner
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(b)));
    }

    #[test]
    fn plans_per_backend_and_environment() {
        let p = |b, env| plan(b, env);
        assert_eq!(
            p(ClipboardBackend::Auto, DESKTOP),
            Plan {
                osc52: true,
                native: true
            }
        );
        // Over SSH the native clipboard would be the remote one.
        let ssh = Env {
            ssh: true,
            ..DESKTOP
        };
        assert!(!p(ClipboardBackend::Auto, ssh).native);
        assert!(p(ClipboardBackend::Auto, ssh).osc52);
        // Headless, or built without the feature: OSC 52 only.
        let headless = Env {
            display: false,
            ..DESKTOP
        };
        assert!(!p(ClipboardBackend::Auto, headless).native);
        let unbuilt = Env {
            native_built: false,
            ..DESKTOP
        };
        assert!(!p(ClipboardBackend::Auto, unbuilt).native);
        assert_eq!(
            p(ClipboardBackend::Osc52, DESKTOP),
            Plan {
                osc52: true,
                native: false
            }
        );
        // `native` is honoured even over SSH (the user asked for it).
        assert_eq!(
            p(ClipboardBackend::Native, ssh),
            Plan {
                osc52: false,
                native: true
            }
        );
        assert_eq!(
            p(ClipboardBackend::Internal, DESKTOP),
            Plan {
                osc52: false,
                native: false
            }
        );
    }

    #[test]
    fn auto_writes_osc52_and_native_and_keeps_a_copy() {
        let mut c = Clipboard::new(config(ClipboardBackend::Auto), DESKTOP).with_native(fake);
        assert_eq!(c.copy("https://a.test/".into()), Copied::System);
        let seq = c.take_osc52().unwrap_or_else(|| panic!("no OSC 52"));
        assert_eq!(decode(&seq), "https://a.test/");
        assert_eq!(c.take_osc52(), None, "sent once");
        assert_eq!(c.internal(), Some("https://a.test/"));
        let l = log();
        let l = l.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(l.writes, ["https://a.test/"]);
    }

    /// UX E2 (shell spec section 5): the first copy whose only system
    /// sink is OSC 52 says how it travelled, at Info; later ones are short.
    #[test]
    fn the_first_osc52_only_copy_says_so_once() {
        let mut c = Clipboard::new(config(ClipboardBackend::Osc52), DESKTOP);
        assert_eq!(c.copy("one".into()), Copied::ViaOsc52);
        assert_eq!(
            Copied::ViaOsc52.toast("Copied", "URL"),
            (
                "Copied URL · via terminal (OSC 52)".to_owned(),
                ToastLevel::Info
            )
        );
        assert_eq!(c.copy("two".into()), Copied::System);
        // Too large is not an OSC 52 copy and does not use up the note.
        let mut c = Clipboard::new(
            ClipboardConfig {
                backend: ClipboardBackend::Osc52,
                osc52_max_bytes: 64,
            },
            DESKTOP,
        );
        assert_eq!(c.copy("x".repeat(100)), Copied::TooLarge);
        assert_eq!(c.copy("y".into()), Copied::ViaOsc52);
        // A caller that toasted something else instead gives it back.
        c.unannounce_osc52();
        assert_eq!(c.copy("z".into()), Copied::ViaOsc52);
        // Auto over SSH: OSC 52 only too.
        let ssh = Env {
            ssh: true,
            ..DESKTOP
        };
        let mut c = Clipboard::new(config(ClipboardBackend::Auto), ssh).with_native(fake);
        assert_eq!(c.copy("a".into()), Copied::ViaOsc52);
        assert_eq!(c.copy("b".into()), Copied::System);
        // With a native clipboard written too, there is nothing to say.
        let mut c = Clipboard::new(config(ClipboardBackend::Auto), DESKTOP).with_native(fake);
        assert_eq!(c.copy("a".into()), Copied::System);
        // A dead native worker leaves OSC 52 as the only sink.
        let mut c = Clipboard::new(config(ClipboardBackend::Auto), DESKTOP).with_native(dead);
        assert_eq!(c.copy("a".into()), Copied::ViaOsc52);
    }

    #[test]
    fn only_the_newest_copy_of_a_batch_is_sent() {
        let mut c = Clipboard::new(config(ClipboardBackend::Osc52), DESKTOP);
        c.copy("one".into());
        c.copy("two".into());
        let seq = c.take_osc52().unwrap_or_else(|| panic!("no OSC 52"));
        assert_eq!(decode(&seq), "two");
    }

    #[test]
    fn copies_over_the_osc52_cap_stay_in_hexe_with_a_warning() {
        let cfg = ClipboardConfig {
            backend: ClipboardBackend::Osc52,
            osc52_max_bytes: 1024,
        };
        let mut c = Clipboard::new(cfg, DESKTOP);
        // 760 bytes of text is 1016 bytes of base64 + 8 framing: just in.
        assert_eq!(c.copy("a".repeat(759)), Copied::ViaOsc52);
        assert!(c.take_osc52().is_some_and(|s| s.len() <= 1024));
        assert_eq!(c.copy("a".repeat(800)), Copied::TooLarge);
        assert_eq!(c.take_osc52(), None);
        assert_eq!(c.internal().map(str::len), Some(800));
        let (text, level) = Copied::TooLarge.toast("Copied", "x");
        assert_eq!(level, ToastLevel::Warn);
        assert_eq!(text, "Copied to hexe only · too big for OSC 52");
        // The verb is the one used (UX E2).
        let (text, _) = Copied::TooLarge.toast("Cut", "selection");
        assert_eq!(text, "Cut to hexe only · too big for OSC 52");
        // With a native clipboard the big copy still reaches the system.
        let mut c = Clipboard::new(cfg, DESKTOP).with_native(fake);
        let mut cfg = cfg;
        cfg.backend = ClipboardBackend::Auto;
        c.set_config(cfg);
        assert_eq!(c.copy("b".repeat(5000)), Copied::System);
        assert_eq!(c.take_osc52(), None);
    }

    /// The cap is checked from the length alone (no encoding of copies
    /// that are then dropped); the prediction must match exactly.
    #[test]
    fn osc52_len_predicts_the_sequence_length() {
        for n in 0..64 {
            let text = "é".repeat(n / 2) + "a".repeat(n % 2).as_str();
            assert_eq!(osc52_len(text.len()), osc52(&text).len(), "{n}");
        }
        assert_eq!(osc52_len(usize::MAX), usize::MAX, "saturates");
    }

    /// Regression (E2 review): a too-large copy after a small one in the
    /// same batch must not leave the small one queued, or the terminal's
    /// clipboard would get the stale text while the toast says the big
    /// one stayed in hexe.
    #[test]
    fn a_too_large_copy_drops_an_older_queued_sequence() {
        let cfg = ClipboardConfig {
            backend: ClipboardBackend::Osc52,
            osc52_max_bytes: 1024,
        };
        let mut c = Clipboard::new(cfg, DESKTOP);
        assert_eq!(c.copy("small".into()), Copied::ViaOsc52);
        assert_eq!(c.copy("b".repeat(4096)), Copied::TooLarge);
        assert_eq!(c.take_osc52(), None);
    }

    #[test]
    fn internal_and_missing_native_fall_back_to_hexe() {
        let mut c = Clipboard::new(config(ClipboardBackend::Internal), DESKTOP).with_native(fake);
        assert_eq!(c.copy("x".into()), Copied::HexeOnly);
        assert_eq!(c.take_osc52(), None);
        assert_eq!(c.paste(), Paste::Now("x".into()));
        let mut c = Clipboard::new(config(ClipboardBackend::Native), DESKTOP).with_native(missing);
        assert_eq!(c.copy("y".into()), Copied::NoNative);
        assert_eq!(c.paste(), Paste::Now("y".into()));
        // A worker that is gone counts as missing, and is not retried.
        let mut c = Clipboard::new(config(ClipboardBackend::Native), DESKTOP).with_native(dead);
        assert_eq!(c.copy("z".into()), Copied::NoNative);
        assert_eq!(c.paste(), Paste::Now("z".into()));
    }

    #[test]
    fn paste_reads_native_when_in_use_else_hexes_copy() {
        let mut c = Clipboard::new(config(ClipboardBackend::Auto), DESKTOP).with_native(fake);
        assert_eq!(c.paste(), Paste::Pending);
        assert_eq!(
            log().lock().unwrap_or_else(|e| e.into_inner()).reads,
            1,
            "read requested"
        );
        // After a failure the session falls back to hexe's copy.
        assert!(c.native_failed());
        assert!(!c.native_failed(), "toasted once");
        assert_eq!(c.paste(), Paste::Empty);
        c.copy("kept".into());
        assert_eq!(c.paste(), Paste::Now("kept".into()));
        // OSC 52 only: never asks the terminal, pastes hexe's copy.
        let mut c = Clipboard::new(config(ClipboardBackend::Osc52), DESKTOP);
        assert_eq!(c.paste(), Paste::Empty);
        c.copy(String::new());
        assert_eq!(c.paste(), Paste::Empty, "an empty copy is nothing");
    }

    /// Every `<what>` hexe passes to a copy (`AppRequest::Copy` and the
    /// app's own copies), so the toast test covers them all.
    const WHATS: &[&str] = &[
        "selection",
        "URL",
        "curl command",
        "HTTP request",
        "payload",
        crate::tools::oracle::text::COPIED,
        crate::tools::oracle::text::COPIED_URL,
        crate::tools::oracle::text::COPIED_ROW,
        crate::tools::oracle::text::COPIED_CUSTOM,
    ];

    #[test]
    fn toasts_fit_44_cells() {
        for what in WHATS {
            for c in [
                Copied::System,
                Copied::ViaOsc52,
                Copied::HexeOnly,
                Copied::TooLarge,
                Copied::NoNative,
            ] {
                for verb in ["Copied", "Cut"] {
                    let (text, _) = c.toast(verb, what);
                    assert!(crate::ui::width(&text) <= TOAST_MAX, "{text}");
                    assert!(text.starts_with(verb) || c == Copied::NoNative, "{text}");
                }
            }
            // The `what`s of the spec table keep the full wording.
            if crate::ui::width(what) <= 12 {
                let (text, _) = Copied::ViaOsc52.toast("Copied", what);
                assert!(text.contains(what), "{text}");
            }
        }
        assert!(crate::ui::width(NOTHING_TO_PASTE) <= TOAST_MAX);
    }
}
