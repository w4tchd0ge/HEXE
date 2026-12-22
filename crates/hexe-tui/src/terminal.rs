//! Terminal lifecycle: raw mode, alternate screen, mouse capture and friends.
//!
//! [`TerminalGuard`] owns every terminal mode hexe switches on and restores
//! them on `Drop`. [`install_panic_hook`] restores the terminal before the
//! panic message is printed, so a crash never leaves the user's shell broken.
//! [`restore`] is idempotent: the guard, the panic hook and [`Handover::suspend`]
//! may all call it and only the first call after setup does any work.
//!
//! The panic hook also raises a process-wide flag ([`panicked`]) so the event
//! loop notices a panic on *another* thread (e.g. a spawned engine task),
//! whose terminal has just been restored under it, and exits non-zero.
//!
//! Capability probes (kitty keyboard, background colour) never block setup
//! or the first frame: see [`probe`] for the design.
//!
//! The window title (`docs/ux/projects.md` §7) is owned here too:
//! [`TerminalGuard::set_title`] saves the terminal's title on its title
//! stack (`CSI 22;2t`) and sets ours (OSC 2); [`restore`] pops it back
//! (`CSI 23;2t`), so the guard's `Drop`, the panic hook, a hand-over to the
//! external editor and the restart into another project all put the user's
//! title back. Terminals without a title stack ignore both.
//!
//! Pointer motion (E5): crossterm's mouse capture asks for any-motion
//! tracking (`?1003h`), which hover needs. With `[mouse] hover = false`
//! ([`set_motion_tracking`], [`TerminalGuard::set_motion`]) hexe steps
//! back to button-event tracking (`?1003l` then `?1002h`: drags still
//! report, bare motion does not). Restoring turns every mouse mode off
//! either way.

pub mod clamp;
pub mod decode;
pub mod probe;
pub mod profile;
pub mod raw_paste;
pub mod reader;
pub mod sgr;
pub mod tmux;

use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, Once, OnceLock};

use tokio::sync::Notify;

use crossterm::event::{
    DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste,
    EnableFocusChange, EnableMouseCapture, PopKeyboardEnhancementFlags,
};
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use crossterm::{cursor, execute};

/// True while terminal modes are switched on and need restoring.
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// True if we pushed kitty keyboard enhancement flags that must be popped.
static KEYBOARD_PUSHED: AtomicBool = AtomicBool::new(false);
/// True if we saved the terminal's title (`CSI 22;2t`) and must restore it.
static TITLE_PUSHED: AtomicBool = AtomicBool::new(false);
/// Our window title (sanitized), set again after a hand-over.
static TITLE: Mutex<Option<String>> = Mutex::new(None);
static PANIC_HOOK: Once = Once::new();
/// Set by the panic hook; polled by the event loop.
static PANICKED: AtomicBool = AtomicBool::new(false);
/// Set at the very end of the panic hook, after the crash report and the final
/// stderr line are written. The background-panic path waits for it so the
/// process never exits before the panic message is flushed (QA-23).
static HOOK_FINISHED: AtomicBool = AtomicBool::new(false);
/// Whether any-motion mouse tracking is wanted (hover, E5); read by every
/// (re-)entry of the modes.
static MOTION: AtomicBool = AtomicBool::new(true);
/// Kitty graphics pictures were written (R3): 0 none, 1 plain, 2 through
/// tmux passthrough. [`restore`] then deletes them before leaving the
/// alternate screen, so none outlives hexe (also after a panic, when the
/// image layer's own bookkeeping is out of reach).
static KITTY_PICTURES: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Records that kitty pictures were written (`tmux`: wrapped for
/// passthrough), for [`restore`].
pub fn note_kitty_pictures(tmux: bool) {
    KITTY_PICTURES.fetch_max(if tmux { 2 } else { 1 }, Ordering::SeqCst);
}

/// Most virtual kitty images remembered for [`restore`] (far more than a
/// screen shows at once; one past that would stay in the terminal's image
/// cache until it evicts it).
const KITTY_VIRTUAL_SLOTS: usize = 32;
/// kitty images transmitted with a virtual placement (shown through
/// Unicode placeholders): the id, plus [`VIRTUAL_TMUX`] when it was sent
/// through tmux passthrough; 0: free slot. "Delete all placements" never
/// touches those, so [`restore`] deletes them one by one. Atomics, not the
/// image layer's list, so the panic hook can read them.
static KITTY_VIRTUAL: [std::sync::atomic::AtomicU64; KITTY_VIRTUAL_SLOTS] =
    [const { std::sync::atomic::AtomicU64::new(0) }; KITTY_VIRTUAL_SLOTS];
/// The bit of a [`KITTY_VIRTUAL`] slot that says "through tmux".
const VIRTUAL_TMUX: u64 = 1 << 32;

/// Records that kitty image `id` was transmitted with a virtual placement
/// (`tmux`: wrapped for passthrough), for [`restore`].
pub fn note_kitty_virtual(id: u32, tmux: bool) {
    if id == 0 {
        return;
    }
    forget_kitty_virtual(id);
    let entry = u64::from(id) | if tmux { VIRTUAL_TMUX } else { 0 };
    for slot in &KITTY_VIRTUAL {
        if slot
            .compare_exchange(0, entry, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            return;
        }
    }
}

/// Image `id` was deleted: [`restore`] need not.
pub fn forget_kitty_virtual(id: u32) {
    for slot in &KITTY_VIRTUAL {
        for entry in [u64::from(id), u64::from(id) | VIRTUAL_TMUX] {
            let _ = slot.compare_exchange(entry, 0, Ordering::SeqCst, Ordering::SeqCst);
        }
    }
}

/// Deletes every kitty placement on the (alternate) screen and frees its
/// data: all of them are hexe's.
fn kitty_delete_all(tmux: bool) -> Vec<u8> {
    crate::render_view::image::kitty::wrap(b"\x1b_Ga=d,d=A,q=2\x1b\\", tmux)
}

/// Result of the one-time kitty keyboard capability probe ([`probe`]).
/// Cached because re-querying while the reader is alive would race it for the
/// reply; [`Handover::resume`] reuses it. Settable (not a `OnceLock`) so a
/// kitty reply that arrives *after* the probe window can still turn
/// enhancement on (QA-941).
static KEYBOARD_ENHANCED: AtomicBool = AtomicBool::new(false);
/// Notified when the terminal's kitty keyboard reply arrives after the probe
/// window (QA-941), so the event loop pushes the enhancement flags then.
static LATE_KITTY: OnceLock<Notify> = OnceLock::new();

/// The [`Notify`] signalled by [`note_late_kitty_keyboard_reply`] and awaited
/// by [`late_kitty_keyboard_reply`].
fn late_kitty_notify() -> &'static Notify {
    LATE_KITTY.get_or_init(Notify::new)
}

/// Records (from the input reader, on any thread) that the terminal answered
/// the kitty keyboard query after the probe gave up, and wakes the event loop
/// to push the enhancement flags (QA-941).
pub fn note_late_kitty_keyboard_reply() {
    late_kitty_notify().notify_one();
}

/// Resolves when a late kitty keyboard reply has been seen (QA-941); never on
/// a terminal that does not support it.
pub async fn late_kitty_keyboard_reply() {
    late_kitty_notify().notified().await;
}

/// The size queries sent again after a resize (renderer audit D2): cell
/// size (`CSI 16 t`), then text-area pixels (`CSI 14 t`). Their answers
/// come back through the input reader ([`size_reports`]).
pub const SIZE_QUERIES: &[u8] = b"\x1b[16t\x1b[14t";

/// Size reports the input reader decoded and the event loop has not taken.
static SIZE_REPORTS: Mutex<Vec<decode::SizeReport>> = Mutex::new(Vec::new());
/// Notified when [`SIZE_REPORTS`] got something.
static SIZE_NOTIFY: OnceLock<Notify> = OnceLock::new();

/// Most reports kept for the event loop (a terminal that floods them
/// cannot grow the list).
const MAX_SIZE_REPORTS: usize = 16;

/// Hands size reports from the input reader (any thread) to the event
/// loop and wakes it.
pub fn note_size_reports(reports: Vec<decode::SizeReport>) {
    if reports.is_empty() {
        return;
    }
    {
        let mut held = SIZE_REPORTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        held.extend(reports);
        let over = held.len().saturating_sub(MAX_SIZE_REPORTS);
        held.drain(..over);
    }
    SIZE_NOTIFY.get_or_init(Notify::new).notify_one();
}

/// Resolves with the size reports seen since the last call, oldest first;
/// never on a terminal that answers none.
pub async fn size_reports() -> Vec<decode::SizeReport> {
    loop {
        SIZE_NOTIFY.get_or_init(Notify::new).notified().await;
        let taken = std::mem::take(
            &mut *SIZE_REPORTS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        if !taken.is_empty() {
            return taken;
        }
    }
}

/// The tty's own pixel size (`TIOCGWINSZ` `ws_xpixel` × `ws_ypixel`), when
/// the terminal fills it in; `None` for zeros (most ssh sessions) or off
/// unix. One ioctl, never blocks.
pub fn tty_pixels() -> Option<(u16, u16)> {
    #[cfg(unix)]
    {
        let s = crossterm::terminal::window_size().ok()?;
        (s.width > 0 && s.height > 0).then_some((s.width, s.height))
    }
    #[cfg(not(unix))]
    {
        None
    }
}

/// Kitty keyboard flags we push when the probe found the protocol:
/// disambiguate (1), event types (2), alternate keys (4), all keys as
/// escape codes (8) and associated text (16).
///
/// With all keys as escape codes even plain text keys arrive as `CSI u`
/// (and modifier keys alone are reported), but the key code is the
/// *unshifted* key: Caps Lock, AltGr and compose would type the wrong
/// character from it. Associated text (16) carries the text the key
/// produced, which [`decode`] types instead, so typing stays exactly what
/// the legacy encoding gave. crossterm has no constant for 16, so the
/// sequence is written here; popping is crossterm's `CSI < 1 u`.
pub const KEYBOARD_FLAGS: u8 = 0b1_1111;

/// `CSI > flags u`: pushes [`KEYBOARD_FLAGS`].
const KEYBOARD_PUSH: &[u8] = b"\x1b[>31u";

/// Pushes the keyboard flags to `out`.
fn push_keyboard<W: Write>(out: &mut W) -> io::Result<()> {
    out.write_all(KEYBOARD_PUSH)?;
    out.flush()
}

/// RAII owner of the terminal's interactive modes; restores them on `Drop`.
#[derive(Debug)]
pub struct TerminalGuard {
    _private: (),
}

impl TerminalGuard {
    /// Enables raw mode, alternate screen, mouse capture, bracketed paste
    /// and focus reporting. Kitty keyboard enhancements come later, from
    /// [`TerminalGuard::start_probe`] and [`TerminalGuard::enable_keyboard`],
    /// so nothing here waits for the terminal.
    ///
    /// On failure everything already enabled is rolled back.
    pub fn new() -> io::Result<Self> {
        enter()?;
        Ok(Self { _private: () })
    }

    /// A handle that lends the terminal to a child process (the external
    /// editor, C4) from the blocking thread that waits for it. Borrowing
    /// the guard to get one proves the modes were set up. The caller must
    /// stop reading input (drop its `InputReader`) first, so the child gets
    /// the keystrokes, and force a full redraw (`Terminal::clear`) after
    /// [`Handover::resume`].
    pub fn handover(&mut self) -> Handover {
        Handover { _private: () }
    }

    /// Writes the capability queries and starts the reader thread (see
    /// [`probe`]). Call after the first frame and before creating an
    /// `InputReader`; create it only after [`probe::ProbeEvent::Done`].
    /// `None` when there is nothing to ask (then read input at once).
    pub fn start_probe(
        &mut self,
        queries: probe::Queries,
    ) -> io::Result<Option<tokio::sync::mpsc::UnboundedReceiver<probe::ProbeEvent>>> {
        if !queries.any() {
            KEYBOARD_ENHANCED.store(false, Ordering::SeqCst);
            tracing::info!(enabled = false, "kitty keyboard enhancement: query skipped");
            return Ok(None);
        }
        let mut out = io::stdout();
        out.write_all(&queries.bytes())?;
        out.flush()?;
        Ok(Some(probe::spawn_reader(queries)))
    }

    /// Saves the terminal's title and shows `title` instead (OSC 2), until
    /// [`restore`]. Hidden characters (controls, bidi, zero-width) become
    /// `·`, so a project name cannot smuggle escape sequences in.
    pub fn set_title(&mut self, title: &str) -> io::Result<()> {
        let clean = clean_title(title);
        match TITLE.lock() {
            Ok(mut t) => *t = Some(clean.clone()),
            Err(poisoned) => *poisoned.into_inner() = Some(clean.clone()),
        }
        if !ACTIVE.load(Ordering::SeqCst) {
            return Ok(());
        }
        let mut out = io::stdout();
        write_title(&mut out, &clean)
    }

    /// Switches any-motion tracking on or off now (a config reload of
    /// `[mouse] hover`); later re-entries (after a hand-over) keep it.
    pub fn set_motion(&mut self, on: bool) -> io::Result<()> {
        if MOTION.swap(on, Ordering::SeqCst) == on || !ACTIVE.load(Ordering::SeqCst) {
            return Ok(());
        }
        let mut out = io::stdout();
        out.write_all(motion_sequence(on))?;
        out.flush()
    }

    /// Records the probe's kitty answer and, when supported, pushes the
    /// keyboard enhancement flags (before input is read, so every key
    /// arrives in one encoding).
    pub fn enable_keyboard(&mut self, supported: bool) -> io::Result<()> {
        KEYBOARD_ENHANCED.store(supported, Ordering::SeqCst);
        tracing::info!(
            enabled = keyboard_enhanced(),
            flags = KEYBOARD_FLAGS,
            "kitty keyboard enhancement"
        );
        // Never a second push: restore pops once, so a push on top of one
        // `enter_modes` already made would leave the terminal's stack
        // non-empty after exit.
        if keyboard_enhanced()
            && ACTIVE.load(Ordering::SeqCst)
            && !KEYBOARD_PUSHED.load(Ordering::SeqCst)
        {
            push_keyboard(&mut io::stdout())?;
            KEYBOARD_PUSHED.store(true, Ordering::SeqCst);
        }
        Ok(())
    }

    /// Pushes the kitty keyboard enhancement flags after the probe window,
    /// when the terminal's support reply arrived late (a slow link, QA-941):
    /// without this the `Ctrl+Shift+,`/`.` chords stay plain `<`/`>` for the
    /// rest of the session. A no-op if the flags were already pushed or the
    /// terminal is not set up. Returns whether it pushed them now. The flags
    /// are popped on exit as usual (restore reads [`keyboard_enhanced`]).
    pub fn enable_keyboard_late(&mut self) -> io::Result<bool> {
        KEYBOARD_ENHANCED.store(true, Ordering::SeqCst);
        if !KEYBOARD_PUSHED.load(Ordering::SeqCst) && ACTIVE.load(Ordering::SeqCst) {
            push_keyboard(&mut io::stdout())?;
            KEYBOARD_PUSHED.store(true, Ordering::SeqCst);
            tracing::info!("kitty keyboard enhancement enabled from a late reply");
            return Ok(true);
        }
        Ok(false)
    }
}

/// Suspends and resumes the terminal modes for a child process; see
/// [`TerminalGuard::handover`]. `Send`, so a blocking thread can hold it.
///
/// Panic safety: while suspended the terminal is already in its normal
/// state and [`restore`] is a no-op, so a panic (the panic hook) or an exit
/// (the guard's `Drop`) mid-way leaves the shell usable either way.
#[derive(Debug)]
pub struct Handover {
    _private: (),
}

impl Handover {
    /// Leaves raw mode, the alternate screen, mouse capture, bracketed
    /// paste, focus reporting and the kitty keyboard flags.
    pub fn suspend(&mut self) -> io::Result<()> {
        restore()
    }

    /// Re-enters every mode. Reuses the cached keyboard capability, so it
    /// never queries the terminal again (no flags before the probe ended).
    pub fn resume(&mut self) -> io::Result<()> {
        enter()
    }
}

impl crate::external_editor::Tty for Handover {
    fn suspend(&mut self) -> io::Result<()> {
        Handover::suspend(self)
    }

    fn resume(&mut self) -> io::Result<()> {
        Handover::resume(self)
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = restore();
    }
}

/// Switches every mode on, rolling back on the first error.
fn enter() -> io::Result<()> {
    // Mark active first so a panic mid-setup still triggers a restore.
    ACTIVE.store(true, Ordering::SeqCst);
    let result = enter_modes();
    if result.is_err() {
        let _ = restore();
    }
    result
}

fn enter_modes() -> io::Result<()> {
    let mut out = io::stdout();
    enable_raw_mode()?;
    let supported = keyboard_enhanced();
    execute!(
        out,
        EnterAlternateScreen,
        EnableMouseCapture,
        EnableBracketedPaste,
        EnableFocusChange
    )?;
    // Mouse capture ends on any-motion tracking; hover off steps back.
    if !MOTION.load(Ordering::SeqCst) {
        out.write_all(motion_sequence(false))?;
        out.flush()?;
    }
    if supported {
        push_keyboard(&mut out)?;
        KEYBOARD_PUSHED.store(true, Ordering::SeqCst);
    }
    // Back from a hand-over: our title again.
    let title = TITLE.lock().ok().and_then(|t| t.clone());
    if let Some(title) = title {
        write_title(&mut out, &title)?;
    }
    // Hidden QA aid (A8 pty tests): HEXE_TEST_SETUP_FAIL=1 fails setup
    // after every mode is on, to prove the rollback restores them all.
    if std::env::var_os("HEXE_TEST_SETUP_FAIL").is_some_and(|v| v == "1") {
        return Err(io::Error::other(
            "HEXE_TEST_SETUP_FAIL=1: forced terminal setup failure",
        ));
    }
    Ok(())
}

/// Sets whether the next setup asks for pointer motion (`[mouse] hover`).
/// Call before [`TerminalGuard::new`].
pub fn set_motion_tracking(on: bool) {
    MOTION.store(on, Ordering::SeqCst);
}

/// Any-motion tracking on, or back to button-event tracking. The modes
/// share one setting in xterm, so turning `1003` off would end all mouse
/// reporting without the `1002` after it.
fn motion_sequence(on: bool) -> &'static [u8] {
    if on {
        b"\x1b[?1003h"
    } else {
        b"\x1b[?1003l\x1b[?1002h"
    }
}

/// Saves the terminal's title on its stack (xterm window ops).
const TITLE_PUSH: &[u8] = b"\x1b[22;2t";
/// Restores the title saved by [`TITLE_PUSH`].
const TITLE_POP: &[u8] = b"\x1b[23;2t";

/// `title` with hidden characters as `·`, at most 128 chars.
fn clean_title(title: &str) -> String {
    title
        .chars()
        .take(128)
        .map(|c| {
            if hexe_core::http::display::is_hidden_char(c) {
                '·'
            } else {
                c
            }
        })
        .collect()
}

/// The bytes that set the title to the already clean `title`, saving the
/// terminal's own first unless `pushed`.
fn title_sequence(title: &str, pushed: bool) -> Vec<u8> {
    let mut out = Vec::new();
    if !pushed {
        out.extend_from_slice(TITLE_PUSH);
    }
    out.extend_from_slice(b"\x1b]2;");
    out.extend_from_slice(title.as_bytes());
    out.push(0x07);
    out
}

/// Writes [`title_sequence`], pushing the old title once.
fn write_title<W: Write>(out: &mut W, title: &str) -> io::Result<()> {
    let pushed = TITLE_PUSHED.swap(true, Ordering::SeqCst);
    out.write_all(&title_sequence(title, pushed))?;
    out.flush()
}

/// Whether the kitty keyboard protocol was negotiated at startup (the
/// cached query result; `false` before setup or when skipped). Drives which
/// chords the UI shows first and which it marks `(kitty)`.
pub fn keyboard_enhanced() -> bool {
    KEYBOARD_ENHANCED.load(Ordering::SeqCst)
}

/// False for `TERM` values that certainly can't answer the query.
pub fn term_may_support_kitty(term: &str) -> bool {
    !(term.is_empty() || term == "dumb")
}

/// Restores the terminal to its normal state. Idempotent and panic-free:
/// a no-op unless modes are active, and every step is attempted even if an
/// earlier one fails. Returns the first error encountered.
pub fn restore() -> io::Result<()> {
    restore_to(&mut io::stdout())
}

/// [`restore`] writing its escape sequences to `out` (tests use a buffer).
fn restore_to<W: Write>(out: &mut W) -> io::Result<()> {
    if !ACTIVE.swap(false, Ordering::SeqCst) {
        return Ok(());
    }
    let mut first_err: Option<io::Error> = None;
    let mut note = |r: io::Result<()>| {
        if let Err(e) = r {
            first_err.get_or_insert(e);
        }
    };
    if KEYBOARD_PUSHED.swap(false, Ordering::SeqCst) {
        note(execute!(out, PopKeyboardEnhancementFlags));
    }
    if TITLE_PUSHED.swap(false, Ordering::SeqCst) {
        note(out.write_all(TITLE_POP));
    }
    note(execute!(out, DisableFocusChange));
    note(execute!(out, DisableBracketedPaste));
    note(execute!(out, DisableMouseCapture));
    match KITTY_PICTURES.swap(0, Ordering::SeqCst) {
        0 => {}
        n => note(out.write_all(&kitty_delete_all(n == 2))),
    }
    for slot in &KITTY_VIRTUAL {
        let entry = slot.swap(0, Ordering::SeqCst);
        // The low half is the id (the cast keeps exactly that).
        let (id, tmux) = (entry as u32, entry & VIRTUAL_TMUX != 0);
        if id != 0 {
            note(out.write_all(&crate::render_view::image::kitty::delete(id, tmux)));
        }
    }
    note(execute!(out, LeaveAlternateScreen));
    note(execute!(out, cursor::Show));
    note(disable_raw_mode());
    note(out.flush());
    match first_err {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// Installs (once) a panic hook that restores the terminal first and then
/// delegates to the previous hook, so the message lands on the normal screen.
/// Between the two it logs the panic and writes a crash report
/// ([`crate::logging::record_panic`]), then prints the report's path last.
///
/// We keep `panic = "unwind"` rather than `abort`: unwinding runs `Drop`
/// (terminal guard, later project/DB handles) on the panicking thread, and
/// the [`panicked`] flag lets the UI shut down in an orderly way and exit
/// non-zero when a background task dies, instead of killing the process
/// mid-write.
pub fn install_panic_hook() {
    PANIC_HOOK.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            // R3 QA: a call panicking inside `hexe_core::contain::contained`
            // (a decoder on a hostile body, a plugin hook, …) costs that
            // call only; the screen is ours (raw mode), so log, never print.
            // QA-EG5-10: the log names no particular kind of call.
            if hexe_core::contain::is_contained() {
                tracing::warn!(panic = %info, "contained panic: only that call failed");
                return;
            }
            // ST4 (rule 6): molerat's wrapper and AccessKit's Unix adapter
            // may panic on an unrecoverable D-Bus error on a thread of
            // theirs. That stops the accessibility export (the UI toasts
            // it), never the session or the terminal.
            let file = info.location().map(|l| l.file()).unwrap_or_default();
            if crate::a11y::is_export_panic(file, std::thread::current().name()) {
                let payload = info.payload();
                let message = payload
                    .downcast_ref::<&str>()
                    .map(|s| (*s).to_owned())
                    .or_else(|| payload.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "panic".to_owned());
                crate::a11y::note_export_panic(&message);
                tracing::warn!(panic = %info, "accessibility export panic: the export stops");
                return;
            }
            on_panic();
            // S6: no credential file outlives a crash.
            hexe_core::creds::wipe_live_files();
            // Nor the tree watch's socket (rule 6).
            crate::watch::server::remove_live_socket();
            // Terminal is restored; log the panic and write a crash report.
            let report = crate::logging::record_panic(info);
            previous(info);
            if let Some(path) = report {
                // `writeln!` rather than `eprintln!`: the latter panics on a
                // closed stderr, and a panic in the hook aborts.
                let _ = writeln!(
                    io::stderr(),
                    "hexe: crash report written to {}",
                    path.display()
                );
            }
            // The message, log line and crash report are all out now: let the
            // background-panic path return and the process exit (QA-23).
            mark_hook_finished();
        }));
    });
}

/// Records that the panic hook has written everything and wakes anyone waiting
/// in [`panic_hook_finished`] (QA-23).
fn mark_hook_finished() {
    HOOK_FINISHED.store(true, Ordering::SeqCst);
    hook_notify().notify_waiters();
}

fn hook_notify() -> &'static Notify {
    static NOTIFY: OnceLock<Notify> = OnceLock::new();
    NOTIFY.get_or_init(Notify::new)
}

/// Resolves once the panic hook has finished writing the panic message, log
/// line and crash report. The background-panic path awaits this (bounded) so a
/// background task's panic is flushed before the process exits (QA-23). On a
/// terminal where no panic occurs it simply never resolves.
pub async fn panic_hook_finished() {
    loop {
        if HOOK_FINISHED.load(Ordering::SeqCst) {
            return;
        }
        // Register for a wake before re-checking, so a `notify_waiters` that
        // fires between the check and the await is not missed.
        let notified = hook_notify().notified();
        if HOOK_FINISHED.load(Ordering::SeqCst) {
            return;
        }
        notified.await;
    }
}

/// First half of the panic hook: flag the panic, wake the event loop, then
/// restore the terminal.
fn on_panic() {
    PANICKED.store(true, Ordering::SeqCst);
    // Stores a permit if the loop is not waiting yet, so it never misses it.
    panic_notify().notify_one();
    let _ = restore();
}

/// True once any thread has panicked (with the hook installed).
pub fn panicked() -> bool {
    PANICKED.load(Ordering::SeqCst)
}

fn panic_notify() -> &'static Notify {
    static NOTIFY: OnceLock<Notify> = OnceLock::new();
    NOTIFY.get_or_init(Notify::new)
}

/// Resolves after a panic on any thread. The event loop has no periodic
/// tick, so this is how an idle UI notices a dead background task.
pub async fn panic_signalled() {
    panic_notify().notified().await;
}

/// Drops a ratatui `Terminal` without its `Drop` printing to stderr
/// (QA-290): that `Drop` re-shows a hidden cursor and `eprintln!`s when
/// the write fails, which panics when stderr is a hung-up terminal. The
/// cursor is shown here; if that fails the terminal is gone, so the
/// backend is leaked instead (once, at shutdown) and nothing is printed.
pub fn release_backend<B: ratatui::backend::Backend>(mut term: ratatui::Terminal<B>) {
    if term.show_cursor().is_err() {
        std::mem::forget(term);
    }
}

/// After a hang-up (SIGHUP) stderr is usually a dead terminal: points it
/// at `/dev/null` so nothing on the shutdown path (a library's
/// `eprintln!`, a late error message) panics on it or blocks (QA-290).
/// Best effort; a failure is logged.
pub fn detach_stderr_after_hangup() {
    #[cfg(unix)]
    {
        let null = std::fs::OpenOptions::new().write(true).open("/dev/null");
        match null.and_then(|f| rustix::stdio::dup2_stderr(&f).map_err(io::Error::from)) {
            Ok(()) => tracing::info!("stderr detached after the hang-up"),
            Err(e) => tracing::warn!("stderr not detached after the hang-up: {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// All terminal tests share the global flags, so they run as one test.
    #[test]
    fn restore_is_idempotent_and_panic_free() {
        // Never set up: a no-op that writes nothing.
        let mut buf = Vec::new();
        assert!(restore_to(&mut buf).is_ok());
        assert!(buf.is_empty());

        // Marked active (as if set up, kitty flags pushed): every step is
        // attempted in reverse order. In CI there is no TTY, so raw-mode
        // calls may fail; that must surface as an error, never a panic.
        ACTIVE.store(true, Ordering::SeqCst);
        KEYBOARD_PUSHED.store(true, Ordering::SeqCst);
        let _ = restore_to(&mut buf);
        let out = String::from_utf8_lossy(&buf);
        assert!(out.contains("\x1b[<1u"), "kitty flags popped: {out:?}");
        assert!(out.contains("\x1b[?1049l"), "left alt screen: {out:?}");
        assert!(out.contains("\x1b[?25h"), "cursor shown: {out:?}");
        let pop = out.find("\x1b[<1u").unwrap_or(usize::MAX);
        let leave = out.find("\x1b[?1049l").unwrap_or(0);
        assert!(
            pop < leave,
            "keyboard flags popped before leaving alt screen"
        );
        assert!(!ACTIVE.load(Ordering::SeqCst));
        assert!(!KEYBOARD_PUSHED.load(Ordering::SeqCst));

        // A title we set is restored with the rest (QA-66), once.
        ACTIVE.store(true, Ordering::SeqCst);
        let mut tbuf = Vec::new();
        assert!(write_title(&mut tbuf, "acme · hexe").is_ok());
        assert!(write_title(&mut tbuf, "acme · hexe").is_ok());
        let t = String::from_utf8_lossy(&tbuf);
        assert_eq!(t.matches("\x1b[22;2t").count(), 1, "{t:?}");
        assert_eq!(t.matches("\x1b]2;acme · hexe\x07").count(), 2, "{t:?}");
        tbuf.clear();
        let _ = restore_to(&mut tbuf);
        let t = String::from_utf8_lossy(&tbuf);
        assert!(t.contains("\x1b[23;2t"), "title restored: {t:?}");
        assert!(!TITLE_PUSHED.load(Ordering::SeqCst));

        // QA R3: kitty pictures written are deleted (with their data)
        // before leaving the alternate screen, also after a panic; under
        // tmux the delete is wrapped for passthrough.
        for (tmux, want) in [
            (false, "\x1b_Ga=d,d=A,q=2\x1b\\"),
            (true, "\x1bPtmux;\x1b\x1b_Ga=d,d=A,q=2\x1b\x1b\\\x1b\\"),
        ] {
            ACTIVE.store(true, Ordering::SeqCst);
            note_kitty_pictures(tmux);
            let mut kbuf = Vec::new();
            let _ = restore_to(&mut kbuf);
            let k = String::from_utf8_lossy(&kbuf);
            let del = k.find(want).unwrap_or_else(|| panic!("deleted: {k:?}"));
            assert!(del < k.find("\x1b[?1049l").unwrap_or(0), "{k:?}");
        }

        // Audit D4: kitty images with a virtual placement (placeholder
        // cells) are not reached by "delete all": each is deleted by id,
        // wrapped the way it was sent; a forgotten one is not.
        ACTIVE.store(true, Ordering::SeqCst);
        note_kitty_virtual(0x7e00_0021, false);
        note_kitty_virtual(0x7e00_0022, true);
        note_kitty_virtual(0x7e00_0023, true);
        note_kitty_virtual(0x7e00_0023, true);
        forget_kitty_virtual(0x7e00_0021);
        let mut vbuf = Vec::new();
        let _ = restore_to(&mut vbuf);
        let v = String::from_utf8_lossy(&vbuf);
        let gone = |id: u32| format!("\x1b\x1b_Ga=d,d=I,i={id},q=2\x1b\x1b\\");
        assert!(!v.contains(&format!("i={}", 0x7e00_0021_u32)), "{v:?}");
        assert!(v.contains(&gone(0x7e00_0022)), "{v:?}");
        assert_eq!(v.matches(&gone(0x7e00_0023)).count(), 1, "{v:?}");
        ACTIVE.store(true, Ordering::SeqCst);
        let mut again = Vec::new();
        let _ = restore_to(&mut again);
        let again = String::from_utf8_lossy(&again);
        assert!(!again.contains(&gone(0x7e00_0022)), "once: {again:?}");

        // Second call: no-op again.
        let mut buf2 = Vec::new();
        assert!(restore_to(&mut buf2).is_ok());
        assert!(buf2.is_empty());
    }

    /// Set to run [`panic_hook_in_this_process`] (in a child process).
    const HOOK_CHILD_ENV: &str = "HEXE_TEST_PANIC_HOOK_CHILD";

    /// The panic hook is process-wide: installed in the shared unit-test
    /// process it also fires for any other test's panic (a
    /// `#[should_panic]` test, a failing assertion), which set
    /// `HOOK_FINISHED` inside this test's "not finished yet" window and
    /// made it fail at random, and which then wiped other tests' credential
    /// files and ran `restore` under them. So the hook is tested in a
    /// process of its own: this test runs the test binary again with only
    /// [`panic_hook_in_this_process`] selected.
    #[test]
    fn panic_hook_is_tested_in_its_own_process() {
        let exe = std::env::current_exe().expect("the test binary");
        let out = std::process::Command::new(exe)
            .args([
                "--exact",
                "terminal::tests::panic_hook_in_this_process",
                "--test-threads=1",
            ])
            .env(HOOK_CHILD_ENV, "1")
            .output()
            .expect("the test binary runs");
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{stdout}\n{stderr}");
        assert!(stdout.contains("1 passed"), "{stdout}\n{stderr}");
    }

    /// The hook flags a panic on another thread, chains to the previous
    /// hook and marks itself finished only after it ran. Does nothing
    /// unless started by [`panic_hook_is_tested_in_its_own_process`].
    #[test]
    fn panic_hook_in_this_process() {
        if std::env::var_os(HOOK_CHILD_ENV).is_none() {
            return;
        }
        assert!(!panicked());
        install_panic_hook();
        install_panic_hook();
        // QA-23: before any panic the hook-finished signal does not resolve,
        // so the background-panic path would wait for it.
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("a runtime");
        assert!(!HOOK_FINISHED.load(Ordering::SeqCst));
        rt.block_on(async {
            let waited =
                tokio::time::timeout(std::time::Duration::from_millis(50), panic_hook_finished())
                    .await;
            assert!(waited.is_err(), "resolves only after the hook runs");
        });
        // The hook wipes every live credential file in the process: not
        // while another test's job is reading its own.
        let _creds = crate::testkit::CRED_FILES.blocking_lock();
        let joined = std::thread::spawn(|| panic!("deliberate test panic")).join();
        assert!(joined.is_err());
        assert!(panicked());
        // QA-23: the hook ran to its end, so the signal now resolves at once.
        assert!(HOOK_FINISHED.load(Ordering::SeqCst), "hook marked finished");
        rt.block_on(async {
            let waited =
                tokio::time::timeout(std::time::Duration::from_secs(1), panic_hook_finished())
                    .await;
            assert!(waited.is_ok(), "resolves once the hook has finished");
        });
    }

    /// QA-66: the title cannot carry escape sequences.
    #[test]
    fn titles_are_sanitized_and_framed() {
        let clean = clean_title("a\u{1b}]0;x\u{7}\u{202e}b · hexe");
        assert_eq!(clean, "a·]0;x··b · hexe");
        assert_eq!(
            title_sequence("acme · hexe", false),
            b"\x1b[22;2t\x1b]2;acme \xc2\xb7 hexe\x07".to_vec()
        );
        assert_eq!(title_sequence("t", true), b"\x1b]2;t\x07".to_vec());
        assert_eq!(clean_title(&"x".repeat(500)).chars().count(), 128);
    }

    /// E5: hover off steps back to button-event tracking, never to none.
    #[test]
    fn motion_off_keeps_button_tracking() {
        use std::num::NonZeroU16;
        let (Some(rows), Some(cols)) = (NonZeroU16::new(5), NonZeroU16::new(20)) else {
            unreachable!("non-zero literals")
        };
        let mut p = vt100::Parser::new(rows, cols, 0);
        p.process(b"\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1006h");
        assert_eq!(
            p.screen().mouse_protocol_mode(),
            vt100::MouseProtocolMode::AnyMotion
        );
        p.process(motion_sequence(false));
        assert_eq!(
            p.screen().mouse_protocol_mode(),
            vt100::MouseProtocolMode::ButtonMotion
        );
        p.process(motion_sequence(true));
        assert_eq!(
            p.screen().mouse_protocol_mode(),
            vt100::MouseProtocolMode::AnyMotion
        );
    }

    /// `hexe launch`: the pushed flags are disambiguate, event types,
    /// alternate keys, all keys as escape codes and associated text, and
    /// one push is undone by the one pop restore writes.
    #[test]
    fn keyboard_push_asks_for_every_reporting_flag() {
        use crossterm::event::KeyboardEnhancementFlags as F;
        let known = F::DISAMBIGUATE_ESCAPE_CODES
            | F::REPORT_EVENT_TYPES
            | F::REPORT_ALTERNATE_KEYS
            | F::REPORT_ALL_KEYS_AS_ESCAPE_CODES;
        assert_eq!(KEYBOARD_FLAGS, known.bits() | 0b1_0000);
        assert_eq!(KEYBOARD_PUSH, format!("\x1b[>{KEYBOARD_FLAGS}u").as_bytes());
        let mut buf = Vec::new();
        assert!(push_keyboard(&mut buf).is_ok());
        assert_eq!(buf, KEYBOARD_PUSH);
        let mut pop = Vec::new();
        assert!(execute!(pop, PopKeyboardEnhancementFlags).is_ok());
        assert_eq!(pop, b"\x1b[<1u");
    }

    #[test]
    fn kitty_query_skipped_for_dumb_terminals() {
        assert!(!term_may_support_kitty(""));
        assert!(!term_may_support_kitty("dumb"));
        assert!(term_may_support_kitty("xterm-kitty"));
        assert!(term_may_support_kitty("xterm-256color"));
    }
}
